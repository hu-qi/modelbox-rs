//! Deterministic trace dump for the pinned YOLOv8n image pipeline.
//!
//! Writes the exact preprocessing tensor and raw model output as little-endian
//! f32 binaries plus a JSON metadata record, so an independent reference
//! implementation can be compared element by element. This is observability
//! for the reference-comparison axis; it changes no inference behaviour.

use std::fs;
use std::path::Path;

use modelbox_core::{FlowError, TensorF32};
use serde_json::Value as JsonValue;

pub(super) const PREPROCESS_FILE: &str = "preprocess-chw-f32.bin";
pub(super) const RAW_OUTPUT_FILE: &str = "raw-output-f32.bin";
pub(super) const TRACE_FILE: &str = "trace.json";

fn invalid(message: impl std::fmt::Display) -> FlowError {
    FlowError::Execution(format!("YOLO trace dump: {message}"))
}

fn little_endian_f32(tensor: &TensorF32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(tensor.data().len() * 4);
    for value in tensor.data() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

pub(super) fn write(
    dir: &str,
    input: &TensorF32,
    output: &TensorF32,
    metadata: JsonValue,
) -> modelbox_core::Result<()> {
    let root = Path::new(dir);
    if dir.trim().is_empty() {
        return Err(invalid("trace directory must not be empty"));
    }
    fs::create_dir_all(root).map_err(invalid)?;
    fs::write(root.join(PREPROCESS_FILE), little_endian_f32(input)).map_err(invalid)?;
    fs::write(root.join(RAW_OUTPUT_FILE), little_endian_f32(output)).map_err(invalid)?;
    let mut contents = serde_json::to_string_pretty(&metadata)?;
    contents.push('\n');
    fs::write(root.join(TRACE_FILE), contents).map_err(invalid)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use modelbox_core::TensorF32;

    use super::{little_endian_f32, write, PREPROCESS_FILE, RAW_OUTPUT_FILE, TRACE_FILE};

    fn fixture() -> TensorF32 {
        TensorF32::new(vec![1, 2, 2], vec![1.0, -2.0, 0.5, 114.0 / 255.0]).unwrap()
    }

    #[test]
    fn encodes_little_endian_f32_bytes() {
        let bytes = little_endian_f32(&fixture());
        assert_eq!(bytes.len(), 16);
        assert_eq!(&bytes[0..4], &1.0_f32.to_le_bytes());
        assert_eq!(&bytes[4..8], &(-2.0_f32).to_le_bytes());
    }

    #[test]
    fn writes_trace_files_and_metadata() {
        let dir = std::env::temp_dir().join(format!("modelbox-yolo-trace-{}", std::process::id()));
        let path = dir.to_str().unwrap();
        let input = fixture();
        let output = fixture();
        write(
            path,
            &input,
            &output,
            json!({"kind": "test", "shape": [1, 2, 2]}),
        )
        .unwrap();

        let preprocess = fs::read(dir.join(PREPROCESS_FILE)).unwrap();
        let raw_output = fs::read(dir.join(RAW_OUTPUT_FILE)).unwrap();
        assert_eq!(preprocess, little_endian_f32(&input));
        assert_eq!(raw_output, little_endian_f32(&output));
        let metadata: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join(TRACE_FILE)).unwrap()).unwrap();
        assert_eq!(metadata["kind"], "test");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_empty_directory() {
        let input = fixture();
        assert!(write("  ", &input, &input, json!({})).is_err());
    }
}
