use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, SendTimeoutError, Sender};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use crate::stream::{FrameId, StreamFrame, StreamOptions, StreamSession};
use crate::{ExecutionPlan, FlowError, FlowRegistry, FlowUnit, GraphSpec, Result, Value};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunResult {
    /// Unconnected outputs are exposed as node_id.port_name.
    /// Every vector preserves source sequence order.
    pub outputs: BTreeMap<String, Vec<Value>>,
    pub input_count: usize,
}

#[derive(Default)]
pub struct Runtime {
    registry: FlowRegistry,
    pool: Option<WorkerPool>,
}

#[derive(Clone)]
pub(crate) struct Frame {
    pub(crate) sequence: usize,
    pub(crate) value: Value,
    attempt: Option<EdgeAttempt>,
}

impl Frame {
    /// Ingress frame for a streaming session: the session owns the sequence
    /// number, which becomes the frame's public `FrameId`.
    pub(crate) fn from_stream(sequence: usize, value: Value) -> Self {
        Self {
            sequence,
            value,
            attempt: None,
        }
    }
}

#[derive(Clone)]
struct EdgeAttempt {
    index: usize,
    started_at: Instant,
}

#[derive(Clone)]
pub(crate) struct EdgeSender {
    pub(crate) channel: Sender<Frame>,
    pub(crate) index: usize,
}

#[derive(Clone)]
pub(crate) struct EdgeReceiver {
    pub(crate) channel: Receiver<Frame>,
    pub(crate) index: usize,
}

pub(crate) type Captures = Arc<Mutex<BTreeMap<String, Vec<Frame>>>>;
pub(crate) type FirstError = Arc<Mutex<Option<FlowError>>>;
/// Terminal-port senders of a streaming session, keyed by `node.port`.
pub(crate) type EgressStore = Arc<BTreeMap<String, Sender<StreamFrame>>>;
pub(crate) type ProfileStore = Arc<Mutex<BTreeMap<String, NodeProfile>>>;
pub(crate) type TransportStore = Arc<Mutex<BTreeMap<String, NodeTransportProfile>>>;
const MAX_TRACE_EVENTS: usize = 4096;
const MAX_EDGE_DELIVERIES: usize = 4096;

/// Aggregate time inside FlowUnit::process_owned only. Overlapping worker times
/// are not additive and do not represent graph end-to-end latency.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NodeProfile {
    pub calls: usize,
    pub process_ns: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfiledRun {
    pub result: RunResult,
    pub node_process: BTreeMap<String, NodeProfile>,
}

/// Duration spent inside bounded-channel send/receive APIs. These are wall
/// times, not isolated contention, queue residence, or network transport.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NodeTransportProfile {
    /// Includes successful receives and final disconnect/cancellation probes.
    pub receive_operations: usize,
    pub receive_wall_ns: u64,
    /// One per delivered/cancelled downstream frame dispatch attempt.
    pub send_operations: usize,
    pub send_wall_ns: u64,
    pub send_timeouts: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransportProfiledRun {
    pub result: RunResult,
    pub node_transport: BTreeMap<String, NodeTransportProfile>,
}

/// API-level per-edge measurements; neither duration is pure queue residence.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EdgeChannelProfile {
    pub from: String,
    pub to: String,
    pub send_operations: usize,
    pub send_wall_ns: u64,
    pub send_timeouts: usize,
    /// Includes the final end-of-stream receive probe.
    pub receive_operations: usize,
    pub receive_wall_ns: u64,
    pub delivered_frames: usize,
}

/// Interval measured from the start of a send attempt to completed receive.
/// Includes bounded-channel backpressure and scheduling, NOT queue-only dwell.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EdgeDeliveryEvent {
    pub from: String,
    pub to: String,
    pub sequence: usize,
    pub send_attempt_started_ns: u64,
    pub receive_completed_ns: u64,
    pub attempt_to_receive_ns: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EdgeTracedRun {
    pub result: RunResult,
    pub edges: Vec<EdgeChannelProfile>,
    pub deliveries: Vec<EdgeDeliveryEvent>,
    pub dropped_deliveries: usize,
}

struct EdgeTraceBuffer {
    edges: Vec<EdgeChannelProfile>,
    deliveries: Vec<EdgeDeliveryEvent>,
    dropped_deliveries: usize,
}

pub(crate) struct EdgeCollector {
    origin: Instant,
    buffer: Mutex<EdgeTraceBuffer>,
}

impl EdgeCollector {
    fn record_send(&self, index: usize, elapsed_ns: u64, timeouts: usize) {
        let mut buffer = self.buffer.lock().expect("edge mutex poisoned");
        let edge = &mut buffer.edges[index];
        edge.send_operations += 1;
        edge.send_wall_ns = edge.send_wall_ns.saturating_add(elapsed_ns);
        edge.send_timeouts += timeouts;
    }

    fn record_receive(
        &self,
        index: usize,
        elapsed_ns: u64,
        frame: Option<&Frame>,
        completed_at: Instant,
    ) {
        let mut buffer = self.buffer.lock().expect("edge mutex poisoned");
        {
            let edge = &mut buffer.edges[index];
            edge.receive_operations += 1;
            edge.receive_wall_ns = edge.receive_wall_ns.saturating_add(elapsed_ns);
            if frame.is_some() {
                edge.delivered_frames += 1;
            }
        }
        if let Some(stamp) = frame.and_then(|frame| frame.attempt.as_ref()) {
            debug_assert_eq!(stamp.index, index);
            if buffer.deliveries.len() < MAX_EDGE_DELIVERIES {
                let frame = frame.expect("stamp requires a frame");
                let (from, to) = {
                    let edge = &buffer.edges[index];
                    (edge.from.clone(), edge.to.clone())
                };
                buffer.deliveries.push(EdgeDeliveryEvent {
                    from,
                    to,
                    sequence: frame.sequence,
                    send_attempt_started_ns: stamp
                        .started_at
                        .duration_since(self.origin)
                        .as_nanos()
                        .min(u128::from(u64::MAX))
                        as u64,
                    receive_completed_ns: completed_at
                        .duration_since(self.origin)
                        .as_nanos()
                        .min(u128::from(u64::MAX)) as u64,
                    attempt_to_receive_ns: completed_at
                        .duration_since(stamp.started_at)
                        .as_nanos()
                        .min(u128::from(u64::MAX))
                        as u64,
                });
            } else {
                buffer.dropped_deliveries += 1;
            }
        }
    }
}

pub(crate) type EdgeStore = Arc<EdgeCollector>;

/// A bounded per-frame FlowUnit process interval (monotonic clock, not wall time).
/// Events contain no input/output payloads or tensor contents.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceEvent {
    pub node_id: String,
    pub sequence: usize,
    pub process_started_ns: u64,
    pub process_duration_ns: u64,
    pub ok: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TracedRun {
    pub result: RunResult,
    pub events: Vec<TraceEvent>,
    pub dropped_events: usize,
}

#[derive(Default)]
struct TraceBuffer {
    events: Vec<TraceEvent>,
    dropped_events: usize,
}

pub(crate) struct TraceCollector {
    origin: Instant,
    buffer: Mutex<TraceBuffer>,
}

impl TraceCollector {
    fn record(&self, event: TraceEvent) {
        let mut buffer = self.buffer.lock().expect("trace mutex poisoned");
        if buffer.events.len() >= MAX_TRACE_EVENTS {
            buffer.dropped_events += 1;
        } else {
            buffer.events.push(event);
        }
    }
}

pub(crate) type TraceStore = Arc<TraceCollector>;

pub(crate) fn remember_error(errors: &FirstError, cancelled: &AtomicBool, error: FlowError) {
    let mut guard = errors.lock().expect("error mutex poisoned");
    if guard.is_none() {
        *guard = Some(error);
    }
    cancelled.store(true, Ordering::Release);
}

/// Number of live worker-pool threads owned by this process.
///
/// Diagnostic counter for tests and teardown checks. Pool threads are joined
/// when their [`Runtime`] is dropped, so this returns to its previous value
/// after shutdown. Normal library users do not need to call it.
pub fn worker_pool_live_threads() -> usize {
    LIVE_POOL_THREADS.load(Ordering::SeqCst)
}

static LIVE_POOL_THREADS: AtomicUsize = AtomicUsize::new(0);

type PoolTask = Box<dyn FnOnce() + Send + 'static>;

struct PoolThreadGuard;

impl Drop for PoolThreadGuard {
    fn drop(&mut self) {
        LIVE_POOL_THREADS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Fixed-size, cross-run reusable OS thread pool.
///
/// The pool only reuses threads. Every run still builds its own worker-scoped
/// context (captures, cancellation flag, first-error slot, bounded edge
/// channels), so no mutable run state is shared between invocations.
///
/// **One run at a time.** Tasks are delivered through a channel bounded by the
/// pool capacity, and callers only use the pool when its capacity is at least
/// the graph node count. Both bounds are sized for a *single* run: `node_count`
/// tasks fit in the channel and can be handed to `node_count <= capacity`
/// threads, so enqueueing never starves a node that another pool thread is about
/// to run. Interleaving two runs breaks that invariant — together they enqueue
/// more tasks than the channel holds and more waiters than there are threads, so
/// a node blocked in `receive` can hold its thread while its own upstream task is
/// still queued with no free worker left to run it. That is a hard deadlock, and
/// nothing in the type system prevents it: [`Runtime`] is `Sync` and the pooled
/// entry points take `&self`.
///
/// [`WorkerPool::try_begin_run`] therefore pins the pool to one run at a time. A
/// concurrent or reentrant pooled run gets an explicit "already running" error
/// instead of hanging.
struct WorkerPool {
    capacity: usize,
    sender: Mutex<Option<Sender<PoolTask>>>,
    workers: Mutex<Vec<JoinHandle<()>>>,
    /// Owned by whichever run is currently executing on the pool.
    run_slot: AtomicBool,
}

/// Proof that the owning run exclusively holds the pool; released on drop, so an
/// error or panic on the run path cannot leave the pool permanently claimed.
struct PoolRunGuard<'a> {
    run_slot: &'a AtomicBool,
}

impl Drop for PoolRunGuard<'_> {
    fn drop(&mut self) {
        self.run_slot.store(false, Ordering::Release);
    }
}

impl WorkerPool {
    fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        let (sender, receiver) = bounded::<PoolTask>(capacity);
        let mut workers = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            LIVE_POOL_THREADS.fetch_add(1, Ordering::SeqCst);
            let receiver = receiver.clone();
            let spawned = std::thread::Builder::new()
                .name("modelbox-worker-pool".to_owned())
                .spawn(move || {
                    let _guard = PoolThreadGuard;
                    while let Ok(task) = receiver.recv() {
                        // A task records its own node/panic outcome; the outer
                        // catch keeps a misbehaving task from killing the pool.
                        let _ = catch_unwind(AssertUnwindSafe(task));
                    }
                });
            match spawned {
                Ok(handle) => workers.push(handle),
                Err(error) => {
                    LIVE_POOL_THREADS.fetch_sub(1, Ordering::SeqCst);
                    panic!("failed to spawn worker pool thread: {error}");
                }
            }
        }
        Self {
            capacity,
            sender: Mutex::new(Some(sender)),
            workers: Mutex::new(workers),
            run_slot: AtomicBool::new(false),
        }
    }

    fn capacity(&self) -> usize {
        self.capacity
    }

    /// Claim the pool for one run, or report that another run already holds it.
    ///
    /// Fails fast rather than waiting: a queued second run would not be safe (see
    /// the deadlock note on [`WorkerPool`]) and blocking here would turn a caller's
    /// mistake into an unbounded hang.
    fn try_begin_run(&self) -> Result<PoolRunGuard<'_>> {
        if self
            .run_slot
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Err(FlowError::Execution(
                "worker pool runtime is already running a pooled run; \
                 a pooled runtime executes one run at a time, so concurrent or \
                 reentrant run_plan_pooled/run_many_pooled calls are refused \
                 instead of deadlocking"
                    .to_owned(),
            ));
        }
        Ok(PoolRunGuard {
            run_slot: &self.run_slot,
        })
    }

    fn submit(&self, task: PoolTask) -> Result<()> {
        let sender = self
            .sender
            .lock()
            .expect("worker pool mutex poisoned")
            .clone();
        match sender {
            Some(sender) => sender
                .send(task)
                .map_err(|_| FlowError::Execution("worker pool is shut down".to_owned())),
            None => Err(FlowError::Execution("worker pool is shut down".to_owned())),
        }
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        // Closing the task channel makes every idle worker exit its recv loop.
        drop(
            self.sender
                .lock()
                .expect("worker pool mutex poisoned")
                .take(),
        );
        let workers =
            std::mem::take(&mut *self.workers.lock().expect("worker pool mutex poisoned"));
        for worker in workers {
            let _ = worker.join();
        }
    }
}

fn receive(
    receiver: &EdgeReceiver,
    cancelled: &AtomicBool,
    node_id: &str,
    transport: Option<&TransportStore>,
    edge_store: Option<&EdgeStore>,
) -> Option<Frame> {
    let started = (transport.is_some() || edge_store.is_some()).then(Instant::now);
    let result = loop {
        if cancelled.load(Ordering::Acquire) {
            break None;
        }
        match receiver.channel.recv_timeout(Duration::from_millis(20)) {
            Ok(frame) => break Some(frame),
            Err(RecvTimeoutError::Disconnected) => break None,
            Err(RecvTimeoutError::Timeout) => {}
        }
    };
    if let Some(started) = started {
        let completed_at = Instant::now();
        let elapsed = completed_at
            .duration_since(started)
            .as_nanos()
            .min(u128::from(u64::MAX)) as u64;
        if let Some(store) = transport {
            let mut guard = store.lock().expect("transport mutex poisoned");
            let sample = guard.entry(node_id.to_owned()).or_default();
            sample.receive_operations += 1;
            sample.receive_wall_ns = sample.receive_wall_ns.saturating_add(elapsed);
        }
        if let Some(store) = edge_store {
            store.record_receive(receiver.index, elapsed, result.as_ref(), completed_at);
        }
    }
    result
}

/// Bounded transport keeps ownership of a timed-out frame for retries.
/// Cancellation and unexpected downstream disconnect retain their old semantics.
fn send_frame(
    node_id: &str,
    port_name: &str,
    sender: &EdgeSender,
    mut pending: Frame,
    context: &DispatchContext<'_>,
) -> Result<()> {
    let cancelled = context.cancelled;
    let transport = context.transport;
    let edge_store = context.edge_store;
    let started = (transport.is_some() || edge_store.is_some()).then(Instant::now);
    if let (Some(_), Some(started)) = (edge_store, started) {
        pending.attempt = Some(EdgeAttempt {
            index: sender.index,
            started_at: started,
        });
    }
    let mut timeouts = 0;
    let result = loop {
        if cancelled.load(Ordering::Acquire) {
            break Ok(());
        }
        match sender
            .channel
            .send_timeout(pending, Duration::from_millis(20))
        {
            Ok(()) => break Ok(()),
            Err(SendTimeoutError::Timeout(frame)) => {
                pending = frame;
                timeouts += 1;
            }
            Err(SendTimeoutError::Disconnected(_)) => {
                // A downstream that closed while a node failure is already
                // recorded is cancellation, not an independent error. The
                // cancelled flag alone can be read stale relative to the
                // channel's disconnect, so consult the shared error slot too.
                if cancelled.load(Ordering::Acquire)
                    || context
                        .errors
                        .lock()
                        .expect("error mutex poisoned")
                        .is_some()
                {
                    break Ok(());
                }
                break Err(FlowError::Execution(format!(
                    "downstream of {node_id}.{port_name} disconnected unexpectedly"
                )));
            }
        }
    };
    if let Some(started) = started {
        let elapsed = started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        if let Some(store) = transport {
            let mut guard = store.lock().expect("transport mutex poisoned");
            let sample = guard.entry(node_id.to_owned()).or_default();
            sample.send_operations += 1;
            sample.send_wall_ns = sample.send_wall_ns.saturating_add(elapsed);
            sample.send_timeouts += timeouts;
        }
        if let Some(store) = edge_store {
            store.record_send(sender.index, elapsed, timeouts);
        }
    }
    result
}

/// Streaming sessions deliver terminal frames into a bounded egress queue.
/// A full queue blocks the terminal worker, which propagates backpressure to
/// the whole pipeline. Cancellation abandons the frame instead of failing.
fn send_terminal(
    sender: &Sender<StreamFrame>,
    mut pending: StreamFrame,
    cancelled: &AtomicBool,
) -> Result<()> {
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Ok(());
        }
        match sender.send_timeout(pending, Duration::from_millis(20)) {
            Ok(()) => return Ok(()),
            Err(SendTimeoutError::Timeout(frame)) => pending = frame,
            Err(SendTimeoutError::Disconnected(_)) => {
                if cancelled.load(Ordering::Acquire) {
                    return Ok(());
                }
                return Err(FlowError::Execution(
                    "stream egress consumer disconnected unexpectedly".to_owned(),
                ));
            }
        }
    }
}

struct DispatchContext<'a> {
    captures: &'a Captures,
    egress: Option<&'a EgressStore>,
    cancelled: &'a AtomicBool,
    errors: &'a FirstError,
    transport: Option<&'a TransportStore>,
    edge_store: Option<&'a EdgeStore>,
}

fn dispatch(
    node_id: &str,
    unit: &dyn FlowUnit,
    sequence: usize,
    values: Vec<Value>,
    senders: &[Vec<EdgeSender>],
    context: &DispatchContext<'_>,
) -> Result<()> {
    if values.len() != unit.outputs().len() {
        return Err(FlowError::Execution(format!(
            "node {node_id} returned {} outputs, expected {}",
            values.len(),
            unit.outputs().len()
        )));
    }
    for (port_index, value) in values.into_iter().enumerate() {
        let port = unit.outputs()[port_index];
        if value.data_type() != port.data_type {
            return Err(FlowError::Execution(format!(
                "node {node_id}.{} emitted {:?}, expected {:?}",
                port.name,
                value.data_type(),
                port.data_type
            )));
        }

        // Single-reader edges and terminal capture can take ownership without
        // allocating a new Tensor/Vec. Fan-out clones only for extra readers.
        if let Some((last, fanout)) = senders[port_index].split_last() {
            for sender in fanout {
                send_frame(
                    node_id,
                    port.name,
                    sender,
                    Frame {
                        sequence,
                        value: value.clone(),
                        attempt: None,
                    },
                    context,
                )?;
            }
            send_frame(
                node_id,
                port.name,
                last,
                Frame {
                    sequence,
                    value,
                    attempt: None,
                },
                context,
            )?;
        } else {
            let key = format!("{node_id}.{}", port.name);
            match context.egress.and_then(|egress| egress.get(&key)) {
                Some(sender) => send_terminal(
                    sender,
                    StreamFrame {
                        frame_id: FrameId(sequence as u64),
                        port: key,
                        value,
                    },
                    context.cancelled,
                )?,
                None => context
                    .captures
                    .lock()
                    .expect("capture mutex poisoned")
                    .entry(key)
                    .or_default()
                    .push(Frame {
                        sequence,
                        value,
                        attempt: None,
                    }),
            }
        }
    }
    Ok(())
}

pub(crate) struct Worker {
    pub(crate) node_id: String,
    pub(crate) unit: Arc<dyn FlowUnit>,
    pub(crate) config: JsonValue,
    pub(crate) inputs: Vec<EdgeReceiver>,
    pub(crate) outputs: Vec<Vec<EdgeSender>>,
    /// Finite-batch source payload; mutually exclusive with `source_stream`.
    pub(crate) source_values: Option<Vec<Value>>,
    /// Streaming ingress; the session assigns frame sequences before sending.
    pub(crate) source_stream: Option<Receiver<Frame>>,
    pub(crate) captures: Captures,
    pub(crate) egress: Option<EgressStore>,
    pub(crate) errors: FirstError,
    pub(crate) cancelled: Arc<AtomicBool>,
    pub(crate) profile: Option<ProfileStore>,
    pub(crate) trace: Option<TraceStore>,
    pub(crate) transport: Option<TransportStore>,
    pub(crate) edge_store: Option<EdgeStore>,
}

impl Worker {
    /// Borrows the worker so its edge endpoints outlive error recording: the
    /// caller stores the failure before this value (and its receivers) drop.
    pub(crate) fn execute(&mut self) -> Result<()> {
        let context = DispatchContext {
            captures: &self.captures,
            egress: self.egress.as_ref(),
            cancelled: self.cancelled.as_ref(),
            errors: &self.errors,
            transport: self.transport.as_ref(),
            edge_store: self.edge_store.as_ref(),
        };
        if let Some(receiver) = self.source_stream.take() {
            loop {
                if self.cancelled.load(Ordering::Acquire) {
                    break;
                }
                let frame = match receiver.recv_timeout(Duration::from_millis(20)) {
                    Ok(frame) => frame,
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => continue,
                };
                dispatch(
                    &self.node_id,
                    self.unit.as_ref(),
                    frame.sequence,
                    vec![frame.value],
                    &self.outputs,
                    &context,
                )?;
            }
            return Ok(());
        }
        if let Some(values) = self.source_values.take() {
            for (sequence, value) in values.into_iter().enumerate() {
                if self.cancelled.load(Ordering::Acquire) {
                    break;
                }
                dispatch(
                    &self.node_id,
                    self.unit.as_ref(),
                    sequence,
                    vec![value],
                    &self.outputs,
                    &context,
                )?;
            }
            return Ok(());
        }

        loop {
            if self.cancelled.load(Ordering::Acquire) {
                break;
            }
            let first = match receive(
                &self.inputs[0],
                &self.cancelled,
                &self.node_id,
                self.transport.as_ref(),
                self.edge_store.as_ref(),
            ) {
                Some(frame) => frame,
                None => break,
            };
            let mut values = vec![first.value];
            for receiver in self.inputs.iter().skip(1) {
                match receive(
                    receiver,
                    &self.cancelled,
                    &self.node_id,
                    self.transport.as_ref(),
                    self.edge_store.as_ref(),
                ) {
                    Some(frame) if frame.sequence == first.sequence => values.push(frame.value),
                    Some(frame) => {
                        return Err(FlowError::Execution(format!(
                            "node {} got out-of-sync frames: {} vs {}",
                            self.node_id, first.sequence, frame.sequence
                        )));
                    }
                    None if self.cancelled.load(Ordering::Acquire) => return Ok(()),
                    None if self.errors.lock().expect("error mutex poisoned").is_some() => {
                        return Ok(())
                    }
                    None => {
                        return Err(FlowError::Execution(format!(
                            "node {} lost a required input stream",
                            self.node_id
                        )));
                    }
                }
            }
            let start = (self.profile.is_some() || self.trace.is_some()).then(Instant::now);
            let processed = self.unit.process_owned(values, &self.config);
            if let Some(start) = start {
                let elapsed = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
                if let Some(profile) = &self.profile {
                    let mut entries = profile.lock().expect("profile mutex poisoned");
                    let sample = entries.entry(self.node_id.clone()).or_default();
                    sample.calls += 1;
                    sample.process_ns = sample.process_ns.saturating_add(elapsed);
                }
                if let Some(trace) = &self.trace {
                    let offset = start
                        .duration_since(trace.origin)
                        .as_nanos()
                        .min(u128::from(u64::MAX)) as u64;
                    trace.record(TraceEvent {
                        node_id: self.node_id.clone(),
                        sequence: first.sequence,
                        process_started_ns: offset,
                        process_duration_ns: elapsed,
                        ok: processed.is_ok(),
                    });
                }
            }
            let output = processed?;
            dispatch(
                &self.node_id,
                self.unit.as_ref(),
                first.sequence,
                output,
                &self.outputs,
                &context,
            )?;
        }
        Ok(())
    }
}

pub(crate) type Inbound = Vec<Vec<Option<EdgeReceiver>>>;
pub(crate) type Outbound = Vec<Vec<Vec<EdgeSender>>>;

/// One bounded channel per graph edge. Both the finite-batch runtime and the
/// streaming session use this wiring so backpressure semantics stay identical.
pub(crate) fn wire_channels(plan: &ExecutionPlan) -> (Inbound, Outbound) {
    let mut inbound: Inbound = plan
        .nodes
        .iter()
        .map(|node| vec![None; node.unit.inputs().len()])
        .collect();
    let mut outbound: Outbound = plan
        .nodes
        .iter()
        .map(|node| vec![Vec::new(); node.unit.outputs().len()])
        .collect();

    for (index, edge) in plan.edges.iter().enumerate() {
        let (sender, receiver) = bounded(plan.queue_capacity);
        inbound[edge.to_node][edge.to_port] = Some(EdgeReceiver {
            channel: receiver,
            index,
        });
        outbound[edge.from_node][edge.from_port].push(EdgeSender {
            channel: sender,
            index,
        });
    }
    (inbound, outbound)
}

#[derive(Default)]
struct RunInstruments {
    profile: Option<ProfileStore>,
    trace: Option<TraceStore>,
    transport: Option<TransportStore>,
    edge_store: Option<EdgeStore>,
}

impl Runtime {
    pub fn new(registry: FlowRegistry) -> Self {
        Self {
            registry,
            pool: None,
        }
    }

    /// Create a runtime backed by a fixed-size, cross-run reusable worker pool.
    ///
    /// This is strictly opt-in: `Runtime::new` / `Runtime::default` keep using
    /// the original per-run scoped thread pipeline. Register custom units through
    /// [`Runtime::registry_mut`] before compiling.
    ///
    /// Pooled runs only use the pool when `capacity` is at least the compiled
    /// graph's node count. Otherwise they transparently fall back to the scoped
    /// thread path to avoid starving a bounded edge whose consumer has no free
    /// pool thread.
    ///
    /// The pool is sized for one run at a time: see the `# Concurrency` section on
    /// [`Runtime::run_plan_pooled`]. Use one runtime per thread if you need
    /// parallel workloads.
    pub fn with_worker_pool(capacity: usize) -> Self {
        Self {
            registry: FlowRegistry::default(),
            pool: Some(WorkerPool::new(capacity)),
        }
    }

    /// Configured worker-pool capacity, or `None` for the default runtime.
    pub fn worker_pool_capacity(&self) -> Option<usize> {
        self.pool.as_ref().map(WorkerPool::capacity)
    }

    pub fn registry_mut(&mut self) -> &mut FlowRegistry {
        &mut self.registry
    }

    pub fn compile(&self, spec: &GraphSpec) -> Result<ExecutionPlan> {
        ExecutionPlan::compile(spec, &self.registry)
    }

    pub fn run(&self, spec: &GraphSpec, value: Value) -> Result<RunResult> {
        self.run_many(spec, vec![value])
    }

    /// Convenience opt-in for one-frame request/response calls: compile, then
    /// execute on the calling thread. Equivalent to `run` except for the
    /// per-run worker threads and bounded channels, which are not created.
    pub fn run_single(&self, spec: &GraphSpec, value: Value) -> Result<RunResult> {
        let plan = self.compile(spec)?;
        self.run_single_frame(&plan, value)
    }

    /// A bounded worker/channel pipeline for finite source batches.
    ///
    /// v0.1 supports one source, one item per source sequence, and synchronized
    /// DAG fan-out/fan-in. It does not yet implement dynamic stream joins.
    pub fn run_many(&self, spec: &GraphSpec, values: Vec<Value>) -> Result<RunResult> {
        let plan = self.compile(spec)?;
        self.run_plan(&plan, values)
    }

    /// Opt-in pooled equivalent of [`Runtime::run_many`].
    ///
    /// Falls back to the default scoped thread path when this runtime has no
    /// worker pool or when the pool is smaller than the compiled graph. Like
    /// [`Runtime::run_plan_pooled`], it runs one pooled run at a time and reports
    /// an error if called again while a pooled run is still in flight.
    pub fn run_many_pooled(&self, spec: &GraphSpec, values: Vec<Value>) -> Result<RunResult> {
        let plan = self.compile(spec)?;
        self.run_plan_pooled(&plan, values)
    }

    /// Opt-in FlowUnit process timing. Does not include input waits, dispatch,
    /// source forwarding, thread setup, or scheduling overhead.
    pub fn run_many_profiled(&self, spec: &GraphSpec, values: Vec<Value>) -> Result<ProfiledRun> {
        let plan = self.compile(spec)?;
        let store: ProfileStore = Arc::new(Mutex::new(BTreeMap::new()));
        let result = self.run_plan_inner(
            &plan,
            values,
            RunInstruments {
                profile: Some(Arc::clone(&store)),
                ..RunInstruments::default()
            },
            None,
        )?;
        let node_process = store.lock().expect("profile mutex poisoned").clone();
        Ok(ProfiledRun {
            result,
            node_process,
        })
    }

    /// Opt-in, bounded per-frame process timeline. Input/output payloads are
    /// intentionally excluded. Traces are returned for successful runs only.
    pub fn run_many_traced(&self, spec: &GraphSpec, values: Vec<Value>) -> Result<TracedRun> {
        let plan = self.compile(spec)?;
        let trace = Arc::new(TraceCollector {
            origin: Instant::now(),
            buffer: Mutex::new(TraceBuffer::default()),
        });
        let result = self.run_plan_inner(
            &plan,
            values,
            RunInstruments {
                trace: Some(Arc::clone(&trace)),
                ..RunInstruments::default()
            },
            None,
        )?;
        let buffer = trace.buffer.lock().expect("trace mutex poisoned");
        let mut events = buffer.events.clone();
        events.sort_by(|a, b| {
            a.process_started_ns
                .cmp(&b.process_started_ns)
                .then_with(|| a.node_id.cmp(&b.node_id))
                .then_with(|| a.sequence.cmp(&b.sequence))
        });
        Ok(TracedRun {
            result,
            events,
            dropped_events: buffer.dropped_events,
        })
    }

    /// Opt-in channel API wall-time counters per FlowUnit worker.
    /// Receive times include upstream processing and end-of-stream probes;
    /// send times include API call overhead and bounded-channel backpressure.
    /// These are not isolated queue residency or pure transport overhead.
    pub fn run_many_transport_profiled(
        &self,
        spec: &GraphSpec,
        values: Vec<Value>,
    ) -> Result<TransportProfiledRun> {
        let plan = self.compile(spec)?;
        let store: TransportStore = Arc::new(Mutex::new(BTreeMap::new()));
        let result = self.run_plan_inner(
            &plan,
            values,
            RunInstruments {
                transport: Some(Arc::clone(&store)),
                ..RunInstruments::default()
            },
            None,
        )?;
        let node_transport = store.lock().expect("transport mutex poisoned").clone();
        Ok(TransportProfiledRun {
            result,
            node_transport,
        })
    }

    /// Opt-in, bounded per-Edge delivery intervals and API wall-time counters.
    /// The interval starts BEFORE send_timeout and ends AFTER recv_timeout.
    /// It includes send backpressure and scheduling; NOT isolated queue dwell.
    pub fn run_many_edge_traced(
        &self,
        spec: &GraphSpec,
        values: Vec<Value>,
    ) -> Result<EdgeTracedRun> {
        let plan = self.compile(spec)?;
        let edges = plan
            .edges
            .iter()
            .map(|edge| EdgeChannelProfile {
                from: format!(
                    "{}.{}",
                    plan.nodes[edge.from_node].id,
                    plan.nodes[edge.from_node].unit.outputs()[edge.from_port].name
                ),
                to: format!(
                    "{}.{}",
                    plan.nodes[edge.to_node].id,
                    plan.nodes[edge.to_node].unit.inputs()[edge.to_port].name
                ),
                ..EdgeChannelProfile::default()
            })
            .collect();
        let collector = Arc::new(EdgeCollector {
            origin: Instant::now(),
            buffer: Mutex::new(EdgeTraceBuffer {
                edges,
                deliveries: Vec::new(),
                dropped_deliveries: 0,
            }),
        });
        let result = self.run_plan_inner(
            &plan,
            values,
            RunInstruments {
                edge_store: Some(Arc::clone(&collector)),
                ..RunInstruments::default()
            },
            None,
        )?;
        let buffer = collector.buffer.lock().expect("edge mutex poisoned");
        let mut deliveries = buffer.deliveries.clone();
        deliveries.sort_by(|a, b| {
            a.receive_completed_ns
                .cmp(&b.receive_completed_ns)
                .then_with(|| a.from.cmp(&b.from))
                .then_with(|| a.to.cmp(&b.to))
                .then_with(|| a.sequence.cmp(&b.sequence))
        });
        Ok(EdgeTracedRun {
            result,
            edges: buffer.edges.clone(),
            deliveries,
            dropped_deliveries: buffer.dropped_deliveries,
        })
    }

    pub fn run_plan(&self, plan: &ExecutionPlan, values: Vec<Value>) -> Result<RunResult> {
        self.run_plan_inner(plan, values, RunInstruments::default(), None)
    }

    /// Opt-in pooled equivalent of [`Runtime::run_plan`].
    ///
    /// Reuses the runtime's fixed-size worker pool instead of spawning one thread
    /// per node. Produces the same outputs, node-scoped errors, bounded-channel
    /// backpressure and cooperative cancellation as the default path. Falls back
    /// to [`Runtime::run_plan`] when there is no pool or its capacity is smaller
    /// than the graph node count.
    ///
    /// # Concurrency
    ///
    /// A pooled runtime executes **one run at a time**. Calling this (or
    /// [`Runtime::run_many_pooled`]) while another pooled run is in flight on the
    /// same runtime returns [`FlowError::Execution`] rather than waiting. The
    /// pool's task channel and thread count are both sized for a single run's
    /// node count, so overlapping runs would enqueue more tasks than there are
    /// threads and deadlock. Callers that need parallel workloads should use one
    /// runtime per thread; the default `run` / `run_plan` paths are unaffected and
    /// stay freely concurrent.
    pub fn run_plan_pooled(&self, plan: &ExecutionPlan, values: Vec<Value>) -> Result<RunResult> {
        match self.pool.as_ref() {
            Some(pool) if pool.capacity() >= plan.nodes.len() => {
                // Hold the pool for the whole run; released on drop, so a failure
                // or panic on the run path cannot leave the pool claimed.
                let _slot = pool.try_begin_run()?;
                self.run_plan_inner(plan, values, RunInstruments::default(), Some(pool))
            }
            _ => self.run_plan(plan, values),
        }
    }

    /// Opt-in single-frame execution on the calling thread.
    ///
    /// Uses the same compiled plan, ports, type checks, ownership rules,
    /// terminal captures and node-scoped error wrapping as `run_plan`, but does
    /// not spawn one worker thread per node or allocate bounded edge channels.
    /// Intended for request/response style one-frame calls where the per-run
    /// thread spawn dominates the empty-operator transport cost.
    ///
    /// Default `run`/`run_plan` behaviour is unchanged; this is the rollback
    /// switch. Multi-frame batches must keep using the threaded pipeline.
    pub fn run_single_frame(&self, plan: &ExecutionPlan, value: Value) -> Result<RunResult> {
        let source = &plan.nodes[plan.source];
        let expected = source.unit.outputs()[0].data_type;
        if value.data_type() != expected {
            return Err(FlowError::Execution(format!(
                "source frame 0 is {:?}, expected {expected:?}",
                value.data_type()
            )));
        }
        let order = plan.topological_order()?;

        // Exactly one frame per edge for a single input frame.
        let mut inbound: Vec<Vec<Option<usize>>> = plan
            .nodes
            .iter()
            .map(|node| vec![None; node.unit.inputs().len()])
            .collect();
        let mut outbound: Vec<Vec<Vec<usize>>> = plan
            .nodes
            .iter()
            .map(|node| vec![Vec::new(); node.unit.outputs().len()])
            .collect();
        for (index, edge) in plan.edges.iter().enumerate() {
            inbound[edge.to_node][edge.to_port] = Some(index);
            outbound[edge.from_node][edge.from_port].push(index);
        }
        let mut frames: Vec<Option<Value>> = (0..plan.edges.len()).map(|_| None).collect();
        let mut captures: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for name in plan.terminal_names() {
            captures.insert(name, Vec::new());
        }

        let wrap = |node_id: &str, error: FlowError| FlowError::NodeExecution {
            node_id: node_id.to_owned(),
            message: error.to_string(),
        };
        let mut source_value = Some(value);
        for &node_index in &order {
            let node = &plan.nodes[node_index];
            // The source is driven directly, exactly like the threaded worker.
            let processed = if node_index == plan.source {
                vec![source_value.take().expect("single source frame")]
            } else {
                let mut inputs = Vec::with_capacity(node.unit.inputs().len());
                for slot in &inbound[node_index] {
                    let edge = slot.expect("validated input is connected");
                    inputs.push(
                        frames[edge]
                            .take()
                            .expect("single frame must reach every input once"),
                    );
                }
                node.unit
                    .process_owned(inputs, &node.config)
                    .map_err(|error| wrap(&node.id, error))?
            };
            if processed.len() != node.unit.outputs().len() {
                return Err(wrap(
                    &node.id,
                    FlowError::Execution(format!(
                        "node {} returned {} outputs, expected {}",
                        node.id,
                        processed.len(),
                        node.unit.outputs().len()
                    )),
                ));
            }
            for (port_index, value) in processed.into_iter().enumerate() {
                let port = &node.unit.outputs()[port_index];
                if value.data_type() != port.data_type {
                    return Err(wrap(
                        &node.id,
                        FlowError::Execution(format!(
                            "node {}.{} emitted {:?}, expected {:?}",
                            node.id,
                            port.name,
                            value.data_type(),
                            port.data_type
                        )),
                    ));
                }
                let edges = &outbound[node_index][port_index];
                if let Some((last, fanout)) = edges.split_last() {
                    // Fan-out clones only for the extra readers, as in dispatch.
                    for &edge in fanout {
                        frames[edge] = Some(value.clone());
                    }
                    frames[*last] = Some(value);
                } else {
                    let key = format!("{}.{}", node.id, port.name);
                    captures
                        .get_mut(&key)
                        .expect("terminal capture is initialized")
                        .push(value);
                }
            }
        }

        Ok(RunResult {
            outputs: captures,
            input_count: 1,
        })
    }

    /// Open a long-lived streaming session over an already compiled plan.
    ///
    /// Workers start immediately; the returned session owns a bounded ingress
    /// queue, a bounded egress queue, and explicit finish/close lifecycle.
    pub fn open_stream(
        &self,
        plan: &ExecutionPlan,
        options: StreamOptions,
    ) -> Result<StreamSession> {
        StreamSession::open(plan, options)
    }

    /// Compile `spec` and open a streaming session over it.
    pub fn stream(&self, spec: &GraphSpec, options: StreamOptions) -> Result<StreamSession> {
        let plan = self.compile(spec)?;
        StreamSession::open(&plan, options)
    }

    fn run_plan_inner(
        &self,
        plan: &ExecutionPlan,
        values: Vec<Value>,
        instruments: RunInstruments,
        pool: Option<&WorkerPool>,
    ) -> Result<RunResult> {
        let expected = plan.nodes[plan.source].unit.outputs()[0].data_type;
        for (index, value) in values.iter().enumerate() {
            if value.data_type() != expected {
                return Err(FlowError::Execution(format!(
                    "source frame {index} is {:?}, expected {expected:?}",
                    value.data_type()
                )));
            }
        }
        let count = values.len();
        let cancelled = Arc::new(AtomicBool::new(false));
        let errors: FirstError = Arc::new(Mutex::new(None));
        let captures: Captures = Arc::new(Mutex::new(BTreeMap::new()));

        {
            let mut entries = captures.lock().expect("capture mutex poisoned");
            for name in plan.terminal_names() {
                entries.insert(name, Vec::new());
            }
        }

        let (mut inbound, mut outbound) = wire_channels(plan);
        let mut workers = Vec::with_capacity(plan.nodes.len());
        let mut source_values = Some(values);
        for (index, node) in plan.nodes.iter().enumerate() {
            let inputs: Vec<_> = inbound[index]
                .iter_mut()
                .map(|receiver| receiver.take().expect("validated input is connected"))
                .collect();
            let worker = Worker {
                node_id: node.id.clone(),
                unit: Arc::clone(&node.unit),
                config: node.config.clone(),
                inputs,
                outputs: std::mem::take(&mut outbound[index]),
                source_values: if index == plan.source {
                    source_values.take()
                } else {
                    None
                },
                source_stream: None,
                captures: Arc::clone(&captures),
                egress: None,
                cancelled: Arc::clone(&cancelled),
                errors: Arc::clone(&errors),
                profile: instruments.profile.clone(),
                trace: instruments.trace.clone(),
                transport: instruments.transport.clone(),
                edge_store: instruments.edge_store.clone(),
            };
            workers.push((node.id.clone(), worker));
        }

        match pool {
            Some(pool) if pool.capacity() >= plan.nodes.len() => {
                let worker_count = workers.len();
                // Completion slots match the task count, so task/result signalling
                // never buffers beyond the pool capacity.
                let (done_tx, done_rx) = bounded::<()>(worker_count.max(1));
                let mut submit_error = None;
                for (failing_node_id, worker) in workers {
                    let worker_errors = Arc::clone(&errors);
                    let worker_cancelled = Arc::clone(&cancelled);
                    let done_tx = done_tx.clone();
                    let task: PoolTask = Box::new(move || {
                        // Keep the worker (and its edge endpoints) alive until the
                        // failure is recorded, then always signal completion so the
                        // run cannot hang even if the unit panics.
                        let mut worker = worker;
                        match catch_unwind(AssertUnwindSafe(|| worker.execute())) {
                            Ok(Ok(())) => {}
                            Ok(Err(error)) => remember_error(
                                &worker_errors,
                                &worker_cancelled,
                                FlowError::NodeExecution {
                                    node_id: failing_node_id,
                                    message: error.to_string(),
                                },
                            ),
                            Err(_) => remember_error(
                                &worker_errors,
                                &worker_cancelled,
                                FlowError::Execution("worker thread panicked".to_owned()),
                            ),
                        }
                        let _ = done_tx.send(());
                    });
                    if let Err(error) = pool.submit(task) {
                        submit_error = Some(error);
                        break;
                    }
                }
                drop(done_tx);
                for _ in 0..worker_count {
                    if done_rx.recv().is_err() {
                        break;
                    }
                }
                if let Some(error) = submit_error {
                    remember_error(&errors, &cancelled, error);
                }
            }
            _ => {
                std::thread::scope(|scope| {
                    let mut handles = Vec::with_capacity(workers.len());
                    for (failing_node_id, worker) in workers {
                        let worker_errors = Arc::clone(&errors);
                        let worker_cancelled = Arc::clone(&cancelled);
                        handles.push(scope.spawn(move || {
                            // Keep the worker (and its edge endpoints) alive until
                            // the failure is recorded, so upstream never mistakes a
                            // shutdown caused by this node for an independent error.
                            let mut worker = worker;
                            if let Err(error) = worker.execute() {
                                remember_error(
                                    &worker_errors,
                                    &worker_cancelled,
                                    FlowError::NodeExecution {
                                        node_id: failing_node_id,
                                        message: error.to_string(),
                                    },
                                );
                            }
                        }));
                    }
                    for handle in handles {
                        if handle.join().is_err() {
                            remember_error(
                                &errors,
                                &cancelled,
                                FlowError::Execution("worker thread panicked".to_owned()),
                            );
                        }
                    }
                });
            }
        }

        if let Some(error) = errors.lock().expect("error mutex poisoned").take() {
            return Err(error);
        }
        let mut outputs = BTreeMap::new();
        let mut entries = captures.lock().expect("capture mutex poisoned");
        for (name, frames) in entries.iter_mut() {
            frames.sort_by_key(|frame| frame.sequence);
            outputs.insert(
                name.clone(),
                frames.drain(..).map(|frame| frame.value).collect(),
            );
        }
        Ok(RunResult {
            outputs,
            input_count: count,
        })
    }
}
