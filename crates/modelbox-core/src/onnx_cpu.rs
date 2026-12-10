//! Optional CPU-only ONNX Runtime adapter.
//!
//! 能力边界（Issue #59 扩展后）：
//! - **多输入 / 多输出**：端口按 session 的输入输出顺序动态生成，名字沿用 ONNX 图里的名字；
//! - **动态 shape**：端口只声明 dtype，具体维度在每次 `process` 时由实际张量决定，
//!   输出 shape 直接取 ORT 运行结果（含符号维度解析后的真实值）；
//! - **其他 dtype**：f32 与 int64 为一等公民（其余 dtype 在加载期明确拒绝，而不是静默转换）。
//!
//! 并发：Session 不是 `Sync` 的，用 Mutex 串行化 `run`（与既有行为一致）。

use std::path::Path;
use std::sync::Mutex;

use ort::session::builder::SessionBuilder;
use ort::session::Session;
use ort::value::{TensorRef, ValueType};
use serde_json::Value as JsonValue;

use crate::{DataType, FlowError, FlowUnit, PortDef, Result, TensorF32, TensorI64, Value};

/// 执行设备扩展点（Issue #59「设备 Provider 抽象」）。
///
/// 当前只实现 CPU；新增设备（如 NPU/GPU）时实现本 trait 并传给
/// [`OnnxCpuFlowUnit::load_with_provider`] 即可，不需要改动 FlowUnit 代码。
/// 未实现的设备会在构建会话阶段显式失败，而不是静默回退到 CPU。
pub trait OnnxExecutionProvider: Send + Sync {
    /// 提供方名字，用于日志与错误信息。
    fn name(&self) -> &'static str;

    /// 在创建 session 前配置 builder（设备注册、线程数、优化级别等）。
    fn configure(&self, builder: SessionBuilder) -> Result<SessionBuilder>;
}

/// 默认 CPU 提供方。
#[derive(Debug, Default, Clone, Copy)]
pub struct CpuExecutionProvider;

impl OnnxExecutionProvider for CpuExecutionProvider {
    fn name(&self) -> &'static str {
        "cpu"
    }

    fn configure(&self, builder: SessionBuilder) -> Result<SessionBuilder> {
        Ok(builder)
    }
}

pub struct OnnxCpuFlowUnit {
    session: Mutex<Session>,
    /// 端口信息用 `Box::leak` 提升为 `'static`：单元在进程内长期存活，
    /// 泄漏量级为「每个模型几十字节」，换取 `FlowUnit` 现有签名不变（避免波及全部实现）。
    ///
    /// 边界：泄漏是**每次 `load` 一份且不回收**——重复加载同一模型会累积泄漏；
    /// 当前只在少数长驻单元上使用，若将来需要频繁重建单元，应收敛为 owned/缓存端口。
    inputs: &'static [PortDef],
    outputs: &'static [PortDef],
    input_names: Vec<String>,
    output_names: Vec<String>,
    provider: String,
}

fn onnx_error(error: impl std::fmt::Display) -> FlowError {
    FlowError::Execution(format!("ONNX CPU: {error}"))
}

/// ORT dtype → 端口 dtype。只接受已实现的张量种类，其余在加载期报错。
fn dtype_of(value_type: &ValueType) -> Result<DataType> {
    match value_type.tensor_type() {
        Some(ort::value::TensorElementType::Float32) => Ok(DataType::TensorF32),
        Some(ort::value::TensorElementType::Int64) => Ok(DataType::TensorI64),
        Some(other) => Err(onnx_error(format!(
            "unsupported ONNX tensor dtype {other:?}: only float32 and int64 are wired"
        ))),
        None => Err(onnx_error(
            "only tensor inputs/outputs are supported (sequence/map outputs are out of scope)",
        )),
    }
}

fn leaked_ports(names: &[String], types: &[DataType]) -> &'static [PortDef] {
    let ports: Vec<PortDef> = names
        .iter()
        .zip(types)
        .map(|(name, data_type)| PortDef {
            name: Box::leak(name.clone().into_boxed_str()),
            data_type: *data_type,
        })
        .collect();
    Box::leak(ports.into_boxed_slice())
}

impl OnnxCpuFlowUnit {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        Self::load_with_provider(path, &CpuExecutionProvider)
    }

    /// 按指定设备提供方加载模型（Issue #59 扩展点）。
    pub fn load_with_provider(
        path: impl AsRef<Path>,
        provider: &dyn OnnxExecutionProvider,
    ) -> Result<Self> {
        let mut builder = provider
            .configure(Session::builder().map_err(onnx_error)?)
            .map_err(onnx_error)?;
        let session = builder
            .commit_from_file(path.as_ref())
            .map_err(onnx_error)?;
        let mut unit = Self::from_session(session)?;
        unit.provider = provider.name().to_owned();
        Ok(unit)
    }

    /// Builds the session from already-read ONNX model bytes.
    ///
    /// This exists so benchmarks can time disk I/O separately from ORT
    /// Session construction. The resulting session has the same input/output
    /// contract as [`OnnxCpuFlowUnit::load`].
    ///
    /// 边界：本变体只走 ORT 默认构建路径，不接受 [`OnnxExecutionProvider`]，
    /// 因此 `execution_provider()` 恒为 `cpu`；设备扩展点只覆盖文件路径加载
    /// （[`OnnxCpuFlowUnit::load_with_provider`]）。
    pub fn load_from_memory(bytes: &[u8]) -> Result<Self> {
        let session = Session::builder()
            .map_err(onnx_error)?
            .commit_from_memory(bytes)
            .map_err(onnx_error)?;
        Self::from_session(session)
    }

    /// 当前会话使用的设备提供方名字（默认 `cpu`）。
    pub fn execution_provider(&self) -> &str {
        &self.provider
    }

    fn from_session(session: Session) -> Result<Self> {
        if session.inputs().is_empty() || session.outputs().is_empty() {
            return Err(onnx_error(
                "model must declare at least one input and one output",
            ));
        }

        let mut input_names = Vec::with_capacity(session.inputs().len());
        let mut input_types = Vec::with_capacity(session.inputs().len());
        for outlet in session.inputs() {
            input_names.push(outlet.name().to_owned());
            input_types.push(dtype_of(outlet.dtype())?);
        }

        let mut output_names = Vec::with_capacity(session.outputs().len());
        let mut output_types = Vec::with_capacity(session.outputs().len());
        for outlet in session.outputs() {
            output_names.push(outlet.name().to_owned());
            output_types.push(dtype_of(outlet.dtype())?);
        }

        // 端口命名策略（兼容性）：单输入沿用历史名 "in"，单输出沿用 "out"；
        // 多输入/多输出时按 ONNX 图里的名字暴露，便于在 GraphSpec 里按语义连线。
        // ORT 喂数据始终用 `input_names`（ONNX 真实名字），与 PortDef 名字解耦。
        let input_port_names: Vec<String> = if input_names.len() == 1 {
            vec!["in".to_owned()]
        } else {
            input_names.clone()
        };
        let output_port_names: Vec<String> = if output_names.len() == 1 {
            vec!["out".to_owned()]
        } else {
            output_names.clone()
        };

        Ok(Self {
            inputs: leaked_ports(&input_port_names, &input_types),
            outputs: leaked_ports(&output_port_names, &output_types),
            input_names,
            output_names,
            provider: "cpu".to_owned(),
            session: Mutex::new(session),
        })
    }

    /// 模型声明的输入端口名（按 ONNX 图顺序）。
    pub fn input_names(&self) -> &[String] {
        &self.input_names
    }

    /// 模型声明的输出端口名（按 ONNX 图顺序）。
    pub fn output_names(&self) -> &[String] {
        &self.output_names
    }
}

/// 把 `Value` 转成 ORT 张量视图；dtype 必须与端口声明一致。
fn tensor_ref_for<'a>(
    value: &'a Value,
    expected: DataType,
) -> Result<ort::value::ValueRef<'a, ort::value::DynValueTypeMarker>> {
    match (value, expected) {
        (Value::TensorF32(tensor), DataType::TensorF32) => {
            let view =
                TensorRef::from_array_view((tensor.shape(), tensor.data())).map_err(onnx_error)?;
            Ok(view.into_dyn())
        }
        (Value::TensorI64(tensor), DataType::TensorI64) => {
            let view =
                TensorRef::from_array_view((tensor.shape(), tensor.data())).map_err(onnx_error)?;
            Ok(view.into_dyn())
        }
        (other, expected) => Err(onnx_error(format!(
            "port expects {expected:?} but got {:?}",
            other.data_type()
        ))),
    }
}

impl FlowUnit for OnnxCpuFlowUnit {
    fn name(&self) -> &'static str {
        "onnx.cpu"
    }

    fn inputs(&self) -> &'static [PortDef] {
        self.inputs
    }

    fn outputs(&self) -> &'static [PortDef] {
        self.outputs
    }

    fn process(&self, values: &[Value], _config: &JsonValue) -> Result<Vec<Value>> {
        if values.len() != self.inputs.len() {
            return Err(onnx_error(format!(
                "model expects {} input(s) ({}), got {}",
                self.inputs.len(),
                self.input_names.join(", "),
                values.len()
            )));
        }

        // 逐端口校验 dtype：错配在调用 ORT 前就失败，避免「跑通了但类型被悄悄转掉」。
        let mut feed: Vec<(
            String,
            ort::value::ValueRef<'_, ort::value::DynValueTypeMarker>,
        )> = Vec::with_capacity(values.len());
        for (value, (port, name)) in values
            .iter()
            .zip(self.inputs.iter().zip(self.input_names.iter()))
        {
            feed.push((name.clone(), tensor_ref_for(value, port.data_type)?));
        }

        let mut session = self.session.lock().map_err(onnx_error)?;
        let outputs = session.run(feed).map_err(onnx_error)?;

        let mut result = Vec::with_capacity(self.outputs.len());
        for (index, port) in self.outputs.iter().enumerate() {
            // SessionOutputs 只按名字索引；按 session.outputs() 的顺序取名字即可保证顺序一致。
            let name = &self.output_names[index];
            let value = outputs
                .get(name.as_str())
                .ok_or_else(|| onnx_error(format!("missing output #{index} ({name})")))?;
            result.push(match port.data_type {
                DataType::TensorF32 => {
                    let (shape, data) = value.try_extract_tensor::<f32>().map_err(onnx_error)?;
                    let dims = dims_of(shape)?;
                    Value::TensorF32(TensorF32::new(dims, data.to_vec())?)
                }
                DataType::TensorI64 => {
                    let (shape, data) = value.try_extract_tensor::<i64>().map_err(onnx_error)?;
                    let dims = dims_of(shape)?;
                    Value::TensorI64(TensorI64::new(dims, data.to_vec())?)
                }
                other => {
                    return Err(onnx_error(format!(
                        "output {} declares unsupported dtype {other:?}",
                        self.output_names[index]
                    )))
                }
            });
        }
        Ok(result)
    }
}

fn dims_of(shape: &[i64]) -> Result<Vec<usize>> {
    shape
        .iter()
        .map(|&dim| {
            usize::try_from(dim).map_err(|_| onnx_error(format!("negative output dimension {dim}")))
        })
        .collect()
}
