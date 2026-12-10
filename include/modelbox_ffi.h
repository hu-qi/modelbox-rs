/*
 * modelbox_ffi.h - ModelBox Rust runtime C ABI (experimental v0.1).
 *
 * This header is the authoritative declaration for C callers of the
 * `modelbox_ffi` library. All strings crossing the boundary are UTF-8.
 *
 * Compatibility: the C ABI is experimental at surface version 0.1 and is a
 * stable contract only from v0.5 onward. Breaking changes bump
 * MODELBOX_FFI_ABI_VERSION and this header. See docs/versioning.md.
 */

#ifndef MODELBOX_FFI_H
#define MODELBOX_FFI_H

/** Crate version reported by modelbox_version(), e.g. "0.1.0". */
#define MODELBOX_FFI_VERSION "0.1.0"

/** C ABI surface version tracked by the compatibility manifest, e.g. "0.1". */
#define MODELBOX_FFI_ABI_VERSION "0.1"

#define MODELBOX_FFI_VERSION_MAJOR 0
#define MODELBOX_FFI_VERSION_MINOR 1
#define MODELBOX_FFI_VERSION_PATCH 0

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Returns the semantic version of this library (e.g. "0.1.0").
 *
 * Ownership: the returned pointer refers to a static string owned by the
 * library. It is valid for the lifetime of the process and must never be
 * freed.
 */
const char *modelbox_version(void);

/**
 * Runs a graph over a JSON array of input values.
 *
 * @param graph_json serialized GraphSpec (UTF-8, NUL-terminated).
 * @param input_json serialized JSON array of Value items (UTF-8, NUL-terminated).
 *
 * Returns a heap-allocated JSON string describing the RunResult on success,
 * or NULL on failure. On failure call modelbox_last_error() for the reason.
 *
 * Ownership: the caller owns the returned string and must release it with
 * modelbox_free_string(). Passing NULL back to modelbox_free_string() is a
 * no-op.
 *
 * Invalid UTF-8 in either input is rejected (fail-closed) with NULL and an
 * error via modelbox_last_error(); bytes are never silently replaced.
 */
char *modelbox_run(const char *graph_json, const char *input_json);

/**
 * Frees a string previously returned by modelbox_run().
 *
 * Do NOT pass the borrowed pointer returned by modelbox_last_error() or the
 * static string returned by modelbox_version(); those are library-owned and
 * must never be freed. Passing NULL is a no-op.
 */
void modelbox_free_string(char *ptr);

/**
 * Returns the last error message for the calling thread, or NULL when no
 * error is set.
 *
 * Ownership: the returned pointer is borrowed from the library. It remains
 * valid only until the next call on the same thread that mutates the error
 * state (e.g. another modelbox_run()) and must never be passed to
 * modelbox_free_string().
 */
const char *modelbox_last_error(void);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* MODELBOX_FFI_H */