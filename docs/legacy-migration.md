# Legacy ModelBox Graphviz / TOML migration (first compatibility subset)

ModelBox-RS does **not** implement the legacy C++/Python FlowUnit plugin ABI, device drivers, scheduler, or the complete Graphviz language. This migration step imports a **strict, CPU-text-only, acyclic subset** of the old graph configuration into the native Rust `GraphSpec`.

## What works now

Use ModelBox Studio's **导入 JSON** file picker to select a `.dot`, `.toml`, or `.conf` graph. The local-only bridge:

1. Parses legacy ModelBox `[graph]` TOML with `format = "graphviz"` and `graphconf = '''digraph ...'''`, or a standalone `digraph` DOT file. Parsing requires Python **3.11+** (`tomllib`).
2. Converts `node[type=input]` into `core.input` and `node[type=output]` into `core.output`, with default Rust `out`/`in` ports.
3. Only maps legacy FlowUnit declarations whose `flowunit` identifier exactly matches currently supported Rust built-in CPU text units: `text.uppercase`, `text.prefix`, and `text.concat`. An explicit `prefix` string can be preserved. Implicit ports are accepted **only** if unambiguous.
4. Runs **`modelbox validate <temporary-graph.json>`** using the actual Rust CLI before sending GraphSpec back to Studio. Invalid ports, incomplete wiring, type mismatches, cycles and multiple sources are rejected by the Rust compiler.
5. On success, replaces the Studio graph and exposes native Rust execution and diagnostics. The original legacy file is not modified.

Fixtures:

- [TOML legacy example](../examples/legacy_modelbox_hello.toml)
- [DOT legacy example](../examples/legacy_modelbox_hello.dot)

Sample ModelBox legacy-style graph:

```toml
[driver]
dir = ""

[graph]
format = "graphviz"
graphconf = '''digraph hello_legacy {
  input1[type=input]
  upper[type=flowunit, flowunit=text.uppercase, device=cpu]
  prefix[type=flowunit, flowunit=text.prefix, device=cpu, prefix="ModelBox Rust says: "]
  output1[type=output]

  input1 -> upper:in
  upper:out -> prefix:in
  prefix:out -> output1
}'''
```

## Upstream file shape (verbatim `car_detection.toml.in`)

The real upstream file has three shapes our strict importer rejects by design:

```toml
[driver]
dir = ["@DEMO_CAR_DETECTION_FLOWUNIT_DIR@"]   # external plugin directory
[flow]
desc = "car detection for video streams"       # presentation only
[graph]
format = "graphviz"
graphconf = """digraph car_detection { ... }"""
```

`normalize_legacy` (and the read-only preflight `analyze_legacy`) accept this shape and
report every difference instead of failing or silently dropping it:

| Upstream construct | Reported as |
|---|---|
| non-empty `[driver] dir` (or unknown `[driver]` keys) | `custom_driver` blocker |
| `[flow]` section | `unsupported_flow_section` blocker (carries no graph semantics) |
| `@DEMO_*@` build-time placeholders | kept verbatim in option **names**; the report never echoes option values |
| known-but-unimplemented FlowUnits (`video_input`, `yolov4_post`, ...) | per-node `unmapped_flowunit` blocker |
| `device=cuda` / nonzero `deviceid` | per-node `non_cpu_device` / `nonzero_deviceid` blocker |

Result for the upstream fixture ([examples/legacy_car_detection_upstream.toml](../examples/legacy_car_detection_upstream.toml)):
**9 nodes / 9 edges fully represented, `migration_status = "blocked"`, `graph.nodes = []`** — i.e.
nothing is executable, yet nothing is lost either.

The **executable** path (`convert_legacy`, Studio's 导入) stays fail-closed: the same file is rejected
with `LegacyImportError`, because running it would require the legacy C++ plugins and CUDA drivers.

## Fail-closed / unsupported

**No automatic conversion** is performed for unknown legacy FlowUnits, GPU/CUDA/Ascend devices, nonzero `deviceid`, custom driver directories, model loading, external libraries, network/HTTP/video IO, subgraphs, loops/conditional edges, Graphviz implicit node declarations, general Graphviz features, unsupported node attributes or arbitrary options. An unsupported attribute produces a specific error instead of silently changing the graph's semantics.

Graph-level default node statements (`node [shape=Mrecord]`) are accepted only
for inert presentation keys (`shape`, `style`, `label`). A graph-level default
that carries execution semantics — for example `node [device=cuda]`,
`node [deviceid=1]` or `node [flowunit=...]` — aborts the import with
`LegacyImportError` and is reported as an `unsupported_graph_defaults` blocker
by preflight and by `normalize_legacy`; it is never silently dropped.

Legacy ModelBox supports more graph forms and types than ModelBox-RS currently does. Even when a graph converts, this does not demonstrate binary or functional equivalence for the general legacy ModelBox engine: it proves only that a limited set of compatible text-only operators and topology can be validated and executed on Rust.

The import endpoint remains bound to `127.0.0.1` and accepts at most **128 KiB** of legacy text. No arbitrary file paths, commands or plugin directories are accepted from the browser. The source is never executed; only the hardcoded `cargo validate` command is invoked on a temporary JSON graph.

## Verification

```bash
python3 -m unittest discover -s scripts/tests -p 'test_*.py'
cargo test --workspace --all-targets
cd studio && npm test && npm run test:e2e
```

The browser E2E test imports the real TOML fixture, verifies the Rust validator accepted it, and executes the converted graph with the actual Rust Runtime. A separate test ensures unsupported legacy plugins do not mutate the existing canvas.

## Subsequent compatibility work

- Add an explicit, reviewed name/port mapping registry for real legacy CPU FlowUnits; do not infer equivalence by matching names.
- Read-only analysis and migration reports for unsupported production graphs.
- Support alternative endpoints and mapped ports only where the actual Rust FlowUnit contract is known.
- Investigate scheduling/buffer/device/driver semantic differences separately from parsing.

## Read-only preflight and multiple blockers

The local-only bridge additionally exposes `POST /api/analyze-legacy` with
`{"filename":"legacy.toml","legacy_text":"..."}`. It **never executes** a
legacy FlowUnit or calls Rust; it returns a read-only compatibility report with
counts, detected node IDs, FlowUnit identifiers, device types and an aggregated
list of blockers. The `candidate_convertible` flag means only that the
supported text subset *may* be convertible. It does **not** mean that Rust
validation, functional equivalence or performance equivalence has been proven.

When Studio import fails on an unsupported legacy feature, it displays these
blockers and **does not replace the existing Graph**. Multiple unsupported
plugins, devices, custom driver settings and option names can be reported
together. Preflight omits arbitrary attribute values and configured driver
paths so credentials or URLs are not echoed in the UI. Unsupported Graphviz
constructs still receive a generic, explicit unsupported-syntax diagnostic;
the analyzer is deliberately not a complete Graphviz parser.

## Explicit reviewed FlowUnit mapping contract

The conversion allowlist is now maintained in
[`scripts/legacy_flowunit_mappings.json`](../scripts/legacy_flowunit_mappings.json)
rather than implicit name matching in the importer. Each entry has an exact
legacy-name key, an approved **Rust Registry** target, CPU device constraint,
individual input/output **port mappings**, and a typed required/optional
configuration mapping. The manifest is a reviewed contract for the **local
text-only fixtures**, **not an assertion** that a separately installed C++ or
Python ModelBox plugin with a matching name has the same behavior.

| Fixture-scoped legacy identifier | Rust FlowUnit | Port contract | Config |
| --- | --- | --- | --- |
| `text.uppercase` | `text.uppercase` | `in → in`, `out → out` | none |
| `text.prefix` | `text.prefix` | `in → in`, `out → out` | required string `prefix → prefix` |
| `text.concat` | `text.concat` | `left → left`, `right → right`, `out → out` | none |

Additional known original ModelBox FlowUnits, such as `resize`,
`model_detect`, `yolobox_post`, and the HTTP receive/reply family, are
explicitly **unmapped**. Their actual buffer/device/lifecycle behavior has
not been recreated and must be implemented and demonstrated separately;
their presence in a graph does not authorize import.

```bash
python3 scripts/verify_legacy_mappings.py
```

The audit invokes the **compiled Rust CLI `catalog --json`**, then checks
that every target FlowUnit is present, the exact port names and `text`
data types match, the node is not a source, and all known required string
config keys agree. CI runs this audit on each Studio build. It does **not**
prove full config schema equivalence (the Rust catalog itself reports that
schemas are not complete), foreign driver compatibility, or production
performance equivalence. Import still additionally requires native
`modelbox validate` and browser end-to-end execution.

Official legacy graph examples and their non-Rust CPU/CUDA contracts:
[ModelBox SDK graph configuration](https://modelbox-ai.com/modelbox-book/use-modelbox/sdk-mode/c%2B%2B.html);
[ModelBox HTTP FlowUnit example](https://modelbox-ai.com/modelbox-book/plugins/modelbox-plugin.html).

## Batch migration inventory for real projects

To inventory a **directory of legacy graphs** without importing or running any
of them, use the Python 3.11+ read-only tool:

```bash
python3 scripts/legacy_audit.py /path/to/my-modelbox-graphs
python3 scripts/legacy_audit.py /path/to/graph1.toml /path/to/graph2.dot --json
python3 scripts/legacy_audit.py /path/to/my-modelbox-graphs --fail-on-blockers
```

It recursively discovers `.dot`, `.toml`, and `.conf` files, reports which
files are **syntax-compatible candidates** and which are blocked, and
aggregates blocker counts, unmapped legacy FlowUnit names, known fixture-scoped
mappings, and device requirements. It includes per-file issue codes so
engineering work can be prioritized. A `candidate_convertible` flag still
**does not imply successful Rust validation or semantic equivalence**.

The default output is concise human-readable text; `--json` emits
machine-readable structured results. `--fail-on-blockers` exits 2 if any
graph is blocked (otherwise 0); invalid arguments exit 1. There is a maximum
of **512** input files and **128 KiB** per file. Symlinks are skipped;
unsupported/invalid UTF-8 files are reported as blocked without printing
their contents. No drivers, plugins or arbitrary commands are executed.
Configuration values and driver paths are deliberately omitted from the
report. The scanner does not modify any source files.

Run this against the directory containing your actual ModelBox graph
configurations, **not** an arbitrary monorepo root where unrelated Cargo/
tooling TOML files may be misclassified as legacy graph candidates.

## Upstream `car_detection` graph: explicit unsupported report

The fixture [`examples/legacy_modelbox_car_detection.toml`](../examples/legacy_modelbox_car_detection.toml)
reproduces the upstream five-stage video workflow (`video_input` →
`videodemuxer`/`videodecoder` → `resize`/transpose/`normalize` →
`car_detect` → `yolox_post` → `video_encoder`). It is a **read-only**
migration fixture, not a runnable ModelBox-RS graph.

```bash
PYTHONPATH=scripts python3 scripts/legacy_import.py \
  examples/legacy_modelbox_car_detection.toml --normalize --json
```

`normalize_legacy` produces a normalized intermediate representation and a
`migration_status: "blocked"` report with 9 nodes, 9 edges and one
`unmapped_flowunit` blocker per node (`video_input`, `video_demuxer`,
`video_decoder`, `resize`, `packed_planar_transpose`, `normalize`,
`car_detect`, `yolox_post`, `video_encoder`). No node, edge or configuration
key is silently dropped; the partial native GraphSpec is empty because no
video/detection FlowUnit has a reviewed Rust mapping. Video decode, model
inference and video encode remain **not implemented**; the report is the
deliverable, not a hidden conversion.

## Lossless native workflow export and re-import

For the reviewed CPU-text subset, the same module renders a native GraphSpec
back to legacy TOML/DOT and re-imports it:

```bash
PYTHONPATH=scripts python3 scripts/legacy_import.py \
  examples/legacy_modelbox_hello.toml --round-trip --json
```

The comparison covers `name`, explicit `queue_capacity`, node IDs/units,
validated configuration (`text.prefix`) and edge endpoints. `lossless: true`
means those fields survive the export → re-import loop unchanged; it does
**not** claim semantic equivalence with a legacy ModelBox runtime. Studio
exposes the same loop through `POST /api/round-trip` and the
**导出并再导入** button.

## Video frame pipeline demonstration (surrogate)

[`examples/car_detection_video_pipeline.json`](../examples/car_detection_video_pipeline.json)
is a real, runnable Rust graph:
`buffer.input → buffer.identity → buffer.output`. Fed with
[`examples/car_detection_video_frames.json`](../examples/car_detection_video_frames.json)
(one bounded CPU Buffer holding 3 frames plus typed metadata), it proves frame
bytes and metadata cross the Graph unchanged:

```bash
cargo run -q -p modelbox-cli -- validate examples/car_detection_video_pipeline.json
cargo run -q -p modelbox-cli -- run-value \
  examples/car_detection_video_pipeline.json examples/car_detection_video_frames.json
```

This is **not** vehicle detection: it validates the video-workflow transport
and closed-loop plumbing only. Decoding, detection inference and encoding are
explicitly out of scope and are reported as unsupported above.
