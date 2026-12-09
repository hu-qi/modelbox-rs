# Architecture decision record: v0.1 Rust Core

Status: accepted for prototype, 2026-10-11.

## Target

A small, testable CPU-first execution engine which preserves the design value of the old ModelBox dataflow system without recreating its historical C++ ABI. The repository must build without any vendor SDK.

## Pipeline

1. Deserialize native JSON into GraphSpec.
2. Validate node IDs and port schemas, resolve registered units, ensure every input has exactly one producer, reject mismatched types and directed cycles.
3. Construct an ExecutionPlan and bounded channel for every graph edge.
4. Spawn one worker per node. The source publishes numbered frames. Non-source workers read the frame with the next sequence from every input, invoke a registered FlowUnit, and publish validated outputs.
5. Capture every unconnected output port, sort frames by source sequence, return a serializable result.

## Invariants

- Graphs are static DAGs; one source per graph. No multi-writer input.
- Exactly one frame per input per source sequence, or execution fails.
- Port types must be equal at compile time. All produced values are checked at runtime.
- Every edge uses a finite-size channel. A slow consumer causes an upstream producer to block.
- Cancellation is signaled using a shared atomic; timed channel operations periodically check it.
- Source order is preserved at each terminal independently of scheduling.
- Rust trait objects are a **source-compatible Rust extension API**, not a stable shared-library ABI.
- No claim of cross-device zero-copy or original ModelBox plugin compatibility.

## Streaming session (P2-01)

`Runtime::open_stream(plan, StreamOptions)` keeps the same one-thread-per-node and
bounded-per-edge pipeline but replaces the finite source batch with a bounded
**ingress** queue and terminal capture with a bounded **egress** queue:

~~~text
caller --ingest--> [bounded ingress] --> source worker --> bounded edges --> terminal workers
       --> [bounded egress] --> caller (next_frame)
~~~

- Both queues are finite and configurable (`ingress_capacity`, `egress_capacity`,
  1..=65536, default 16). A full ingress queue blocks `ingest`; a caller that stops
  consuming fills egress, blocks terminal workers, and that backpressure propagates
  upstream to `ingest`. There is no unbounded buffering in this path.
- The session owns a monotonic `FrameId` (from 1) per ingested frame. One frame
  carries the same id on every terminal port, so results are correlatable
  end-to-end. An id is reserved only after the source type and closed-session
  checks pass: a frame rejected by those checks consumes no id. Once a frame has
  entered the bounded send loop its id is already reserved, so a frame rejected
  there for any reason (`ingest_timeout` expiration, session cancellation, or a
  disconnected ingress) consumes one id; identifiers are increasing but not
  necessarily gapless.
- Lifecycle is explicit: `finish` closes the input, drains while workers converge
  (draining must interleave with joining, otherwise a full egress queue deadlocks),
  joins every worker and returns a `StreamSummary`; `close`/`cancel(reason)` signal
  the shared cancellation atomic, abandon in-flight terminal frames, join and
  report the cancelled summary. Terminal state is sticky: repeating `finish`/`close`
  returns the recorded outcome instead of joining again.
- `ingest` and `next_frame` take `&self`, so one session can be shared by a
  producer and a consumer thread; `finish`/`close` take `&mut self`.
- A FlowUnit panic is caught per worker and recorded as a node-scoped error: it
  signals cancellation immediately and surfaces through `next_frame*`/`finish`/
  `close` with the failing node id, rather than only after the worker join.
- Boundaries: still exactly one source, static DAG, one frame per sequence per
  edge, no windowed join or multi-source semantics. A third-party FlowUnit blocked
  inside `process` cannot be interrupted, so `close` waits for that call to return;
  worker isolation, pooling and long-running resource reclamation remain P2-02.

## Operational boundaries

The finite-batch path (`run_plan`) materializes all input frames before execution and all captured output frames after execution, and its backpressure bounds edge queues but not source batch storage or returned outputs. The streaming session (P2-01) materializes neither: it ingests frames one at a time and bounds the whole caller-to-caller path (ingress, edges, egress). It is not a zero-copy streaming system. A worker per node is chosen for correctness and clarity, not scaling to thousands of nodes.

There is no forced thread termination. A third-party FlowUnit which blocks indefinitely inside process cannot currently be cancelled. Device isolation, worker supervision, and process-level recovery are future milestones.

## Near-term design choices

- Keep Flow IR independent of hardware vendors; design versioned format before exposing an external compatibility promise.
- DeviceBackend capability negotiation must report whether zero-copy transport actually exists. Explicit copies are allowed.
- Use C ABI/FFI or IPC for legacy C++ interoperability, not Rust trait-object layout.
- Use ONNX Runtime to bootstrap inference rather than implementing operators anew.
- Share portable IR concepts with PyOH-Flow where useful; never assume its MCU runtime can use host-sized threads or buffers.

## Provenance

The original open-source project is at https://github.com/modelbox-ai/modelbox. This repository is independently developed and is not an official project of its upstream maintainers.
