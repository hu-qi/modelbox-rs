//! ModelBox C ABI (experimental v0.1).
//!
//! Exposes the Rust runtime graph executor behind a small, versioned C surface.
//! All strings crossing the boundary are UTF-8. Ownership is explicit: strings
//! returned by [`modelbox_run`] are owned by the caller and must be released with
//! [`modelbox_free_string`]; [`modelbox_last_error`] returns a borrowed pointer
//! that must not be freed.

#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};

use modelbox_core::{GraphSpec, Runtime, Value};

thread_local! {
    /// Per-thread error slot so concurrent callers never invalidate each
    /// other's `modelbox_last_error` pointer.
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

fn set_last_error(message: String) {
    let message = CString::new(message).unwrap_or_else(|_| c"error".to_owned());
    LAST_ERROR.with(|slot| *slot.borrow_mut() = Some(message));
}

fn clear_last_error() {
    LAST_ERROR.with(|slot| *slot.borrow_mut() = None);
}

unsafe fn c_str_to_string(ptr: *const c_char, field: &str) -> Result<String, String> {
    if ptr.is_null() {
        return Err(format!("{field} is null"));
    }
    CStr::from_ptr(ptr)
        .to_str()
        .map(str::to_owned)
        .map_err(|error| format!("{field} is not valid UTF-8: {error}"))
}

fn into_c_string(value: String) -> *mut c_char {
    CString::new(value)
        .unwrap_or_else(|_| CString::new("error").unwrap())
        .into_raw()
}

/// Returns the semantic ABI version of this library, e.g. `0.1.0`.
#[no_mangle]
pub extern "C" fn modelbox_version() -> *const c_char {
    c"0.1.0".as_ptr() as *const c_char
}

/// Runs a graph over a JSON array of input values.
///
/// * `graph_json` - serialized `GraphSpec`.
/// * `input_json` - serialized JSON array of `Value` items.
///
/// Returns a heap-allocated JSON string describing the `RunResult` on success,
/// or a null pointer on failure (query [`modelbox_last_error`]). Invalid UTF-8
/// in either input is rejected (fail-closed) rather than silently replaced. The
/// caller owns the returned string and must release it with
/// [`modelbox_free_string`].
#[no_mangle]
pub extern "C" fn modelbox_run(
    graph_json: *const c_char,
    input_json: *const c_char,
) -> *mut c_char {
    clear_last_error();

    let graph_text = match unsafe { c_str_to_string(graph_json, "graph_json") } {
        Ok(text) => text,
        Err(message) => {
            set_last_error(message);
            return std::ptr::null_mut();
        }
    };
    let input_text = match unsafe { c_str_to_string(input_json, "input_json") } {
        Ok(text) => text,
        Err(message) => {
            set_last_error(message);
            return std::ptr::null_mut();
        }
    };

    let graph: GraphSpec = match serde_json::from_str(&graph_text) {
        Ok(graph) => graph,
        Err(error) => {
            set_last_error(format!("invalid graph json: {error}"));
            return std::ptr::null_mut();
        }
    };
    let values: Vec<Value> = match serde_json::from_str(&input_text) {
        Ok(values) => values,
        Err(error) => {
            set_last_error(format!("invalid input json: {error}"));
            return std::ptr::null_mut();
        }
    };

    let runtime = Runtime::default();
    match runtime.run_many(&graph, values) {
        Ok(result) => match serde_json::to_string(&result) {
            Ok(payload) => into_c_string(payload),
            Err(error) => {
                set_last_error(format!("failed to serialize result: {error}"));
                std::ptr::null_mut()
            }
        },
        Err(error) => {
            set_last_error(error.to_string());
            std::ptr::null_mut()
        }
    }
}

/// Frees an owned string previously returned by [`modelbox_run`].
///
/// This must not be called on the borrowed pointer returned by
/// [`modelbox_last_error`], which is owned by this library and valid until the
/// next call that mutates the error state.
#[no_mangle]
pub extern "C" fn modelbox_free_string(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    unsafe {
        drop(CString::from_raw(ptr));
    }
}

/// Returns a pointer to the last error message, or null when no error is set.
///
/// The returned pointer is borrowed from this library and remains valid until
/// the next call that mutates the error state. It must not be freed with
/// [`modelbox_free_string`].
#[no_mangle]
pub extern "C" fn modelbox_last_error() -> *const c_char {
    LAST_ERROR.with(|slot| match slot.borrow().as_ref() {
        Some(message) => message.as_ptr(),
        None => std::ptr::null(),
    })
}
