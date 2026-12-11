# OpenTelemetry span export (opt-in, `otel` feature)

`modelbox run-profile|run-trace|run-transport|run-edges --otel` converts the measurements the runtime
**already records** into OpenTelemetry spans and exports them over OTLP/HTTP to a collector
(default `http://localhost:4318`, or `$OTEL_EXPORTER_OTLP_ENDPOINT`, or `--otel-endpoint <URL>`).

- **Opt-in**: the `otel` feature is off by default. A default build has **no** `opentelemetry*`
  dependency, no OTel symbols and no runtime overhead (`scripts/verify_otel_isolation.py` asserts this).
- **No new measurements**: spans are a projection of `NodeProfile`, `NodeTransportProfile`,
  `EdgeChannelProfile`, `EdgeDeliveryEvent` and `TraceEvent`. No extra timing, no payload/tensor data.
- **Isolated export**: spans are exported *after* the run and after the result JSON is printed on stdout.
  An unreachable collector is counted and logged on stderr; inference output and the exit code do not change.

```console
# default build: flag accepted, ignored with a warning, output unchanged
$ cargo run -p modelbox-cli -- run-trace examples/hello.json hello --otel
modelbox: --otel ignored: this binary was built without the 'otel' feature (rebuild with --features otel)

# opt-in build
$ cargo run -p modelbox-cli --features otel -- run-trace examples/hello.json hello \
    --otel --otel-endpoint http://127.0.0.1:4318
modelbox: otel exported=5 failed=0 endpoint=http://127.0.0.1:4318   # 1 run + 1 frame + 3 node spans
```

`--otel` is only accepted by the four telemetry commands above; `run`, `run-batch` and the model
commands reject it instead of silently ignoring it. The OTLP transport is HTTP/protobuf driven from
synchronous code; there is no gRPC transport and no async runtime requirement.

## Span hierarchy

All spans of one export share a single trace id and are named with the `modelbox.` prefix.

| Mode | Spans (parent → child) |
| --- | --- |
| `run-profile` | `modelbox.run` → `modelbox.node.process` (one per node, aggregated) |
| `run-trace` | `modelbox.run` → `modelbox.frame.process` (per input sequence) → `modelbox.node.process` (per event) |
| `run-transport` | `modelbox.run` → `modelbox.node.transport` (one per worker) |
| `run-edges` | `modelbox.run` → `modelbox.edge.channel` (per edge) → `modelbox.edge.delivery` (per frame) |

### `modelbox.run` (root, every mode)

| Attribute | Type | Source |
| --- | --- | --- |
| `modelbox.graph.name` | string | graph spec name |
| `modelbox.run.mode` | string | `profile` / `trace` / `transport` / `edges` |
| `modelbox.run.input_count` | u64 | `RunResult::input_count` |
| `modelbox.run.node_count` | u64 | number of profiled nodes (profile, transport) or trace events (trace) |
| `modelbox.run.dropped_events` | u64 | `TracedRun::dropped_events` (trace only) |
| `modelbox.run.edge_count` | u64 | number of edges (edges only) |
| `modelbox.run.delivery_count` | u64 | number of retained deliveries (edges only) |
| `modelbox.run.dropped_deliveries` | u64 | `EdgeTracedRun::dropped_deliveries` (edges only) |

### `modelbox.frame.process` (trace only)

| Attribute | Type | Source |
| --- | --- | --- |
| `modelbox.frame.sequence` | u64 | `TraceEvent::sequence` |
| `modelbox.frame.event_count` | u64 | number of events sharing that sequence |

Span start/end = envelope (min start, max end) of the node process intervals of that sequence.

### `modelbox.node.process` (profile and trace)

| Attribute | Type | Source |
| --- | --- | --- |
| `modelbox.node.id` | string | node id |
| `modelbox.node.calls` | u64 | `NodeProfile::calls` (profile only) |
| `modelbox.node.process_ns` | u64 | `NodeProfile::process_ns` (profile) or `TraceEvent::process_duration_ns` (trace) |
| `modelbox.frame.sequence` | u64 | `TraceEvent::sequence` (trace only) |
| `modelbox.process.ok` | bool | `TraceEvent::ok` (trace only) |

### `modelbox.node.transport`

| Attribute | Type | Source |
| --- | --- | --- |
| `modelbox.node.id` | string | worker node id |
| `modelbox.transport.receive_operations` | u64 | `NodeTransportProfile::receive_operations` |
| `modelbox.transport.receive_wall_ns` | u64 | `NodeTransportProfile::receive_wall_ns` |
| `modelbox.transport.send_operations` | u64 | `NodeTransportProfile::send_operations` |
| `modelbox.transport.send_wall_ns` | u64 | `NodeTransportProfile::send_wall_ns` |
| `modelbox.transport.send_timeouts` | u64 | `NodeTransportProfile::send_timeouts` |

Span duration = `send_wall_ns + receive_wall_ns` (cumulative channel API wall time, **not** a single interval).

### `modelbox.edge.channel`

| Attribute | Type | Source |
| --- | --- | --- |
| `modelbox.edge.from` / `modelbox.edge.to` | string | `EdgeChannelProfile::from` / `to` (`node.port`) |
| `modelbox.edge.send_operations` | u64 | `EdgeChannelProfile::send_operations` |
| `modelbox.edge.send_wall_ns` | u64 | `EdgeChannelProfile::send_wall_ns` |
| `modelbox.edge.send_timeouts` | u64 | `EdgeChannelProfile::send_timeouts` |
| `modelbox.edge.receive_operations` | u64 | `EdgeChannelProfile::receive_operations` |
| `modelbox.edge.receive_wall_ns` | u64 | `EdgeChannelProfile::receive_wall_ns` |
| `modelbox.edge.delivered_frames` | u64 | `EdgeChannelProfile::delivered_frames` |

Span start/end = envelope of that edge's deliveries; a zero-length span when no delivery was retained.

### `modelbox.edge.delivery`

| Attribute | Type | Source |
| --- | --- | --- |
| `modelbox.edge.from` / `modelbox.edge.to` | string | `EdgeDeliveryEvent::from` / `to` |
| `modelbox.frame.sequence` | u64 | `EdgeDeliveryEvent::sequence` |
| `modelbox.edge.send_attempt_started_ns` | u64 | `EdgeDeliveryEvent::send_attempt_started_ns` |
| `modelbox.edge.receive_completed_ns` | u64 | `EdgeDeliveryEvent::receive_completed_ns` |
| `modelbox.edge.attempt_to_receive_ns` | u64 | `EdgeDeliveryEvent::attempt_to_receive_ns` |

Span duration = `attempt_to_receive_ns` (send-attempt start → receive completion).

## Timestamps

The runtime records **relative monotonic offsets** per run, not absolute start times. At export time the
last measured offset of the run is aligned to the export instant and every other offset is shifted by the
same anchor. Consequences:

- durations and relative ordering are preserved;
- absolute start/end times are **reconstruction**, not the real wall-clock start of the run;
- `modelbox.run` for `profile`/`transport` has no timeline at all: its start is the anchor and its
  duration is the **largest single aggregate** (an upper bound of the union of overlapping aggregates).

## What these spans cannot tell you

These rules extend the authoritative additivity rules of [runtime-telemetry.md](runtime-telemetry.md);
they are not new measurements and by themselves prove nothing about scheduling, queueing or model latency.

1. **`modelbox.node.process` durations must never be summed.** Worker intervals overlap in time; adding
   them produces a number larger than the run's wall clock. Per-node spans are *aggregates* in `profile`
   mode (`calls` × overlapping intervals) and per-frame intervals in `trace` mode.
2. **`modelbox.run` is not end-to-end latency.** It is the envelope of the measured `process_owned`
   intervals (or the largest aggregate in `profile`/`transport` mode). It excludes source forwarding,
   channel waits, dispatch, thread startup/join, CLI/cargo startup and export time.
3. **`modelbox.node.transport` durations are channel API wall times.** `receive_wall_ns` includes upstream
   processing, scheduler stalls and 20 ms timeout polling; `send_wall_ns` includes API overhead,
   backpressure and timeouts. Neither is isolated queue residence, contention or network latency, and the
   summed duration can exceed the run's wall clock.
4. **`modelbox.edge.delivery` is not queue-residence time.** The interval starts before `send_timeout`
   and ends after `recv_timeout`; it includes backpressure, scheduling and channel API overhead. It also
   must **not** be subtracted from the node process trace to claim "scheduler overhead".
5. **`receive_operations` is not a frame count.** It includes the final end-of-stream probe, so it can
   exceed `delivered_frames`.
6. **Span timestamps are aligned, not measured.** Do not use them to compare runs taken on different
   machines, to claim absolute start times, or to derive sampling accuracy of the monotonic clock.
7. **Sampling/export are out of scope.** Every converted span carries the `SAMPLED` trace flag; there is
   no sampling policy, no batching/backoff tuning and no metrics/logs pipeline. Collector-side
   drop/queue behaviour is outside this contract.
8. **Profiling itself has a cost.** Compare uninstrumented performance with the existing benchmark
   commands, never with `run-*` output (`runtime-telemetry.md` measured this cost as below the
   run-to-run noise floor of the control machine; it is not "free").
9. **No payloads are exported.** No input/output values, tensor contents or file paths appear in spans;
   node ids, port names and sequence numbers are still metadata and should be handled accordingly.

## Verification

```console
$ cargo test --workspace                                 # default build unchanged
$ cargo test --workspace --features otel                  # mapping + export isolation + CLI contrast
$ python3 scripts/verify_otel_isolation.py                # default tree has no opentelemetry*, opt-in tree does
```

`crates/modelbox-core/tests/otel_mapping.rs` asserts span names, attributes, parent/child links and
timestamp nesting against an in-memory sink; `crates/modelbox-cli/tests/otel_cli_contrast.rs` asserts that
`--otel` (with an unreachable endpoint) leaves stdout, output fields and the exit code unchanged.