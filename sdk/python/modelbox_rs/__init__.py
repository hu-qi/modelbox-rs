"""ModelBox Python SDK.

Stable ctypes wrapper over the ModelBox Rust runtime C ABI (`modelbox_ffi`).
"""

import ctypes
import json
import os
import platform
from typing import Any, Dict, List, Optional, Union

_LIB_NAMES = {
    "Linux": "libmodelbox_ffi.so",
    "Darwin": "libmodelbox_ffi.dylib",
    "Windows": "modelbox_ffi.dll",
}

_ENV_LIB = "MODELBOX_FFI_LIB"

_lib: Optional[ctypes.CDLL] = None


def _target_triples() -> List[str]:
    system = platform.system()
    machine = platform.machine().lower()
    if system == "Linux":
        if machine in ("x86_64", "amd64"):
            return [
                "x86_64-unknown-linux-gnu",
                "x86_64-unknown-linux-musl",
            ]
        if machine in ("aarch64", "arm64"):
            return [
                "aarch64-unknown-linux-gnu",
                "aarch64-unknown-linux-musl",
            ]
    if system == "Darwin":
        if machine in ("arm64", "aarch64"):
            return ["aarch64-apple-darwin"]
        if machine in ("x86_64", "amd64"):
            return ["x86_64-apple-darwin"]
    if system == "Windows":
        if machine in ("x86_64", "amd64"):
            return [
                "x86_64-pc-windows-msvc",
                "x86_64-pc-windows-gnu",
            ]
        if machine in ("arm64", "aarch64"):
            return ["aarch64-pc-windows-msvc"]
    return []


def _candidate_dirs() -> List[str]:
    here = os.path.abspath(os.path.dirname(__file__))
    root = os.path.abspath(os.path.join(here, "..", "..", ".."))
    rel_dirs = [
        os.path.join("target", "release"),
        os.path.join("target", "debug"),
        "target",
    ]
    for triple in _target_triples():
        rel_dirs.append(os.path.join("target", triple, "release"))
        rel_dirs.append(os.path.join("target", triple, "debug"))
    return [os.path.join(root, rel) for rel in rel_dirs]


def _load_library() -> ctypes.CDLL:
    lib_name = _LIB_NAMES.get(platform.system(), "libmodelbox_ffi.so")
    env_lib = os.environ.get(_ENV_LIB)
    if env_lib:
        if os.path.isfile(env_lib):
            return ctypes.CDLL(env_lib)
        raise OSError(
            f"{_ENV_LIB}={env_lib!r} is not an existing file; "
            f"point it at the built {lib_name} or unset it"
        )

    candidates = [
        os.path.join(directory, lib_name) for directory in _candidate_dirs()
    ]
    for path in candidates:
        if os.path.isfile(path):
            return ctypes.CDLL(path)

    raise OSError(
        f"{lib_name} not found; build it with `cargo build -p modelbox-ffi` "
        f"or set {_ENV_LIB} to the shared library path"
    )


def _get_lib() -> ctypes.CDLL:
    global _lib
    if _lib is None:
        lib = _load_library()
        lib.modelbox_version.restype = ctypes.c_char_p
        lib.modelbox_version.argtypes = []

        lib.modelbox_run.restype = ctypes.POINTER(ctypes.c_char)
        lib.modelbox_run.argtypes = [ctypes.c_char_p, ctypes.c_char_p]

        lib.modelbox_free_string.restype = None
        lib.modelbox_free_string.argtypes = [ctypes.POINTER(ctypes.c_char)]

        lib.modelbox_last_error.restype = ctypes.c_char_p
        lib.modelbox_last_error.argtypes = []
        _lib = lib
    return _lib


def version() -> str:
    """Return the semantic ABI version of the underlying runtime."""
    raw = _get_lib().modelbox_version()
    return raw.decode("utf-8") if raw else "unknown"


def _last_error() -> str:
    raw = _get_lib().modelbox_last_error()
    return raw.decode("utf-8") if raw else "unknown error"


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

    lib = _get_lib()
    ptr = lib.modelbox_run(
        graph_text.encode("utf-8"),
        input_text.encode("utf-8"),
    )
    if not ptr:
        raise RuntimeError(f"modelbox run failed: {_last_error()}")
    try:
        raw = ctypes.cast(ptr, ctypes.c_char_p).value
        return json.loads(raw.decode("utf-8"))
    finally:
        lib.modelbox_free_string(ptr)


__all__ = ["version", "run"]