//! `--otel` argument handling and span export orchestration for the `run-*`
//! telemetry commands (see `docs/otel-mapping.md`).
//!
//! Export happens **after** the run has completed and its JSON has been
//! printed: inference output and exit codes never depend on a collector being
//! reachable. Without the `otel` feature the flag is accepted but ignored with
//! a single warning, so the same command line works in both builds.

#[cfg(feature = "otel")]
use std::time::Duration;

use modelbox_core::{EdgeTracedRun, FlowError, ProfiledRun, TracedRun, TransportProfiledRun};

/// Commands that accept `--otel`.
pub const TELEMETRY_COMMANDS: &str = "run-profile, run-trace, run-transport, run-edges";
/// OTLP/HTTP default collector base URL (the exporter appends `/v1/traces`).
#[cfg(feature = "otel")]
pub const DEFAULT_ENDPOINT: &str = "http://localhost:4318";
#[cfg(feature = "otel")]
const EXPORT_TIMEOUT_MS: u64 = 3_000;

/// Parsed `--otel` options.
#[derive(Clone, Debug, Default)]
pub struct OtelArgs {
    pub enabled: bool,
    pub endpoint: Option<String>,
}

impl OtelArgs {
    /// Extracts `--otel` / `--otel-endpoint <URL>` / `--otel-endpoint=<URL>` and
    /// returns the remaining positional arguments in their original order.
    pub fn parse(raw: Vec<String>) -> Result<(Self, Vec<String>), FlowError> {
        let mut parsed = Self::default();
        let mut positional = Vec::new();
        let mut args = raw.into_iter();
        while let Some(argument) = args.next() {
            if argument == "--otel" {
                parsed.enabled = true;
            } else if let Some(value) = argument.strip_prefix("--otel-endpoint=") {
                parsed.set_endpoint(value)?;
            } else if argument == "--otel-endpoint" {
                match args.next() {
                    Some(value) => parsed.set_endpoint(&value)?,
                    None => return Err(missing_endpoint()),
                }
            } else {
                positional.push(argument);
            }
        }
        Ok((parsed, positional))
    }

    fn set_endpoint(&mut self, value: &str) -> Result<(), FlowError> {
        if value.trim().is_empty() {
            return Err(missing_endpoint());
        }
        self.endpoint = Some(value.to_owned());
        self.enabled = true;
        Ok(())
    }

    /// `--otel-endpoint` wins over `OTEL_EXPORTER_OTLP_ENDPOINT`, then the
    /// local collector default. Only meaningful when the `otel` feature is on.
    #[cfg(feature = "otel")]
    pub fn endpoint(&self) -> String {
        self.endpoint
            .clone()
            .or_else(|| {
                std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT")
                    .ok()
                    .filter(|value| !value.trim().is_empty())
            })
            .unwrap_or_else(|| DEFAULT_ENDPOINT.to_owned())
    }
}

fn missing_endpoint() -> FlowError {
    FlowError::Execution("--otel-endpoint requires a collector URL".to_owned())
}

pub fn is_telemetry_command(command: &str) -> bool {
    matches!(
        command,
        "run-profile" | "run-trace" | "run-transport" | "run-edges"
    )
}

/// Exports a profiled run as `modelbox.run` + `modelbox.node.process`.
#[cfg_attr(not(feature = "otel"), allow(unused_variables))]
pub fn export_profiled(args: &OtelArgs, graph: &str, run: &ProfiledRun) {
    if !args.enabled {
        return;
    }
    #[cfg(feature = "otel")]
    export_spans(
        args,
        modelbox_core::otel::spans_for_profiled(run, graph, trace_id()),
    );
    #[cfg(not(feature = "otel"))]
    warn_feature_missing();
}

/// Exports a traced run as `modelbox.run` > `modelbox.frame.process` >
/// `modelbox.node.process`.
#[cfg_attr(not(feature = "otel"), allow(unused_variables))]
pub fn export_traced(args: &OtelArgs, graph: &str, run: &TracedRun) {
    if !args.enabled {
        return;
    }
    #[cfg(feature = "otel")]
    export_spans(
        args,
        modelbox_core::otel::spans_for_traced(run, graph, trace_id()),
    );
    #[cfg(not(feature = "otel"))]
    warn_feature_missing();
}

/// Exports a transport-profiled run as `modelbox.run` + `modelbox.node.transport`.
#[cfg_attr(not(feature = "otel"), allow(unused_variables))]
pub fn export_transport(args: &OtelArgs, graph: &str, run: &TransportProfiledRun) {
    if !args.enabled {
        return;
    }
    #[cfg(feature = "otel")]
    export_spans(
        args,
        modelbox_core::otel::spans_for_transport(run, graph, trace_id()),
    );
    #[cfg(not(feature = "otel"))]
    warn_feature_missing();
}

/// Exports an edge-traced run as `modelbox.run` > `modelbox.edge.channel` >
/// `modelbox.edge.delivery`.
#[cfg_attr(not(feature = "otel"), allow(unused_variables))]
pub fn export_edges(args: &OtelArgs, graph: &str, run: &EdgeTracedRun) {
    if !args.enabled {
        return;
    }
    #[cfg(feature = "otel")]
    export_spans(
        args,
        modelbox_core::otel::spans_for_edges(run, graph, trace_id()),
    );
    #[cfg(not(feature = "otel"))]
    warn_feature_missing();
}

#[cfg(feature = "otel")]
fn export_spans(args: &OtelArgs, spans: Vec<modelbox_core::otel::SpanRecord>) {
    use modelbox_core::otel::{OtlpSpanSink, SpanExporter};

    let endpoint = args.endpoint();
    match OtlpSpanSink::new(&endpoint, Duration::from_millis(EXPORT_TIMEOUT_MS)) {
        Ok(sink) => {
            let mut exporter = SpanExporter::new(sink);
            let stats = exporter.export(&spans);
            eprintln!(
                "modelbox: otel exported={} failed={} endpoint={}",
                stats.exported_spans,
                stats.failed_exports,
                modelbox_core::otel::redacted_endpoint(&endpoint)
            );
        }
        Err(reason) => eprintln!("modelbox: otel disabled: {reason}"),
    }
}

#[cfg(not(feature = "otel"))]
fn warn_feature_missing() {
    eprintln!(
        "modelbox: --otel ignored: this binary was built without the 'otel' feature \
         (rebuild with --features otel)"
    );
}

#[cfg(feature = "otel")]
fn trace_id() -> u128 {
    // Non-zero 128-bit id: export time plus the process id. No extra RNG
    // dependency is pulled in for a value that only needs to be unique per run.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(1);
    let mixed = nanos ^ (u128::from(std::process::id()) << 96);
    if mixed == 0 {
        1
    } else {
        mixed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(raw: &[&str]) -> std::result::Result<(OtelArgs, Vec<String>), FlowError> {
        OtelArgs::parse(raw.iter().map(|value| (*value).to_owned()).collect())
    }

    #[test]
    fn parses_flags_in_any_position() {
        let (parsed, positional) =
            args(&["g.json", "--otel", "text", "--otel-endpoint=http://h:1"]).expect("valid flags");
        assert!(parsed.enabled);
        assert_eq!(parsed.endpoint.as_deref(), Some("http://h:1"));
        assert_eq!(positional, vec!["g.json", "text"]);
    }

    #[test]
    fn parses_separated_endpoint_value() {
        let (parsed, positional) =
            args(&["--otel-endpoint", "http://h:4318", "g.json"]).expect("valid flags");
        assert!(parsed.enabled, "--otel-endpoint implies --otel");
        assert_eq!(parsed.endpoint.as_deref(), Some("http://h:4318"));
        assert_eq!(positional, vec!["g.json"]);
    }

    #[test]
    fn rejects_missing_or_empty_endpoint_value() {
        assert!(args(&["g.json", "--otel-endpoint"]).is_err());
        assert!(args(&["g.json", "--otel-endpoint="]).is_err());
    }

    #[cfg(feature = "otel")]
    #[test]
    fn endpoint_precedence_is_flag_then_env_then_default() {
        let (explicit, _) = args(&["--otel-endpoint=http://flag:1"]).expect("valid flags");
        assert_eq!(explicit.endpoint(), "http://flag:1");
        let (fallback, _) = args(&["--otel"]).expect("valid flags");
        assert!(!fallback.endpoint().is_empty());
    }

    #[test]
    fn telemetry_commands_are_limited_to_the_profiled_modes() {
        for command in ["run-profile", "run-trace", "run-transport", "run-edges"] {
            assert!(is_telemetry_command(command));
        }
        for command in ["run", "run-batch", "demo"] {
            assert!(!is_telemetry_command(command));
        }
    }
}
