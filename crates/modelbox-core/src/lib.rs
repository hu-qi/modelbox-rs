//! ModelBox Rust v0.1: typed dataflow graph compilation and bounded execution.
//!
//! This CPU-first milestone deliberately does not claim binary compatibility with
//! legacy ModelBox drivers or support for GPU/NPU execution.

mod compatibility;
mod cpu_buffer;
pub mod edge;
mod error;
mod flow_unit;
mod graph;
mod memstat;
mod runtime;
mod stream;
mod value;

#[cfg(feature = "onnx")]
mod onnx_cpu;
#[cfg(feature = "onnx")]
pub use onnx_cpu::OnnxCpuFlowUnit;

/// ONNX 适配层的公开入口（执行设备扩展点，Issue #59）。
#[cfg(feature = "onnx")]
pub mod onnx {
    pub use crate::onnx_cpu::{CpuExecutionProvider, OnnxExecutionProvider};
    pub use ort::session::builder::SessionBuilder;
}

pub use compatibility::{
    compatibility_manifest, CompatibilityBoundary, CompatibilityManifest, CompatibilityStatus,
    C_ABI_VERSION, FLOWUNIT_RUST_API_VERSION, GRAPH_JSON_SCHEMA_VERSION,
    LEGACY_DOT_TOML_READ_API_VERSION,
};
pub use cpu_buffer::{BufferMetaValue, CpuBuffer};
pub use error::FlowError;
pub use flow_unit::{FlowRegistry, FlowUnit, FlowUnitDescriptor, PortDef, PortDescriptor};
pub use graph::{EdgeSpec, ExecutionPlan, GraphSpec, NodeSpec};
pub use memstat::{process_memory, ProcessMemory};
pub use runtime::{
    worker_pool_live_threads, EdgeChannelProfile, EdgeDeliveryEvent, EdgeTracedRun, NodeProfile,
    NodeTransportProfile, ProfiledRun, RunResult, Runtime, TraceEvent, TracedRun,
    TransportProfiledRun,
};
pub use stream::{FrameId, StreamFrame, StreamOptions, StreamSession, StreamSummary};
pub use value::{DataType, TensorF32, TensorI64, Value};

pub type Result<T> = std::result::Result<T, FlowError>;

#[cfg(feature = "otel")]
pub mod otel;
