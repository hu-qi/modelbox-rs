# Issue #58 — Task breakdown

- [x] T1: refactor worker launch into reusable panic-isolated jobs
- [x] T2: implement `WorkerPool` + `Runtime::with_worker_pool`
- [x] T3: pooled execution path with capacity/node-count fallback
- [x] T4: lifecycle tests (pool reuse, backpressure, disconnect, panic, loop, soak)
- [x] T5: ignored full-soak test with env-configurable rounds
- [x] T6: `docs/worker-lifecycle.md` + `docs/TODO.md` P2-02 update
- [x] T7: fmt / clippy / test verification