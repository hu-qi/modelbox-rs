# Version and compatibility boundaries

Status: accepted for the current v0.1 prototype (Issue #61 / P2-05).

ModelBox-RS is an **independent Rust implementation**. This document states what
the repository does and does not promise to keep compatible. It is the human
counterpart of the machine-readable manifest returned by
`modelbox compatibility --json` (`crates/modelbox-core/src/compatibility.rs`).

## Version boundaries

| Surface | Version | Stability | Binary ABI | Notes |
| --- | --- | --- | --- | --- |
| Native Graph JSON Schema | `0.1` | stable (frozen within the prototype; breaking changes bump the version) | no (interchange format) | `GraphSpec {name, queue_capacity, nodes, edges}` |
| legacy DOT/TOML read | `0.1` | read-only subset (fail-closed) | no | Strict CPU-text import; not legacy equivalence |
| FlowUnit Rust API | `0.1` | experimental (source-compatible) | no (trait objects) | `FlowUnit` / `FlowRegistry` |
| Future C ABI | not released | planned (v0.5) | yes (planned) | `c_abi_version = null` today |
| Original ModelBox C++ plugin ABI | none | not provided | no | `cpp_abi_binary_compatible = false` |

The known-good static boundaries are also exported as constants:
`GRAPH_JSON_SCHEMA_VERSION`, `FLOWUNIT_RUST_API_VERSION`,
`LEGACY_DOT_TOML_READ_API_VERSION`, and `C_ABI_VERSION`.

## Native Graph JSON Schema v0.1

The authoritative executable format is the Rust `GraphSpec` in
`crates/modelbox-core/src/graph.rs`. Its top-level shape is:

```json
{
  "name": "hello",
  "queue_capacity": 2,
  "nodes": [{"id": "source", "unit": "core.input", "config": null}],
  "edges": [{"from": "source.out", "to": "result.in"}]
}
```

- A graph is a static DAG with exactly one source today.
- Edge endpoints are `node_id.port_name`; port names and types come from the
  registered Rust `FlowUnit`, not from UI guesses.
- Unknown top-level keys are not a compatibility promise. The schema is
  identified by this document and the `graph_json_schema_version` field, not
  by an in-band JSON field yet.
- Changing the shape above is a breaking schema change and requires a version
  bump plus updated examples/tests.

## legacy DOT/TOML read subset v0.1

The optional importer accepts only a strict, fail-closed CPU-text subset of
legacy ModelBox `[graph]` TOML / standalone `digraph` DOT. It converts reviewed
operators into native `GraphSpec` and then runs the real Rust validator. See
[`legacy-migration.md`](legacy-migration.md).

This is **read-only import**, not legacy binary compatibility:

- No original C++/Python FlowUnit plugin is loaded or executed.
- Unknown units, GPU/NPU devices, drivers, subgraphs and loop constructs are
  rejected with explicit diagnostics.
- A successful import proves only that a limited text-only subset can be
  validated and executed on Rust; it does not prove functional or performance
  equivalence with the legacy engine.

## FlowUnit Rust API v0.1

`FlowUnit` (`process`, optional `process_owned`, `validate_config`) and
`FlowRegistry` are a **source-compatible Rust extension API**. Custom units are
compiled into the binary. Trait objects are not a stable shared-library ABI:
there is no exported symbol table, stable vtable layout, or plugin loader.
Breaking changes are allowed before a stable release and must bump
`FLOWUNIT_RUST_API_VERSION`.

## Future C ABI (planned, not shipped)

A stable C ABI is planned for v0.5 for Python/TypeScript and non-Rust callers.
It is **not** available today: `c_abi_version` is `null` and no library is
produced. When it exists it will use a versioned C header and explicit ownership
rules rather than reusing the Rust trait-object layout.

## Original ModelBox C++ ABI / plugin compatibility

**Not provided.** `cpp_abi_binary_compatible` is `false`. This repository does
not load original ModelBox C++ drivers/plugins, does not match their binary
layout, and does not claim the same runtime or scheduler behavior. The legacy
read-only importer is a migration aid, not an ABI bridge.

## Migration paths

| From | To | Path |
| --- | --- | --- |
| legacy DOT/TOML graph | native Graph JSON | read-only import/preflight → Rust validation → native execution (only reviewed CPU-text operators) |
| Rust `FlowUnit` | external language | wait for the versioned C ABI (v0.5); do not rely on trait-object layout |
| older Graph Schema | newer Graph Schema | explicit schema version bump, migration note, updated fixtures/tests |
| older FlowUnit API | newer FlowUnit API | source migration documented at the version bump |

## Change policy

1. Within a version, avoid silent breaking changes to the surfaces marked
   stable; make the break explicit and bump the version.
2. Experimental surfaces may change, but every change updates this document and
   the manifest.
3. Never describe legacy import as binary or functional equivalence.
4. C ABI remains `null`/`planned` until an actual library and header exist.

## How to inspect and verify

```bash
# Machine-readable manifest
cargo run -p modelbox-cli -- compatibility --json

# Compatibility tests (versions, no C++ ABI, no C ABI, schema shape)
cargo test -p modelbox-core --test compatibility
```

CI currently runs these compatibility tests only through the workspace
`cargo test` step, which executes `tests/compatibility.rs`. The separate
`compatibility --json` CLI smoke is not wired into the workflow yet (adding it
requires workflow scope to push `.github/workflows/`); until the maintainers add
that step, the tests are the executable guard that these boundaries do not drift
silently.