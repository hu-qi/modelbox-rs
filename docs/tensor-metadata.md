# Tensor JSON metadata (layout version, dtype, device)

Issue #2 asks for *versioned* tensor metadata (dtype, shape, device placement) rather than a bare
`{shape, data}` pair. Tensors serialize through `TensorRepr` / `TensorI64Repr` in
`crates/modelbox-core/src/value.rs`, which now carry an explicit envelope:

```json
{
  "v": 1,
  "dtype": "f32",
  "device": "cpu",
  "shape": [1, 3, 640, 640],
  "data": [ ... ]
}
```

## Rules

| Field | On write | On read |
|---|---|---|
| `v` | always `1` (`TENSOR_LAYOUT_VERSION`) | absent → assumed `1`; any other value → **error** (`unsupported tensor layout version N`) |
| `dtype` | `f32` or `i64`, matching the carrying type | absent → not checked; present but mismatched → **error** (`tensor dtype mismatch`), never a silent cast |
| `device` | always `cpu` | absent → assumed `cpu`; anything else → **error** (device-backed buffers and zero-copy transfer are out of scope) |

The three fields are `Option<T>` on purpose: **"key absent" and "key present with a value" are different
inputs**. Legacy traces written before this change have no envelope and must keep parsing, while a JSON
that explicitly says `"v": 2` or `"device": "gpu"` must fail loudly instead of being silently reinterpreted.

## What this does not claim

- No GPU/NPU placement, no zero-copy, no device-to-device transfer.
- No dtype conversion: an `i64` payload declared as `f32` is rejected, not coerced.
- The shape/data constraints of `TensorF32::new` (max rank 8, no zero dims, ≤ 8,388,608 elements, all
  values finite) are unchanged and still validated after the envelope.

Tests: `crates/modelbox-core/tests/tensors.rs` covers legacy JSON, round-trip, and each rejection reason.
