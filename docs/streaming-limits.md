# Streaming limits, backpressure and shutdown semantics

Scope: `Runtime::open_stream` → `StreamSession`. This document is the authoritative
statement of **what is guaranteed** and **what is explicitly not promised**, following
Issue #3's "document limits and metrics; avoid promises of immediate forced thread
cancellation" requirement.

## Bounded memory

| Queue | Bound | Observer |
|---|---|---|
| ingress (`StreamOptions::new(ingress, egress)`) | `ingress` frames | `ingest` blocks/`ingest_timeout` returns `Stream` error |
| per-edge channels | graph `queue_capacity` | producer node blocks |
| egress | `egress` frames | `next_frame_timeout` returns `Stream` error |

All queues are **bounded**; there is no unbounded buffering anywhere on the streaming
path. A slow consumer therefore applies backpressure instead of growing memory —
proven by `tests/streaming.rs::egress_backpressure_stalls_producer_when_consumer_stops`
and `tests/stream_failure_injection.rs::consumer_stops_reading_then_finish_still_drains_without_deadlock`.

## Shutdown semantics

| Call | Meaning |
|---|---|
| `finish()` | Close ingress, drain the pipeline, join every worker, return a summary. Errors recorded by workers are returned instead of a summary. |
| `close()` | Alias for `cancel("closed by caller")`. |
| `cancel(reason)` | Stop the pipeline immediately, record the reason, return already-queued terminal frames. |

**Cooperative cancellation only.** A third-party `FlowUnit` blocked inside `process`
cannot be interrupted from another thread; `cancel` returns only after that call
returns. `tests/stream_failure_injection.rs::blocked_unit_delays_cancel_but_returns_within_bound`
pins this semantics (cancel waits at least the blocking duration, but is bounded by the
unit returning). Worker isolation / forced termination is **not** implemented — it would
require processes or OS-level signals, which this crate deliberately does not promise.
The opt-in worker pool (`docs/worker-pool.md`) reuses threads across finite-batch runs
but does **not** change these streaming or preemption semantics.

## Error propagation

- A `FlowUnit` returning `Err` or panicking becomes a terminal stream error carrying the
  **node id**, and the session rejects further `ingest` calls.
- A downstream failure that happens after some frames have already been delivered must
  surface as `Err`, not as a clean end-of-stream; this is asserted by
  `downstream_failure_after_first_frame_is_reported_with_node_id`.
- `Ok(None)` from `next_frame*` means *clean* end of stream (every ingress frame was
  consumed and all workers exited normally).

## Metrics

`StreamSession` exposes: `frames_ingested()`, `frames_received()`, `is_cancelled()`,
`terminal_ports()`; `StreamSummary` carries `frames_ingested`, `frames_received`,
`frames` (not yet returned), `cancelled`, `close_reason`. Per-run resource usage is
available through `memstat` (`run-memory`) and trace events.

## Soak coverage (honest statement)

`tests/stream_failure_injection.rs::soak_1000_frames_with_tiny_queues_loses_nothing`
is a **compressed soak**: 1000 frames with `ingress=4` / `egress=4`, a concurrent
producer and consumer, asserting zero loss and bounded completion time.

A **24-hour** soak has **not** been run; it requires a long-lived host. The compressed
test plus bounded queues are the current evidence. This is deliberately stated rather
than implied.

## Out of scope (no promise)

- Forced thread termination of a blocked FlowUnit.
- Forced preemption of a blocked FlowUnit by worker pooling. Pooling removes per-run
  thread spawn overhead for finite batches (`docs/worker-pool.md`) but cannot interrupt a
  `process()` call already running on a pool thread.
- Windowed joins, multi-source graphs, dynamic reconfiguration while streaming.
- Long-running resource reclamation guarantees beyond `finish`/`cancel`.

## Reproducible soak harness (2026-12-11)

`cargo run --release -p modelbox-core --example stream_soak -- <seconds> <ingress> <egress> [frame_budget]`

Reports ingested/received frames, per-frame end-to-end latency percentiles, and error counts. It also states
whether the run ended at the requested **deadline** or hit the **frame budget** — a budget-limited run must not
be reported as "soaked for N seconds".

Measured on an Apple M4 Mac mini (Release, 60 s, ingress/egress = 16/16, empty operator):
**4,651,487 frames, 77.5k frames/s, 0 ingest/receive errors**, end-to-end p50 0.011 ms, p95 0.020 ms,
p99 0.048 ms, max 10.08 ms (single outlier). Archive:
`benchmarks/baselines/2026-12-11-macos-arm64-stream-soak-60s.json`.

Limits that still stand:

- 60 s ≠ 24 h; no multi-hour leak claim is made.
- The operator is trivial, so this measures transport/queue overhead, not model latency.
- A third-party FlowUnit blocking inside `process()` still cannot be preempted; only cooperative
  cancellation is guaranteed.

## Lifecycle stress (start/stop loops)

`crates/modelbox-core/tests/stream_lifecycle_stress.rs` covers the "repeated start/stop, no deadlock" part of
P2-02:

- 40 rounds of `open_stream → ingest 8 frames → read 1 frame → cancel`; each round asserts the summary counts
  only its own ingress and completes under 10 s (a deadlock fails the test instead of hanging silently);
- frame ids are **re-assigned from the same base in every new session** and never carry over. Observed base is
  `1`; the test asserts strict monotonicity plus cross-round equality instead of pinning the base value;
- repeated `finish` is idempotent (same summary, no double counting);
- `cancel` after `finish` may report an error but must not panic or block.

Worker thread reuse for finite-batch `run_many` is now available as an opt-in path
(`docs/worker-pool.md`); it does not cover streaming sessions, a 24 h soak, or process-level
isolation/preemption of a FlowUnit that blocks inside `process()`.

### 15-minute soak (2026-12-11)

Same harness, 900 s, ingress/egress 16/16, empty operator: **70,536,389 frames, 78.4k frames/s,
0 ingest/receive errors, 0 lost frames**, end-to-end p50 0.011 ms / p95 0.022 ms / p99 0.048 ms,
max 13.8 ms (single outlier). Archive:
`benchmarks/baselines/2026-12-11-macos-arm64-stream-soak-15m.json`.

p50 and p99 are **identical to the 60 s run** (0.011 / 0.048 ms), which is the interesting part: latency
did not drift over 15× the duration. That still does **not** make this a 24 h soak — it is 15 minutes,
one session, one trivial operator, and no process-level memory-growth sampling was captured.

## RSS sampling, and a leak the instrument found in itself

`stream_soak` now samples process RSS every `--rss-interval-seconds` (5th positional argument, default 60)
through `modelbox_core::process_memory()` and reports the series plus a least-squares slope in KiB/min.

**The first run of this feature reported +34 MiB/min of growth.** That was not the runtime: the harness kept
every frame latency in an unbounded `Vec` (4.4M frames × 16 B ≈ 70 MB in two minutes). The measurement
instrument was the leak. `stream_soak` now uses reservoir sampling (Algorithm R, cap 200 000 samples) and
reports `latency_samples_kept` / `latency_samples_seen` so the sampling basis is visible.

After the fix, two runs:

| run | frames | RSS first → last | slope | p50 / p99 |
|---|---|---|---|---|
| 2 min | 4 312 749 | 5 712 → 5 792 KiB (**+80 KiB**) | +26.5 KiB/min | 0.027 / 0.069 ms |
| 10 min | 46 081 764 | 5 696 → 5 856 KiB (**+160 KiB**) | **+11.4 KiB/min** (≈ 0.2 %/h) | 0.011 / 0.057 ms |
| **6 h** | **1 682 951 869** | 5 728 → 5 312 KiB (**−416 KiB**) | **−1.6 KiB/min**（无增长） | 0.011 / 0.047 ms |

The 10-minute run is archived as
`benchmarks/baselines/2026-12-11-macos-arm64-stream-soak-10m-rss.json`; the 6-hour run as
`benchmarks/baselines/2026-12-12-macos-arm64-stream-soak-6h-rss.json`.

Over six hours and **1.68 billion frames** (0 ingest/receive errors) RSS went *down* by 416 KiB
(slope −1.6 KiB/min, i.e. no growth), and p50/p99 stayed identical to the short runs
(0.011 / 0.047 ms). That is the strongest statement this harness can make: **memory is flat over a
multi-hour run**, not merely "slowly growing". It is still not a 24 h claim — 24 h remains an optional
long-term regression, not a release gate.

Two lessons worth keeping:

1. **A growth number is only as good as the instrument.** Sampling RSS without bounding the harness's own
   allocations produces a confident, wrong "leak".
2. **A slope is not a leak proof.** What the slope buys you is the ability to *state a bound*
   ("< X KiB/min over 24 h") instead of asserting "no leak" after some fixed duration.

## Archiving a soak run

`stream_soak` prints its report as JSON; `scripts/archive_stream_soak.py` turns that into the archive format
used under `benchmarks/baselines/` (same shape as the 60 s / 15 min / 10 min files above):

```bash
./target/release/examples/stream_soak 600 16 16 1000000000 15 > /tmp/soak.json
python3 scripts/archive_stream_soak.py --raw /tmp/soak.json \
    --out benchmarks/baselines/<date>-<host>-stream-soak-10m-rss.json \
    --label 10m --date <date>
```

Two semantic guards the script enforces (both learned the hard way):

1. **A single RSS sample is not zero growth.** With fewer than two samples, `rss_growth_kb` and
   `rss_slope_kib_per_minute` are written as `null` — "not measured" must not read as "no growth".
2. **`limitations` are always written**, stating the run length, the empty operator and the RSS source,
   so an archived record never implies more than it measured.
