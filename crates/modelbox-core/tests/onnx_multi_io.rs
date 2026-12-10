#![cfg(feature = "onnx")]
//! Issue #59：ONNX FlowUnit 的多输入/多输出、动态 shape 与非 f32 dtype。
//!
//! 模型由 `examples/multi_io/gen_models.py` 生成（opset 17，输入维度用符号 `N`）：
//! - `add2.onnx`  ：a[N] + b[N] -> sum[N]       （两输入）
//! - `split2.onnx`：x[N,2] -> left[N,1]/right[N,1]（两输出）
//! - `argmax_i64.onnx`：x[N] -> idx(int64 标量)（非 f32 输出）

use std::path::PathBuf;

use modelbox_core::{FlowError, OnnxCpuFlowUnit};
use modelbox_core::{FlowUnit, TensorF32, TensorI64, Value};
use serde_json::json;

fn model(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/multi_io")
        .join(name)
}

fn f32_tensor(shape: Vec<usize>, data: Vec<f32>) -> Value {
    Value::TensorF32(TensorF32::new(shape, data).expect("valid f32 tensor"))
}

#[test]
fn multi_input_ports_follow_model_signature() {
    let unit = OnnxCpuFlowUnit::load(model("add2.onnx")).unwrap();
    let inputs: Vec<&str> = unit.inputs().iter().map(|port| port.name).collect();
    assert_eq!(inputs, vec!["a", "b"], "ports must keep ONNX graph order");
    assert_eq!(unit.outputs().len(), 1);
    assert_eq!(unit.input_names(), ["a".to_owned(), "b".to_owned()]);
}

#[test]
fn multi_input_runs_and_respects_dynamic_length() {
    let unit = OnnxCpuFlowUnit::load(model("add2.onnx")).unwrap();

    for length in [1usize, 3, 7] {
        let a: Vec<f32> = (0..length).map(|i| i as f32).collect();
        let b: Vec<f32> = (0..length).map(|i| 10.0 * (i as f32 + 1.0)).collect();
        let out = unit
            .process(
                &[
                    f32_tensor(vec![length], a.clone()),
                    f32_tensor(vec![length], b.clone()),
                ],
                &json!({}),
            )
            .expect("multi-input infer");
        match &out[0] {
            Value::TensorF32(tensor) => {
                assert_eq!(
                    tensor.shape(),
                    &[length],
                    "dynamic dim must be resolved from runtime input"
                );
                let expected: Vec<f32> = a.iter().zip(b.iter()).map(|(x, y)| x + y).collect();
                assert_eq!(tensor.data(), expected.as_slice());
            }
            other => panic!("expected tensor_f32, got {:?}", other.data_type()),
        }
    }
}

#[test]
fn multi_output_returns_each_port_in_order() {
    let unit = OnnxCpuFlowUnit::load(model("split2.onnx")).unwrap();
    assert_eq!(unit.outputs().len(), 2);
    let names: Vec<&str> = unit.outputs().iter().map(|port| port.name).collect();
    assert_eq!(names, vec!["left", "right"]);

    let out = unit
        .process(
            &[f32_tensor(vec![2, 2], vec![1.0, 2.0, 3.0, 4.0])],
            &json!({}),
        )
        .expect("multi-output infer");
    assert_eq!(out.len(), 2);
    match (&out[0], &out[1]) {
        (Value::TensorF32(left), Value::TensorF32(right)) => {
            assert_eq!(left.shape(), &[2, 1]);
            assert_eq!(left.data(), &[1.0, 3.0]);
            assert_eq!(right.data(), &[2.0, 4.0]);
        }
        _ => panic!("expected two tensor_f32 outputs"),
    }
}

#[test]
fn int64_output_is_preserved_as_int64() {
    let unit = OnnxCpuFlowUnit::load(model("argmax_i64.onnx")).unwrap();
    assert_eq!(
        unit.outputs()[0].data_type,
        modelbox_core::DataType::TensorI64
    );

    let out = unit
        .process(&[f32_tensor(vec![4], vec![0.1, 0.9, 0.3, 0.2])], &json!({}))
        .expect("argmax infer");
    match &out[0] {
        Value::TensorI64(tensor) => {
            assert_eq!(
                tensor.shape(),
                &[] as &[usize],
                "scalar output has empty shape"
            );
            assert_eq!(tensor.data(), &[1]);
        }
        other => panic!("expected tensor_i64, got {:?}", other.data_type()),
    }
}

#[test]
fn int64_tensor_round_trips_through_value_model() {
    let tensor = TensorI64::new(vec![2, 2], vec![1, 2, 3, 4]).unwrap();
    let value = Value::TensorI64(tensor);
    let encoded = serde_json::to_string(&value).unwrap();
    let decoded: Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, value);
    assert_eq!(decoded.data_type(), modelbox_core::DataType::TensorI64);
}

#[test]
fn wrong_input_arity_is_rejected_with_port_names() {
    let unit = OnnxCpuFlowUnit::load(model("add2.onnx")).unwrap();
    let error = unit
        .process(&[f32_tensor(vec![2], vec![1.0, 2.0])], &json!({}))
        .expect_err("arity mismatch must fail");
    match error {
        FlowError::Execution(message) => {
            assert!(
                message.contains("expects 2 input"),
                "unexpected message: {message}"
            );
            assert!(
                message.contains("a, b"),
                "message should list port names: {message}"
            );
        }
        other => panic!("unexpected error kind: {other:?}"),
    }
}

#[test]
fn dtype_mismatch_is_rejected_before_running() {
    let unit = OnnxCpuFlowUnit::load(model("add2.onnx")).unwrap();
    let bad = Value::TensorI64(TensorI64::new(vec![2], vec![1, 2]).unwrap());
    let error = unit
        .process(&[bad, f32_tensor(vec![2], vec![1.0, 2.0])], &json!({}))
        .expect_err("dtype mismatch must fail");
    match error {
        FlowError::Execution(message) => {
            assert!(
                message.contains("expects TensorF32"),
                "unexpected message: {message}"
            );
        }
        other => panic!("unexpected error kind: {other:?}"),
    }
}

#[test]
fn dynamic_shape_metadata_is_declared_as_dtype_only() {
    // 端口只声明 dtype；具体维度在运行时解析（split2 的输入是 [N,2]）。
    let unit = OnnxCpuFlowUnit::load(model("split2.onnx")).unwrap();
    assert_eq!(
        unit.inputs()[0].data_type,
        modelbox_core::DataType::TensorF32
    );
    let out = unit
        .process(
            &[f32_tensor(vec![3, 2], vec![1., 2., 3., 4., 5., 6.])],
            &json!({}),
        )
        .expect("dynamic batch infer");
    match &out[0] {
        Value::TensorF32(left) => assert_eq!(left.shape(), &[3, 1]),
        _ => panic!("expected tensor_f32"),
    }
}

// ---- 设备 Provider 扩展点（Issue #59 第 4 项）---------------------------------

use modelbox_core::onnx::OnnxExecutionProvider;

#[test]
fn default_provider_is_cpu() {
    let unit = OnnxCpuFlowUnit::load(model("add2.onnx")).unwrap();
    assert_eq!(unit.execution_provider(), "cpu");
}

#[test]
fn custom_provider_is_invoked_and_recorded() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CONFIGURED: AtomicUsize = AtomicUsize::new(0);

    struct RecordingProvider;
    impl OnnxExecutionProvider for RecordingProvider {
        fn name(&self) -> &'static str {
            "recording"
        }
        fn configure(
            &self,
            builder: modelbox_core::onnx::SessionBuilder,
        ) -> modelbox_core::Result<modelbox_core::onnx::SessionBuilder> {
            CONFIGURED.fetch_add(1, Ordering::SeqCst);
            Ok(builder)
        }
    }

    let unit = OnnxCpuFlowUnit::load_with_provider(model("add2.onnx"), &RecordingProvider).unwrap();
    assert_eq!(
        CONFIGURED.load(Ordering::SeqCst),
        1,
        "provider must be configured exactly once"
    );
    assert_eq!(unit.execution_provider(), "recording");
    // 自定义 provider 不影响推理语义
    let out = unit
        .process(
            &[
                f32_tensor(vec![2], vec![1.0, 2.0]),
                f32_tensor(vec![2], vec![3.0, 4.0]),
            ],
            &json!({}),
        )
        .expect("infer with custom provider");
    match &out[0] {
        Value::TensorF32(t) => assert_eq!(t.data(), &[4.0, 6.0]),
        _ => panic!("expected tensor_f32"),
    }
}

#[test]
fn provider_configure_error_is_propagated() {
    struct FailingProvider;
    impl OnnxExecutionProvider for FailingProvider {
        fn name(&self) -> &'static str {
            "failing"
        }
        fn configure(
            &self,
            _builder: modelbox_core::onnx::SessionBuilder,
        ) -> modelbox_core::Result<modelbox_core::onnx::SessionBuilder> {
            Err(FlowError::Execution("device unavailable".to_owned()))
        }
    }
    let result = OnnxCpuFlowUnit::load_with_provider(model("add2.onnx"), &FailingProvider);
    let error = match result {
        Ok(_) => panic!("provider failure must abort load"),
        Err(error) => error,
    };
    match error {
        FlowError::Execution(message) => assert!(message.contains("device unavailable")),
        other => panic!("unexpected error: {other:?}"),
    }
}
