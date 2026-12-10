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
| C ABI | `0.1` | experimental (shipped in `modelbox-ffi` 0.1; stable in v0.5) | yes | `c_abi_version = "0.1"` today |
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

## C ABI v0.1 (experimental)

An experimental C ABI is shipped as the `modelbox-ffi` crate (`modelbox_ffi`
library, surface version `0.1`). It is usable today but **not yet a stability
guarantee**: breaking changes are allowed before the stable v0.5 release, and
must bump `C_ABI_VERSION` plus this document, and update the versioned header
[`include/modelbox_ffi.h`](../include/modelbox_ffi.h).

The exported surface is four symbols:

| Symbol | Signature | Ownership |
| --- | --- | --- |
| `modelbox_version` | `const char *modelbox_version(void)` | borrowed static string; never free |
| `modelbox_run` | `char *modelbox_run(const char *graph_json, const char *input_json)` | caller owns the result; free with `modelbox_free_string`; `NULL` on error |
| `modelbox_free_string` | `void modelbox_free_string(char *ptr)` | releases only strings returned by `modelbox_run` |
| `modelbox_last_error` | `const char *modelbox_last_error(void)` | borrowed, valid until the next mutating call; never free |

All strings are UTF-8. Inputs must be valid UTF-8; invalid bytes are rejected
(fail-closed) and reported through `modelbox_last_error` rather than silently
replaced. The authoritative declarations for C callers live in the versioned
header `include/modelbox_ffi.h`, which is packaged with release artifacts.

## Original ModelBox C++ ABI / plugin compatibility

**Not provided.** `cpp_abi_binary_compatible` is `false`. This repository does
not load original ModelBox C++ drivers/plugins, does not match their binary
layout, and does not claim the same runtime or scheduler behavior. The legacy
read-only importer is a migration aid, not an ABI bridge.

## Migration paths

| From | To | Path |
| --- | --- | --- |
| legacy DOT/TOML graph | native Graph JSON | read-only import/preflight → Rust validation → native execution (only reviewed CPU-text operators) |
| Rust `FlowUnit` | external language | use the experimental C ABI (`modelbox-ffi` 0.1 / `include/modelbox_ffi.h`); a stable C ABI arrives in v0.5 |
| older Graph Schema | newer Graph Schema | explicit schema version bump, migration note, updated fixtures/tests |
| older FlowUnit API | newer FlowUnit API | source migration documented at the version bump |

## Change policy

1. Within a version, avoid silent breaking changes to the surfaces marked
   stable; make the break explicit and bump the version.
2. Experimental surfaces may change, but every change updates this document and
   the manifest.
3. Never describe legacy import as binary or functional equivalence.
4. The C ABI is `experimental` (`c_abi_version = "0.1"`); it becomes `stable`
   only when v0.5 ships a published library plus the versioned header, and
   promoting it must update this document, the manifest and the tests.

## How to inspect and verify

```bash
# Machine-readable manifest
cargo run -p modelbox-cli -- compatibility --json

# Compatibility tests (versions, no C++ ABI, C ABI manifest, schema shape)
cargo test -p modelbox-core --test compatibility
```

CI currently runs these compatibility tests only through the workspace
`cargo test` step, which executes `tests/compatibility.rs`. The separate
`compatibility --json` CLI smoke is not wired into the workflow yet (adding it
requires workflow scope to push `.github/workflows/`); until the maintainers add
that step, the tests are the executable guard that these boundaries do not drift
silently.