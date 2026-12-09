# Issue #58 — Worker lifecycle, optional pooling, and long-run verification

## Context

`Runtime::run_plan` currently spawns one scoped OS thread per graph node for every
run and tears them down when the run ends. Channels are bounded and both send and
receive poll with a 20 ms timeout plus a shared cancellation flag, but the
following properties were not covered by tests or documentation:

- sustained/long-running execution (soak),
- downstream failure/disconnect while upstream still produces frames,
- abnormal worker abort (panic),
- repeated start/stop of runs without deadlock or leaked threads,
- frame-loss semantics under bounded-queue backpressure,
- an explicit, honest position on third-party FlowUnits that block forever.

## Goals

1. Add an **opt-in, reversible** worker-pool mode that reuses OS threads across
   runs. Default behaviour (per-run scoped threads) must remain unchanged.
2. Verify the lifecycle guarantees above with CI-sized tests, plus a documented
   full-soak procedure and an ignored long-soak test for release/manual runs.
3. State the isolation strategy for infinitely blocking third-party FlowUnits:
   **no in-process forced cancellation is promised**. A blocked unit blocks its
   worker thread; callers should isolate untrusted units out of process and use a
   watchdog/process supervision strategy.
4. Update `docs/TODO.md` P2-02 and add a lifecycle document.

## Non-goals

- No streaming API change (`run_plan` stays batch-oriented; P2-01).
- No preemptive cancellation, thread interruption, or `pthread_cancel`-style
  tricks. Rust has no safe thread-kill primitive and the runtime will not pretend
  it has one.
- No change to FlowUnit trait, channel capacity semantics, or output ordering.

## Design

### Default path (unchanged)

`run_plan_inner` keeps creating one `Worker` per node and runs it on a scoped
thread. All threads are joined before the run returns. A worker error (including
a panic) stores a `FirstError`, sets the shared cancellation flag, and every
other worker exits at its next cancellation check or 20 ms channel probe. A
downstream worker that exits drops its receivers; upstream `send_timeout` then
observes `Disconnected` and returns an execution error, so bounded channels
cannot deadlock on a dead downstream.

### Opt-in worker pool

`Runtime::with_worker_pool(capacity)` enables a pool of `capacity` reusable
threads. Each run submits one job per node; jobs run every `Worker::execute`
exactly as before. After all jobs report completion the runtime proceeds with
the existing result collection. The pool is owned by the `Runtime`; dropping it
closes the job channel and joins the pool threads.

Safety rule: a bounded pipeline can only make progress when all nodes of a run
are running concurrently. Therefore the pool is used **only when
`capacity >= node_count`**. Otherwise the runtime transparently falls back to
the scoped-thread path for that run. This keeps the pool opt-in, avoids
starvation deadlocks, and makes rollback a one-line change (drop the builder
call).

### Cancellation and failure semantics

- `FlowUnit::process`/`process_owned` returning `Err` → run fails with
  `NodeExecution`, cancellation propagates.
- Panic inside a worker → caught per worker, converted to
  `Execution("worker thread panicked")`, cancellation propagates; the pool
  thread survives because jobs are panic-isolated.
- Downstream disconnect → upstream send returns an error; no infinite retry.
- Frames are never silently dropped: a timed-out bounded send retains the frame
  and retries until delivered, cancelled, or disconnected. Telemetry sampling
  (`dropped_deliveries`, `dropped_events`) is metadata-only and separate from
  execution.
- Third-party FlowUnit blocking forever inside `process_owned` cannot be
  cancelled in-process. Its worker thread (scoped or pooled) stays blocked and
  the run does not complete. Isolation must be process-level.

## Acceptance mapping

| Requirement | Implementation |
| --- | --- |
| Optional worker reuse/pooling, reversible | `Runtime::with_worker_pool`, default off, fallback when capacity < nodes |
| Long soak | CI-sized soak test + `#[ignore]` full-soak test + documented procedure |
| Downstream disconnect | failing-downstream test with bounded queue and many frames |
| Abnormal abort | panicking-worker test (scoped and pooled paths) |
| Loop start/stop, no deadlock | repeated-run test under a time bound |
| Frame-loss semantics / resource reclaim | ordered all-frames test under backpressure; RAII channels and pool drop join |
| No forced in-process cancellation claim | documented explicitly in spec and `docs/worker-lifecycle.md` |