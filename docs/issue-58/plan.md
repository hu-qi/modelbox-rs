# Issue #58 — Implementation plan

1. **Runtime refactor (no behaviour change)**
   - Extract the per-node worker launch into a `WorkerJob` closure used by both
     execution paths.
   - Catch worker panics uniformly and convert them to `FlowError` instead of
     relying on `JoinHandle::is_err`, so the pooled path has identical semantics.
   - Keep the scoped-thread path as the default.

2. **Optional worker pool**
   - Add a private `WorkerPool` (bounded job channel, N threads, completion
     channel, `Drop` that closes and joins).
   - Add `Runtime::with_worker_pool(capacity)` builder; default `None`.
   - In `run_plan_inner`, use the pool only when `capacity >= plan.nodes.len()`,
     otherwise fall back to scoped threads and note it in docs.

3. **Tests (`crates/modelbox-core/tests/worker_lifecycle.rs`)**
   - Pooled run produces identical outputs and reuses threads across runs.
   - Pooled + default runs under fan-out backpressure keep every frame in order.
   - Failing downstream with `queue_capacity = 1` and 500 frames fails fast,
     proving no upstream send/receive deadlock.
   - Panicking worker aborts the run quickly on both execution paths.
   - 50 sequential start/stop runs complete without deadlock.
   - CI-sized soak (rounds × frames) completes with exact output counts.
   - `#[ignore]` full-soak test with env-configurable rounds for release runs.

4. **Docs**
   - `docs/worker-lifecycle.md`: pool usage, guarantees, non-guarantees, full
     soak procedure, blocked-FlowUnit isolation guidance.
   - Update `docs/TODO.md` P2-02 checkbox and summary line.

5. **Verification**
   - `cargo fmt --check`, `cargo clippy -p modelbox-core --all-targets`, and
     `cargo test -p modelbox-core` (debug), plus release run of the soak test.