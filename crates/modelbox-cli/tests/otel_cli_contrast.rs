//! CLI contrast tests for `--otel`.
//!
//! The `--otel` flag must never change inference output: it only adds optional
//! span export (and, without the `otel` feature, a single warning). Every
//! `run-*` mode is exercised with and without the flag, plus the unreachable
//! endpoint path required by the acceptance criteria.

use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_modelbox");
const HELLO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/hello.json");
const RUN_MODES: [&str; 4] = ["run-profile", "run-trace", "run-transport", "run-edges"];

fn invoke(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("the modelbox binary must be runnable")
}

#[test]
fn otel_flag_keeps_output_and_exit_code_unchanged() {
    for command in RUN_MODES {
        let plain = invoke(&[command, HELLO, "otel-contrast"]);
        assert!(
            plain.status.success(),
            "{command} without --otel failed: {}",
            String::from_utf8_lossy(&plain.stderr)
        );
        let plain_stderr = String::from_utf8_lossy(&plain.stderr);
        assert!(
            !plain_stderr.contains("modelbox: otel"),
            "plain {command} must stay silent about otel: {plain_stderr}"
        );

        let with_otel = invoke(&[
            command,
            HELLO,
            "otel-contrast",
            "--otel",
            "--otel-endpoint=http://127.0.0.1:1",
        ]);
        assert!(
            with_otel.status.success(),
            "{command} with an unreachable endpoint must still exit 0: {}",
            String::from_utf8_lossy(&with_otel.stderr)
        );

        let plain_json: serde_json::Value =
            serde_json::from_slice(&plain.stdout).expect("plain stdout must be JSON");
        let otel_json: serde_json::Value =
            serde_json::from_slice(&with_otel.stdout).expect("otel stdout must be JSON");
        assert_eq!(
            plain_json["result"], otel_json["result"],
            "{command} result must not change when exporting spans"
        );
        let shape = |value: &serde_json::Value| {
            let mut keys: Vec<String> = value
                .as_object()
                .expect("run output is a JSON object")
                .keys()
                .cloned()
                .collect();
            keys.sort();
            keys
        };
        assert_eq!(
            shape(&plain_json),
            shape(&otel_json),
            "{command} output fields must not change when exporting spans"
        );

        let stderr = String::from_utf8_lossy(&with_otel.stderr);
        assert!(!stderr.contains("panicked"), "{command} panicked: {stderr}");
        #[cfg(feature = "otel")]
        assert!(
            stderr.contains("modelbox: otel exported="),
            "{command} must report export counters: {stderr}"
        );
        #[cfg(not(feature = "otel"))]
        assert!(
            stderr.contains("--otel ignored"),
            "{command} must explain that the binary lacks the otel feature: {stderr}"
        );
    }
}

#[test]
fn otel_flag_is_rejected_on_commands_without_telemetry() {
    let output = invoke(&["run", HELLO, "plain", "--otel"]);
    assert!(
        !output.status.success(),
        "run --otel must fail instead of silently ignoring the flag"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--otel") && stderr.contains("run-profile"),
        "the rejection must name the supported commands: {stderr}"
    );
}

#[test]
fn otel_endpoint_flag_requires_a_value() {
    let output = invoke(&["run-trace", HELLO, "plain", "--otel", "--otel-endpoint"]);
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--otel-endpoint"),
        "missing endpoint value must be reported"
    );
}
