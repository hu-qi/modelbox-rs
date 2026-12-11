# Worker pool (opt-in)

Status: opt-in API, Issue #101 (P2-02b). The default `Runtime::run` /
`Runtime::run_plan` path is unchanged and remains the rollback baseline.

## What it is

`Runtime::with_worker_pool(capacity)` creates a runtime backed by a fixed-size
pool of OS threads. `Runtime::run_plan_pooled` / `Runtime::run_many_pooled`
reuse those threads across runs instead of spawning one thread per node per run.

```rust
use modelbox_core::{Runtime, Value};

let mut runtime = Runtime::with_worker_pool(4);
// register custom units through runtime.registry_mut() if needed
let result = runtime.run_many_pooled(&spec, values)?;
```

The pool is created once (at runtime construction) and joined when the runtime is
dropped. It is **not** a feature flag and does not alter any existing entry point:

| Entry point | Executor |
|---|---|
| `run`, `run_many`, `run_plan` | default scoped thread pipeline (unchanged) |
| `run_single` / `run_single_frame` | calling thread (unchanged, Issue #51) |
| `run_many_pooled`, `run_plan_pooled` | opt-in worker pool |

A runtime built with `Runtime::new` / `Runtime::default` has no pool, so the
pooled entry points transparently fall back to the default scoped path.

## Thread model

- `capacity` fixed worker threads are spawned once and reused.
- Each run still builds its **own** run-scoped context: terminal captures,
  cancellation flag, first-error slot, and one bounded channel per graph edge.
  The pool only reuses threads; no mutable run state crosses runs.
- A run submits one task per node. The task runs exactly the same `Worker`
  struct used by the default path (`dispatch`, type checks, terminal capture,
  ownership rules, profiling hooks).
- **Fallback rule:** if `capacity < graph node count`, the pooled entry point
  calls the default `run_plan` instead. With fewer threads than runnable nodes a
  bounded edge channel can otherwise starve the downstream node (all threads
  blocked on send to a node whose task has no free thread), which is a
  deadlock. Falling back is safer than blocking on pool slots.

## Concurrency (one pooled run at a time)

The pool's two bounds — `capacity` threads and a `capacity`-slot task channel —
are sized for **a single run**, so a pooled runtime executes **one run at a
time**. A second `run_plan_pooled` / `run_many_pooled` call on the same runtime
while a pooled run is in flight returns `FlowError::Execution`
(`worker pool runtime is already running a pooled run`) immediately; it does not
queue and does not wait.

This is a contract, not an incidental limitation. `Runtime` is `Sync` and the
pooled entry points take `&self`, so the type system permits concurrent calls
while the queue sizing above does not. Two interleaved runs enqueue more tasks
than the channel holds and occupy more waiters than there are threads: a node
blocked in `receive` keeps its thread while its own upstream task is still
queued with no free worker left to run it, and every pool thread ends up blocked.
That is a hard deadlock, so refusing the second run is the safe outcome; failing
fast also keeps a caller's mistake from becoming an unbounded hang.

- Use **one runtime per thread** for parallel workloads (`Runtime::with_worker_pool`
  is cheap relative to a run for finite batches).
- The default `run` / `run_many` / `run_plan` paths are unaffected: they do not
  touch the pool and stay freely concurrent.
- Reentrancy is refused on the same terms: a `FlowUnit` that calls back into a
  pooled run on its own runtime from `process()` gets the same error instead of
  deadlocking.
- The slot is released on drop, so a failed or panicking run does not leave the
  pool claimed.

## Queues and backpressure

Pooling does not add a new unbounded buffer.

- Per-edge channels stay bounded by the compiled plan's `queue_capacity`.
- The pool task channel is bounded by `capacity`. Because only one run drives the
  pool at a time (see above), a run enqueues at most `node_count <= capacity`
  tasks, so enqueueing cannot exceed the bound. This argument does **not** extend
  to overlapping runs — that is exactly why overlapping runs are refused.
- Per-run completion signalling uses a bounded slot per node, so there is no
  unbounded result buffering.

Because the per-edge semantics are the same, a slow downstream still propagates
backpressure to upstream workers exactly as in the default path.

## Cancellation and failure convergence

The pooled path reuses the default path's `FirstError` + `cancelled` semantics:

- The first `Err` (or an output type/length mismatch) is recorded and sets the
  shared cancellation flag.
- Other workers observe cancellation between receives/sends; the receive and
  send loops poll in 20 ms slices, so the run converges in bounded time once
  cooperative workers return.
- A panic inside a node is caught per task and surfaced as a `FlowError`
  (`execution error: worker thread panicked`), matching the default path's join
  error handling. The pool thread survives and keeps serving.
- A run waits for its own node tasks to finish before returning. That wait is
  bounded by the cooperative checks above, not by the pool lifetime.

**Not promised:** preempting a third-party `FlowUnit` that blocks indefinitely
inside `process()` / `process_owned()`. Such a unit is not interruptible from
another thread; cancellation only takes effect after it returns. This is the
same limitation as the streaming and default paths. See
[`streaming-limits.md`](streaming-limits.md).

## Reclamation

`Drop for Runtime` closes the pool task channel and joins every pool thread.
No detached worker thread survives the runtime. Start/stop cycles, repeated
runs, and drop reclamation are covered by
`crates/modelbox-core/tests/worker_pool.rs`.

`modelbox_core::worker_pool_live_threads()` exposes the process-wide live pool
thread count as a diagnostic; it returns to its previous value after drop.

## Additivity (what it can and cannot solve)

What pooling removes: the per-run cost of spawning one OS thread per node and
joining them, for finite-batch `run_many` workloads that reuse a runtime. An
empty-operator identity graph on the YOLOv8 transport input (`1x3x640x640` f32)
shows the same-environment Release A/B in
`benchmarks/baselines/2026-12-11-linux-aarch64-worker-pool-ab.json` (A =
`run_plan`, B = `run_plan_pooled`, three runs, median of each):

- A p50 ≈ 0.099–0.130 ms/run, B p50 ≈ 0.024–0.025 ms/run;
- paired median delta ≈ 0.072–0.097 ms/run; median speedup ≈ 4.0–5.2x.

Those numbers measure per-run worker/channel/capture overhead only. They are not
model latency and do not scale with model compute.

What pooling does **not** solve:

- It does not make per-node work additive by itself: a DAG's critical path is
  still bounded by its slowest serialized node and by edge backpressure.
- It does not preempt a blocked `FlowUnit` `process()` call (no OS-level
  interruption or process isolation).
- It does not reduce bounded queue memory or remove the need to size
  `queue_capacity`; a too-small queue can still throttle throughput.
- It does not change streaming semantics; streaming sessions have their own
  long-lived worker lifecycle.

## Evidence

- Equivalence, fallback, error/panic, convergence, backpressure, drop
  reclamation, and concurrent-call refusal:
  `crates/modelbox-core/tests/worker_pool.rs`.
- Harness: `crates/modelbox-core/examples/worker_pool_ab.rs`.
- Archived A/B: `benchmarks/baselines/2026-12-11-linux-aarch64-worker-pool-ab.json`.