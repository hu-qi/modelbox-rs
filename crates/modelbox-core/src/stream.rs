//! Long-lived streaming execution for continuously ingested frames.
//!
//! The v0.1 runtime executes finite batches: every input frame is materialized
//! before execution and every terminal frame is captured after it. A
//! [`StreamSession`] keeps the same worker-per-node and bounded-edge-channel
//! pipeline, but replaces the source batch with a bounded **ingress** queue and
//! replaces terminal capture with a bounded **egress** queue:
//!
//! ```text
//! caller --ingest--> [bounded ingress] --> source worker --> ... bounded edges ...
//!        --> terminal workers --> [bounded egress] --> caller (next_frame)
//! ```
//!
//! Both queues are finite, so a caller that stops consuming stalls the terminal
//! workers and backpressure propagates upstream to `ingest`. The session owns a
//! monotonic [`FrameId`] per ingested frame; one frame keeps the same identifier
//! at every terminal port, which makes end-to-end correlation possible.
//!
//! Lifecycle: [`StreamSession::finish`] closes the input and converges
//! gracefully, while [`StreamSession::cancel`] (and [`StreamSession::close`])
//! stops promptly and records the reason. Neither method can interrupt a
//! third-party FlowUnit blocked inside `process`; that boundary is documented in
//! `docs/architecture.md` and belongs to P2-02 worker supervision.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, SendTimeoutError, Sender};
use serde::{Deserialize, Serialize};

use crate::runtime::{
    remember_error, wire_channels, Captures, EgressStore, FirstError, Frame, Worker,
};
use crate::{DataType, ExecutionPlan, FlowError, Result, Value};

const MIN_CAPACITY: usize = 1;
const MAX_CAPACITY: usize = 65_536;
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Session-assigned identifier of one ingested frame.
///
/// Identifiers start at 1 and increase monotonically. A frame keeps the same
/// identifier on every terminal port it reaches. An identifier is reserved only
/// after the source type check and the closed-session check pass, so a frame
/// rejected for a source type mismatch or by an already closed session consumes
/// no identifier. Once a frame has entered the bounded send loop its identifier
/// is already reserved, so a frame rejected for any reason at that point
/// (`ingest_timeout` expiration, session cancellation, or a disconnected
/// ingress) consumes one identifier and leaves a gap in the sequence.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct FrameId(pub u64);

impl FrameId {
    pub fn value(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for FrameId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Bounded queue sizes of one streaming session. Both are validated at open
/// time against the same 1..=65536 range as `GraphSpec::queue_capacity`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StreamOptions {
    pub ingress_capacity: usize,
    pub egress_capacity: usize,
}

impl Default for StreamOptions {
    fn default() -> Self {
        Self {
            ingress_capacity: 16,
            egress_capacity: 16,
        }
    }
}

impl StreamOptions {
    pub fn new(ingress_capacity: usize, egress_capacity: usize) -> Self {
        Self {
            ingress_capacity,
            egress_capacity,
        }
    }
}

/// One terminal output frame. `port` is `"node.port"`, the same key used by
/// `RunResult::outputs` for finite batches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamFrame {
    pub frame_id: FrameId,
    pub port: String,
    pub value: Value,
}

/// Terminal state reported by `finish`, `close` and `cancel`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamSummary {
    /// Frames accepted into the bounded ingress queue.
    pub frames_ingested: usize,
    /// Terminal frames the session received from the pipeline, including the
    /// ones previously returned by `next_frame`.
    pub frames_received: usize,
    /// Terminal frames not yet returned by `next_frame`, sorted by frame id and
    /// then port. Frames already returned by `next_frame` are not repeated.
    pub frames: Vec<StreamFrame>,
    pub cancelled: bool,
    #[serde(default)]
    pub close_reason: Option<String>,
}

struct Terminal {
    summary: StreamSummary,
    error: Option<RecordedError>,
}

/// Terminal errors are reconstructed on repeated `finish`/`close` calls. The raw
/// `FlowError` is not `Clone`, so keep the display text plus the node id that
/// must survive the round trip.
struct RecordedError {
    node_id: Option<String>,
    message: String,
}

impl RecordedError {
    fn capture(error: &FlowError) -> Self {
        Self {
            node_id: error.node_id().map(str::to_owned),
            message: error.to_string(),
        }
    }

    fn to_error(&self) -> FlowError {
        let message = format!(
            "stream session already terminated with an error: {}",
            self.message
        );
        match &self.node_id {
            Some(node_id) => FlowError::NodeExecution {
                node_id: node_id.clone(),
                message,
            },
            None => FlowError::Stream(message),
        }
    }
}

/// Decrements the live-worker counter even if a worker panics, so that a
/// session can never wait for a worker that will not finish cleanly.
struct ActiveGuard(Arc<AtomicUsize>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A running streaming pipeline with explicit lifecycle.
///
/// `ingest` and `next_frame` take `&self`, so one session may be shared by a
/// producer thread and a consumer thread. `finish`, `close` and `cancel` take
/// `&mut self` because they terminate the session.
///
/// Worker errors (including a panicking FlowUnit) surface through `next_frame`
/// and through the first `finish`/`close`, preserving `FlowError::node_id()`
/// when the failing worker recorded a node id. Repeating `finish`/`close` after
/// a terminal error returns a fresh error that keeps the same node id instead of
/// the original error value. Dropping a session without `finish`/`close` abandons it: the
/// ingress and egress queues close, so workers still leave on their own (no
/// thread is leaked and no forced termination is attempted).
pub struct StreamSession {
    ingress: Mutex<Option<Sender<Frame>>>,
    egress: Receiver<StreamFrame>,
    terminal_ports: Vec<String>,
    expected_source_type: DataType,
    next_sequence: AtomicUsize,
    ingested: AtomicUsize,
    received: AtomicUsize,
    active: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
    errors: FirstError,
    workers: Mutex<Vec<JoinHandle<()>>>,
    terminal: Mutex<Option<Terminal>>,
}

impl StreamSession {
    pub(crate) fn open(plan: &ExecutionPlan, options: StreamOptions) -> Result<Self> {
        validate_capacity("ingress_capacity", options.ingress_capacity)?;
        validate_capacity("egress_capacity", options.egress_capacity)?;

        let expected_source_type = plan.nodes[plan.source].unit.outputs()[0].data_type;
        let terminal_ports = plan.terminal_names();

        let (ingress_sender, ingress_receiver) = bounded::<Frame>(options.ingress_capacity);
        let (egress_sender, egress_receiver) = bounded::<StreamFrame>(options.egress_capacity);
        let egress: EgressStore = Arc::new(
            terminal_ports
                .iter()
                .map(|name| (name.clone(), egress_sender.clone()))
                .collect::<BTreeMap<_, _>>(),
        );
        // Only the workers keep egress senders: when they all exit the egress
        // channel disconnects, which is the session's end-of-stream signal.
        drop(egress_sender);

        let (mut inbound, mut outbound) = wire_channels(plan);
        let captures: Captures = Arc::new(Mutex::new(BTreeMap::new()));
        let cancelled = Arc::new(AtomicBool::new(false));
        let errors: FirstError = Arc::new(Mutex::new(None));
        let active = Arc::new(AtomicUsize::new(0));
        let mut ingress_receiver = Some(ingress_receiver);
        let mut workers = Vec::with_capacity(plan.nodes.len());

        for (index, node) in plan.nodes.iter().enumerate() {
            let inputs: Vec<_> = inbound[index]
                .iter_mut()
                .map(|receiver| receiver.take().expect("validated input is connected"))
                .collect();
            let mut worker = Worker {
                node_id: node.id.clone(),
                unit: Arc::clone(&node.unit),
                config: node.config.clone(),
                inputs,
                outputs: std::mem::take(&mut outbound[index]),
                source_values: None,
                source_stream: if index == plan.source {
                    ingress_receiver.take()
                } else {
                    None
                },
                captures: Arc::clone(&captures),
                egress: Some(Arc::clone(&egress)),
                errors: Arc::clone(&errors),
                cancelled: Arc::clone(&cancelled),
                profile: None,
                trace: None,
                transport: None,
                edge_store: None,
            };
            let failing_node_id = node.id.clone();
            let worker_errors = Arc::clone(&errors);
            let worker_cancelled = Arc::clone(&cancelled);
            let worker_active = Arc::clone(&active);
            worker_active.fetch_add(1, Ordering::AcqRel);
            workers.push(std::thread::spawn(move || {
                let _guard = ActiveGuard(worker_active);
                // A panicking FlowUnit must surface as this node's error and
                // signal cancellation immediately, not only when `finish`/`close`
                // joins the worker. `catch_unwind` keeps the worker thread from
                // tearing down the session silently (P2-01 panic semantics).
                let outcome =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker.execute()));
                match outcome {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => remember_error(
                        &worker_errors,
                        &worker_cancelled,
                        FlowError::NodeExecution {
                            node_id: failing_node_id,
                            message: error.to_string(),
                        },
                    ),
                    Err(payload) => remember_error(
                        &worker_errors,
                        &worker_cancelled,
                        FlowError::NodeExecution {
                            node_id: failing_node_id,
                            message: format!("worker panicked: {}", panic_message(&*payload)),
                        },
                    ),
                }
            }));
        }

        Ok(Self {
            ingress: Mutex::new(Some(ingress_sender)),
            egress: egress_receiver,
            terminal_ports,
            expected_source_type,
            next_sequence: AtomicUsize::new(0),
            ingested: AtomicUsize::new(0),
            received: AtomicUsize::new(0),
            active,
            cancelled,
            errors,
            workers: Mutex::new(workers),
            terminal: Mutex::new(None),
        })
    }

    /// Terminal port keys (`node.port`) this session delivers.
    pub fn terminal_ports(&self) -> Vec<String> {
        self.terminal_ports.clone()
    }

    /// Frames accepted into the bounded ingress queue so far.
    pub fn frames_ingested(&self) -> usize {
        self.ingested.load(Ordering::Relaxed)
    }

    /// Terminal frames received from the pipeline so far.
    pub fn frames_received(&self) -> usize {
        self.received.load(Ordering::Relaxed)
    }

    /// Whether cancellation was signalled (by `close`, `cancel`, or a worker
    /// error).
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Block until `value` enters the bounded ingress queue.
    ///
    /// Blocks forever when the queue stays full, so single-threaded callers that
    /// do not drain concurrently should use `ingest_timeout`.
    pub fn ingest(&self, value: Value) -> Result<FrameId> {
        self.push_ingress(value, None)
    }

    /// Bounded ingest: fails with `FlowError::Stream` when the frame is not
    /// accepted within `timeout`, which is how ingress backpressure is observed.
    pub fn ingest_timeout(&self, value: Value, timeout: Duration) -> Result<FrameId> {
        self.push_ingress(value, Some(timeout))
    }

    fn push_ingress(&self, value: Value, timeout: Option<Duration>) -> Result<FrameId> {
        let expected = self.expected_source_type;
        if value.data_type() != expected {
            return Err(FlowError::Stream(format!(
                "source frame is {:?}, expected {expected:?}",
                value.data_type()
            )));
        }
        let sender = self.ingress_sender()?;
        let sequence = self.next_sequence.fetch_add(1, Ordering::SeqCst) + 1;
        let frame_id = FrameId(sequence as u64);
        let mut pending = Frame::from_stream(sequence, value);
        let deadline = timeout.map(|timeout| (Instant::now(), timeout));
        loop {
            if self.cancelled.load(Ordering::Acquire) {
                return Err(FlowError::Stream(
                    "stream session is closed; frame was not accepted".to_owned(),
                ));
            }
            match sender.send_timeout(pending, POLL_INTERVAL) {
                Ok(()) => {
                    self.ingested.fetch_add(1, Ordering::Relaxed);
                    return Ok(frame_id);
                }
                Err(SendTimeoutError::Timeout(frame)) => {
                    pending = frame;
                    if let Some((started, timeout)) = deadline {
                        if started.elapsed() >= timeout {
                            return Err(FlowError::Stream(format!(
                                "ingress is full: frame was not accepted within {timeout:?}"
                            )));
                        }
                    }
                }
                Err(SendTimeoutError::Disconnected(_)) => {
                    return Err(FlowError::Stream(
                        "ingress is closed; the stream has already finished".to_owned(),
                    ));
                }
            }
        }
    }

    /// Block until the next terminal frame is available. `Ok(None)` means the
    /// stream ended and every queued frame was already returned.
    pub fn next_frame(&self) -> Result<Option<StreamFrame>> {
        loop {
            if let Some(error) = self.pending_error() {
                return Err(error);
            }
            match self.egress.recv_timeout(POLL_INTERVAL) {
                Ok(frame) => return Ok(Some(self.accept(frame))),
                Err(RecvTimeoutError::Disconnected) => {
                    // All workers have exited, so any error they recorded is
                    // already committed. Recheck here because a worker may have
                    // failed and disconnected between the poll above and this
                    // receive: returning `Ok(None)` in that window would mask a
                    // real worker/panic error as a normal end of stream.
                    return match self.pending_error() {
                        Some(error) => Err(error),
                        None => Ok(None),
                    };
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Bounded consumption: `FlowError::Stream` when no frame arrives within
    /// `timeout`, which is how egress backpressure is observed. `Ok(None)` still
    /// means end of stream.
    pub fn next_frame_timeout(&self, timeout: Duration) -> Result<Option<StreamFrame>> {
        let started = Instant::now();
        loop {
            if let Some(error) = self.pending_error() {
                return Err(error);
            }
            match self.egress.recv_timeout(POLL_INTERVAL) {
                Ok(frame) => return Ok(Some(self.accept(frame))),
                Err(RecvTimeoutError::Disconnected) => {
                    // Same race as `next_frame`: a worker error may have been
                    // recorded just before the egress senders dropped, so a
                    // disconnect must not be reported as a clean EOF until
                    // `pending_error` has been rechecked.
                    return match self.pending_error() {
                        Some(error) => Err(error),
                        None => Ok(None),
                    };
                }
                Err(RecvTimeoutError::Timeout) => {
                    if started.elapsed() >= timeout {
                        return Err(FlowError::Stream(format!(
                            "no stream frame within {timeout:?}"
                        )));
                    }
                }
            }
        }
    }

    /// Close the input, let the pipeline drain, join every worker and report the
    /// terminal summary. Repeating `finish` on a session that already ended
    /// returns the recorded terminal state instead of joining again.
    pub fn finish(&mut self) -> Result<StreamSummary> {
        if let Some(terminal) = self.terminal_result() {
            return terminal;
        }
        self.close_ingress();
        let mut frames = Vec::new();
        self.converge(&mut frames);
        let error = self.take_error();
        let summary = self.summary(frames, false, None);
        self.store_terminal(&summary, error.as_ref());
        match error {
            Some(error) => Err(error),
            None => Ok(summary),
        }
    }

    /// Stop the pipeline immediately and record that it was closed.
    pub fn close(&mut self) -> Result<StreamSummary> {
        self.cancel("closed by caller")
    }

    /// Stop the pipeline immediately and record `reason`. In-flight terminal
    /// frames are abandoned; already queued frames are still returned in the
    /// summary.
    ///
    /// `cancel` returns once every worker has left its loop. A third-party
    /// FlowUnit blocked inside `process` cannot be interrupted, so shutdown waits
    /// for that call to return; worker isolation is P2-02 scope, not a claim here.
    pub fn cancel(&mut self, reason: &str) -> Result<StreamSummary> {
        if let Some(terminal) = self.terminal_result() {
            return terminal;
        }
        self.cancelled.store(true, Ordering::Release);
        self.close_ingress();
        let mut frames = Vec::new();
        self.converge(&mut frames);
        let error = self.take_error();
        let summary = self.summary(frames, true, Some(reason.to_owned()));
        self.store_terminal(&summary, error.as_ref());
        match error {
            Some(error) => Err(error),
            None => Ok(summary),
        }
    }

    fn ingress_sender(&self) -> Result<Sender<Frame>> {
        self.ingress
            .lock()
            .expect("ingress mutex poisoned")
            .clone()
            .ok_or_else(|| {
                FlowError::Stream(
                    "ingress is closed; the stream has already been finished or closed".to_owned(),
                )
            })
    }

    fn close_ingress(&self) {
        // Dropping the only ingress sender makes the source worker observe EOF.
        self.ingress.lock().expect("ingress mutex poisoned").take();
    }

    fn accept(&self, frame: StreamFrame) -> StreamFrame {
        self.received.fetch_add(1, Ordering::Relaxed);
        frame
    }

    fn pending_error(&self) -> Option<FlowError> {
        self.errors
            .lock()
            .expect("error mutex poisoned")
            .as_ref()
            .map(aborted_error)
    }

    fn take_error(&self) -> Option<FlowError> {
        self.errors.lock().expect("error mutex poisoned").take()
    }

    /// Drain the egress queue while workers converge.
    ///
    /// Draining must interleave with joining: a full egress queue would block
    /// the terminal workers, so a plain `join` before draining could deadlock.
    fn converge(&self, frames: &mut Vec<StreamFrame>) {
        loop {
            let active = self.active.load(Ordering::Acquire);
            match self.egress.recv_timeout(POLL_INTERVAL) {
                Ok(frame) => {
                    self.received.fetch_add(1, Ordering::Relaxed);
                    frames.push(frame);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if active == 0 {
                        break;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        while let Ok(frame) = self.egress.try_recv() {
            self.received.fetch_add(1, Ordering::Relaxed);
            frames.push(frame);
        }

        let handles: Vec<JoinHandle<()>> =
            std::mem::take(&mut *self.workers.lock().expect("worker mutex poisoned"));
        for handle in handles {
            if handle.join().is_err() {
                remember_error(
                    &self.errors,
                    &self.cancelled,
                    FlowError::Execution("worker thread panicked".to_owned()),
                );
            }
        }
        frames.sort_by(|a, b| {
            a.frame_id
                .cmp(&b.frame_id)
                .then_with(|| a.port.cmp(&b.port))
        });
    }

    fn summary(
        &self,
        frames: Vec<StreamFrame>,
        cancelled: bool,
        close_reason: Option<String>,
    ) -> StreamSummary {
        StreamSummary {
            frames_ingested: self.ingested.load(Ordering::Relaxed),
            frames_received: self.received.load(Ordering::Relaxed),
            frames,
            cancelled,
            close_reason,
        }
    }

    fn terminal_result(&self) -> Option<Result<StreamSummary>> {
        self.terminal
            .lock()
            .expect("terminal mutex poisoned")
            .as_ref()
            .map(|terminal| match terminal.error {
                Some(ref recorded) => Err(recorded.to_error()),
                None => Ok(terminal.summary.clone()),
            })
    }

    fn store_terminal(&self, summary: &StreamSummary, error: Option<&FlowError>) {
        *self.terminal.lock().expect("terminal mutex poisoned") = Some(Terminal {
            summary: summary.clone(),
            error: error.map(RecordedError::capture),
        });
    }
}

/// Reconstruct a first error for `next_frame*` while keeping the failing node
/// id observable through `FlowError::node_id()`.
fn aborted_error(error: &FlowError) -> FlowError {
    let message = format!("stream aborted: {error}");
    match error.node_id() {
        Some(node_id) => FlowError::NodeExecution {
            node_id: node_id.to_owned(),
            message,
        },
        None => FlowError::Stream(message),
    }
}

/// Best-effort text of a panic payload. FlowUnits usually panic with a `&str` or
/// `String`; anything else is reported as a non-string payload.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

fn validate_capacity(name: &str, capacity: usize) -> Result<()> {
    if !(MIN_CAPACITY..=MAX_CAPACITY).contains(&capacity) {
        return Err(FlowError::InvalidGraph(format!(
            "{name} must be {MIN_CAPACITY}..={MAX_CAPACITY}"
        )));
    }
    Ok(())
}
