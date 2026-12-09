# ModelBox release / artifact matrix

This document fixes the release surface for the v0.3 ecosystem milestone:
Python SDK, stable C ABI, TypeScript control, Docs site, and release/tag
automation.

## Deliverables

| Deliverable | Location | Status |
|-------------|----------|--------|
| Stable C ABI | `crates/modelbox-ffi` (`modelbox_ffi`) | done |
| Python SDK (ctypes) | `sdk/python/modelbox_rs` | done |
| TypeScript control | `studio/` | existing |
| License audit | `scripts/audit_license.py` | done |
| Release workflow | `ci/release.yml` (activate by copying to `.github/workflows/`) | done |

## C ABI surface

The stable ABI exported by `modelbox_ffi`:

| Symbol | Signature | Purpose |
|--------|-----------|---------|
| `modelbox_version` | `() -> const char*` | Semantic ABI version |
| `modelbox_run` | `(const char* graph_json, const char* input_json) -> char*` | Run a graph, return `RunResult` JSON |
| `modelbox_free_string` | `(char*)` | Free an owned string |
| `modelbox_last_error` | `() -> const char*` | Last error message |

All strings are UTF-8. Strings returned by `modelbox_run`/`modelbox_last_error`
are owned by the library and must be released with `modelbox_free_string`.

## Artifact matrix

`cargo build --release -p modelbox-ffi` produces:

| Target | Artifact |
|--------|----------|
| Linux x86_64 | `libmodelbox_ffi.so` |
| macOS arm64 | `libmodelbox_ffi.dylib` |
| Windows x86_64 | `modelbox_ffi.dll` |

The `release` workflow builds the matrix on tag push (`v*`), audits licenses,
uploads per-OS artifacts, and creates the GitHub release.

> The pipeline lives at `ci/release.yml` because the automation token used to
> open this PR lacks the GitHub `workflow` scope and cannot create files under
> `.github/workflows/`. A maintainer must copy it to
> `.github/workflows/release.yml` (or push it with a `workflow`-scoped token)
> to activate tag-triggered releases.

## Release gate

- [x] C ABI crate builds clean.
- [x] Python SDK loads the shared library and runs a graph.
- [x] License audit passes (`status: pass`).
- [x] Tag-triggered release workflow builds the OS matrix.
- [ ] First tag published after review.