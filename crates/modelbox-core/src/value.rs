use serde::{Deserialize, Serialize};

use crate::CpuBuffer;

/// Edge port types are checked before workers are launched.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataType {
    Text,
    Integer,
    Boolean,
    Bytes,
    CpuBuffer,
    TensorF32,
    /// int64 tensor (ONNX `tensor(int64)`): indices/labels/argmax results.
    TensorI64,
}

/// Owned values avoid exposing borrowed buffers across worker lifetimes.
/// Device-backed buffers and zero-copy transfer are intentionally out of scope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Value {
    Text(String),
    Integer(i64),
    Boolean(bool),
    Bytes(Vec<u8>),
    CpuBuffer(CpuBuffer),
    TensorF32(TensorF32),
    TensorI64(TensorI64),
}

impl Value {
    pub fn data_type(&self) -> DataType {
        match self {
            Self::Text(_) => DataType::Text,
            Self::Integer(_) => DataType::Integer,
            Self::Boolean(_) => DataType::Boolean,
            Self::Bytes(_) => DataType::Bytes,
            Self::CpuBuffer(_) => DataType::CpuBuffer,
            Self::TensorF32(_) => DataType::TensorF32,
            Self::TensorI64(_) => DataType::TensorI64,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TensorRepr", into = "TensorRepr")]
pub struct TensorF32 {
    shape: Vec<usize>,
    data: Vec<f32>,
}

/// 张量 JSON 封皮的当前布局版本（Issue #2：版本化 Tensor 元数据）。
pub const TENSOR_LAYOUT_VERSION: u8 = 1;

/// 版本化封皮：`v` / `dtype` / `device` 参与校验。
///
/// 三个字段都是 `Option`，因为「**字段缺省**」与「显式写了某个值」语义不同：
/// 旧 JSON 没有这些键，必须继续可读；而显式写了不支持的版本/dtype/device 时必须**报错**，
/// 不能静默按当前版本处理（否则跨版本张量会被误读）。
#[derive(Clone, Debug, Serialize, Deserialize)]
struct TensorRepr {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    v: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dtype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<String>,
    shape: Vec<usize>,
    data: Vec<f32>,
}

fn validate_envelope(
    version: Option<u8>,
    dtype: Option<&str>,
    device: Option<&str>,
    expected_dtype: &str,
) -> std::result::Result<(), String> {
    if let Some(version) = version {
        if version != TENSOR_LAYOUT_VERSION {
            return Err(format!(
                "unsupported tensor layout version {version}; this build understands v{TENSOR_LAYOUT_VERSION}"
            ));
        }
    }
    if let Some(dtype) = dtype {
        if dtype != expected_dtype {
            return Err(format!(
                "tensor dtype mismatch: envelope says {dtype:?}, tensor carries {expected_dtype:?}"
            ));
        }
    }
    if let Some(device) = device {
        if device != "cpu" {
            return Err(format!(
                "unsupported tensor device {device:?}; device-backed buffers and zero-copy transfer are out of scope"
            ));
        }
    }
    Ok(())
}

impl TryFrom<TensorRepr> for TensorF32 {
    type Error = String;

    fn try_from(raw: TensorRepr) -> std::result::Result<Self, Self::Error> {
        validate_envelope(raw.v, raw.dtype.as_deref(), raw.device.as_deref(), "f32")?;
        Self::new(raw.shape, raw.data).map_err(|error| error.to_string())
    }
}

impl From<TensorF32> for TensorRepr {
    fn from(value: TensorF32) -> Self {
        Self {
            v: Some(TENSOR_LAYOUT_VERSION),
            dtype: Some("f32".to_owned()),
            device: Some("cpu".to_owned()),
            shape: value.shape,
            data: value.data,
        }
    }
}

impl TensorF32 {
    /// Owned contiguous row-major f32 tensor on CPU.
    /// Shape [] denotes one scalar element.
    pub fn new(shape: Vec<usize>, data: Vec<f32>) -> crate::Result<Self> {
        if shape.len() > 8 || shape.contains(&0) {
            return Err(crate::FlowError::Execution(
                "invalid tensor rank or dimension".to_owned(),
            ));
        }
        let count = shape
            .iter()
            .try_fold(1usize, |a, &b| a.checked_mul(b))
            .ok_or_else(|| crate::FlowError::Execution("tensor size overflow".to_owned()))?;
        if count > 8_388_608 || count != data.len() {
            return Err(crate::FlowError::Execution(format!(
                "tensor requires {count} values; got {}",
                data.len()
            )));
        }
        if data.iter().any(|v| !v.is_finite()) {
            return Err(crate::FlowError::Execution(
                "tensor has non-finite values".to_owned(),
            ));
        }
        Ok(Self { shape, data })
    }

    pub fn shape(&self) -> &[usize] {
        &self.shape
    }

    pub fn data(&self) -> &[f32] {
        &self.data
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TensorI64Repr", into = "TensorI64Repr")]
pub struct TensorI64 {
    shape: Vec<usize>,
    data: Vec<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TensorI64Repr {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    v: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dtype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<String>,
    shape: Vec<usize>,
    data: Vec<i64>,
}

impl TryFrom<TensorI64Repr> for TensorI64 {
    type Error = String;

    fn try_from(raw: TensorI64Repr) -> std::result::Result<Self, Self::Error> {
        validate_envelope(raw.v, raw.dtype.as_deref(), raw.device.as_deref(), "i64")?;
        Self::new(raw.shape, raw.data).map_err(|error| error.to_string())
    }
}

impl From<TensorI64> for TensorI64Repr {
    fn from(value: TensorI64) -> Self {
        Self {
            v: Some(TENSOR_LAYOUT_VERSION),
            dtype: Some("i64".to_owned()),
            device: Some("cpu".to_owned()),
            shape: value.shape,
            data: value.data,
        }
    }
}

impl TensorI64 {
    /// Owned contiguous row-major i64 tensor on CPU (zero-dim shape = scalar).
    pub fn new(shape: Vec<usize>, data: Vec<i64>) -> crate::Result<Self> {
        if shape.len() > 8 || shape.contains(&0) {
            return Err(crate::FlowError::Execution(
                "invalid tensor rank or dimension".to_owned(),
            ));
        }
        let count = shape
            .iter()
            .try_fold(1usize, |a, &b| a.checked_mul(b))
            .ok_or_else(|| crate::FlowError::Execution("tensor size overflow".to_owned()))?;
        if count > 8_388_608 || count != data.len() {
            return Err(crate::FlowError::Execution(format!(
                "tensor requires {count} values; got {}",
                data.len()
            )));
        }
        Ok(Self { shape, data })
    }

    pub fn shape(&self) -> &[usize] {
        &self.shape
    }

    pub fn data(&self) -> &[i64] {
        &self.data
    }
}
