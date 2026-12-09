"""ModelBox Python SDK.

Stable ctypes wrapper over the ModelBox Rust runtime C ABI (`modelbox_ffi`).
"""

import ctypes
import json
import os
import platform
from typing import Any, Dict, List, Union

_LIB_NAMES = {
    "Linux": "libmodelbox_ffi.so",
    "Darwin": "libmodelbox_ffi.dylib",
    "Windows": "modelbox_ffi.dll",
}


def _candidate_dirs() -> List[str]:
    here = os.path.dirname(os.path.abspath(__file__))
    root = os.path.abspath(os.path.join(here, "..", "..", ".."))
    return [
        os.path.join(root, "target", "release"),
        os.path.join(root, "target", "debug"),
        os.path.join(root, "target"),
    ]


def _load_library() -> ctypes.CDLL:
    lib_name = _LIB_NAMES.get(platform.system(), "libmodelbox_ffi.so")
    for directory in _candidate_dirs():
        path = os.path.join(directory, lib_name)
        if os.path.exists(path):
            return ctypes.CDLL(path)
    raise OSError(
        "modelbox_ffi shared library not found; build it with "
        "`cargo build -p modelbox-ffi`"
    )


_lib = _load_library()

_lib.modelbox_version.restype = ctypes.c_char_p
_lib.modelbox_version.argtypes = []

_lib.modelbox_run.restype = ctypes.POINTER(ctypes.c_char)
_lib.modelbox_run.argtypes = [ctypes.c_char_p, ctypes.c_char_p]

_lib.modelbox_free_string.restype = None
_lib.modelbox_free_string.argtypes = [ctypes.POINTER(ctypes.c_char)]

_lib.modelbox_last_error.restype = ctypes.c_char_p
_lib.modelbox_last_error.argtypes = []


def version() -> str:
    """Return the semantic ABI version of the underlying runtime."""
    return _lib.modelbox_version().decode("utf-8")


def _last_error() -> str:
    ptr = _lib.modelbox_last_error()
    return ptr.decode("utf-8") if ptr else "unknown error"


def run(
    graph: Union[str, Dict[str, Any]],
    inputs: Union[str, List[Any]],
) -> Dict[str, Any]:
    """Execute a graph over the given inputs.

    `graph` is a `GraphSpec` (JSON string or dict); `inputs` is a list of
    `Value` items (JSON string or Python list). Returns the `RunResult` dict.
    """
    graph_text = graph if isinstance(graph, str) else json.dumps(graph)
    input_text = inputs if isinstance(inputs, str) else json.dumps(inputs)

    ptr = _lib.modelbox_run(
        graph_text.encode("utf-8"),
        input_text.encode("utf-8"),
    )
    if not ptr:
        raise RuntimeError(f"modelbox run failed: {_last_error()}")
    try:
        raw = ctypes.cast(ptr, ctypes.c_char_p).value
        return json.loads(raw.decode("utf-8"))
    finally:
        _lib.modelbox_free_string(ptr)


__all__ = ["version", "run"]