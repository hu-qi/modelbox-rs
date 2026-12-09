# Worker lifecycle, optional pooling, and long-run verification

`Runtime::run_plan` executes a graph by running one `Worker` per node over
bounded channels. This document describes the worker lifecycle guarantees added
for P2-02, the opt-in worker-pool mode, and the limits that remain explicit.

## Default execution path

- One scoped OS thread per graph node per run. Threads join before the run
  returns.
- Channels are bounded by `queue_capacity`. Send and receive poll with a 20 ms
  timeout while checking a shared cancellation flag.
- A worker error (`FlowUnit::process`/`process_owned` returning `Err`) stores the
  first `FlowError`, sets cancellation, and every other worker exits at its next
  cancellation check or channel probe.
- A downstream worker that exits drops its receivers. Upstream `send_timeout`
  then reports `Disconnected` as an execution error, so a dead downstream cannot
  leave upstream workers retrying forever.
- A panic inside a worker is caught per worker, converted to
  `execution error: worker thread panicked`, and cancellation propagates. The
  runtime itself does not unwind.
- No frames are silently dropped: a timed-out bounded send retains its frame and
  retries until delivered, cancelled, or disconnected. Telemetry sampling
  counters (`dropped_events`, `dropped_deliveries`) are metadata-only.

## Opt-in reusable worker pool

```rust
let runtime = Runtime::default().with_worker_pool(8);
```

- The pool owns `capacity` OS threads that live across runs of the same
  `Runtime`. Each run submits one job per node; each job runs the same
  `Worker::execute` used by the scoped path.
- The pool is used only when `capacity >= plan.node_count()`. With a smaller
  capacity the run transparently falls back to the scoped-thread path, because
  a bounded pipeline needs all of its nodes scheduled concurrently to make
  progress. This avoids starvation deadlocks.
- `capacity == 0` disables pooling. Removing the builder call restores the
  default behaviour, so the feature is opt-in and reversible.
- Dropping the `Runtime` closes the job channel and joins the pool threads.
  Jobs are panic-isolated so one panicking node does not lose a pool thread.

Recommended capacity: the number of graph nodes, or more if a single `Runtime`
serves graphs of varying sizes.

## Guarantees verified by tests

`crates/modelbox-core/tests/worker_lifecycle.rs` covers:

| Property | Test |
| --- | --- |
| Pooled results match default results across repeated runs | `pooled_runtime_reuses_workers_and_matches_default_outputs` |
| Pool smaller than node count falls back without deadlock | `undersized_pool_falls_back_to_scoped_workers_without_deadlock` |
| No frame loss or reordering under bounded-queue backpressure | `bounded_backpressure_keeps_every_frame_in_order` |
| Downstream failure (disconnect) does not deadlock upstream | `failing_downstream_does_not_deadlock_upstream` |
| A panicking worker aborts the run on both paths | `panicking_worker_is_reported_on_scoped_path`, `..._pooled_path` |
| 50 sequential start/stop runs complete | `repeated_start_stop_does_not_deadlock` |
| CI-sized soak keeps exact outputs | `shortened_soak_keeps_exact_outputs_under_repeated_load` |
| Full soak (ignored, release/manual) | `full_soak_repeats_until_configured_rounds` |

## Non-guarantees: blocked third-party FlowUnits

The runtime does **not** promise in-process forced cancellation, thread
interruption, or a safe thread-kill primitive. Rust offers no such primitive,
and the pool deliberately does not pretend otherwise.

A third-party `FlowUnit` that blocks forever inside `process_owned` blocks its
worker thread (scoped or pooled) and the run never completes. The bounded
channels still prevent unrelated deadlocks, but they cannot preempt that unit.
Isolation strategy for untrusted units:

1. Run untrusted FlowUnits out of process (separate worker process / CLI worker)
   so a watchdog can kill and restart the process.
2. Keep the in-process runtime for trusted units, with channel timeouts as the
   only backpressure bound.
3. Do not expose an in-process "cancel" API that claims to stop a blocked unit.

## Long soak method

CI runs the shortened soak test on every test run. For release or manual
verification, run the ignored full-soak test with configurable rounds and
frames:

```bash
MODELBOX_SOAK_ROUNDS=200 MODELBOX_SOAK_FRAMES=1000 \
  cargo test -p modelbox-core --release --test worker_lifecycle -- --ignored
```

The default (when the env vars are absent) is 200 rounds × 1000 frames. The
soak asserts exact frame counts and the last-frame output after every round, so
a lost frame, deadlock, or wrong ordering fails the test. Run it on the target
platform after changes to the runtime, channel capacity, or FlowUnit trait.

Resource reclamation: channels, captures, senders, and receivers are RAII
handles dropped at the end of each run; pool threads and their job channel are
joined on `Runtime` drop. The soak keeps these bounded across rounds.