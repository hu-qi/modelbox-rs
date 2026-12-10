# ModelBox release / artifact matrix

This document fixes the release surface for the v0.3 ecosystem milestone:
Python SDK, experimental C ABI, TypeScript control, Docs site, and release/tag
automation.

## Deliverables

| Deliverable | Location | Status |
|-------------|----------|--------|
| C ABI (experimental, surface v0.1) | `crates/modelbox-ffi` (`modelbox_ffi`) | done |
| C header | `include/modelbox_ffi.h` (packaged as `modelbox_ffi.h`) | done |
| Python SDK (ctypes) | `sdk/python/modelbox_rs` | done |
| TypeScript control | `studio/` | existing |
| License audit | `scripts/audit_license.py` | done |
| Release workflow | `ci/release.yml` (copy to `.github/workflows/` to activate) | staged |

## C ABI surface (experimental v0.1)

The C ABI exported by `modelbox_ffi` is **experimental** at v0.1: it is usable
now, but a stable compatibility guarantee is a v0.5 target (`docs/versioning.md`).
The authoritative C declarations live in [`include/modelbox_ffi.h`](../include/modelbox_ffi.h),
which defines `MODELBOX_FFI_VERSION` and is shipped alongside the library.

| Symbol | Signature | Purpose |
|--------|-----------|---------|
| `modelbox_version` | `() -> const char*` | Semantic ABI version |
| `modelbox_run` | `(const char* graph_json, const char* input_json) -> char*` | Run a graph, return `RunResult` JSON |
| `modelbox_free_string` | `(char*)` | Free an owned string |
| `modelbox_last_error` | `() -> const char*` | Last error message |

All strings are UTF-8. Strings returned by `modelbox_run` are owned by the
caller and must be released with `modelbox_free_string`. The pointer returned
by `modelbox_last_error` is borrowed and must not be freed.

## Artifact matrix

`cargo build --release -p modelbox-ffi` produces:

| Target | Artifact |
|--------|----------|
| Linux x86_64 | `libmodelbox_ffi.so` |
| macOS arm64 | `libmodelbox_ffi.dylib` |
| Windows x86_64 | `modelbox_ffi.dll` |

Every artifact set also contains `modelbox_ffi.h` (copied from
`include/modelbox_ffi.h`) so C callers always get matching declarations.

The `release` workflow builds the matrix on tag push (`v*`), audits licenses,
uploads per-OS artifacts, and creates the GitHub release.

> The pipeline is staged at `ci/release.yml`. The automation token used for
> this PR lacks the GitHub `workflow` scope, so it cannot create or update
> files under `.github/workflows/`. A maintainer must copy it to
> `.github/workflows/release.yml` (or push it with a `workflow`-scoped token)
> to activate tag-triggered releases.

## Release gate

- [x] C ABI crate builds clean.
- [x] C header `include/modelbox_ffi.h` packaged with artifacts.
- [ ] Python SDK loads the shared library and runs a graph.
- [x] License audit passes (`status: pass`).
- [ ] Tag-triggered release workflow builds the OS matrix.
- [ ] First tag published after review.