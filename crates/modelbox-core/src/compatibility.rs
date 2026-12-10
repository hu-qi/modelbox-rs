//! Machine-readable version and compatibility boundaries.
//!
//! ModelBox-RS is an independent Rust implementation. This module states what
//! this repository does and does not promise to keep compatible. The native
//! Graph JSON schema and the Rust `FlowUnit` API are source/interchange
//! contracts of the current prototype. There is no original ModelBox C++ ABI
//! or plugin binary compatibility. An experimental C ABI is shipped as
//! `modelbox-ffi` v0.1; a stable C ABI remains a v0.5 target.

use serde::Serialize;

/// Native JSON graph interchange schema understood by `GraphSpec`.
pub const GRAPH_JSON_SCHEMA_VERSION: &str = "0.1";
/// Rust source API for implementing and registering `FlowUnit`s.
pub const FLOWUNIT_RUST_API_VERSION: &str = "0.1";
/// Fail-closed, read-only legacy ModelBox DOT/TOML import subset.
pub const LEGACY_DOT_TOML_READ_API_VERSION: &str = "0.1";
/// Shipped C ABI surface version (`modelbox-ffi` v0.1, experimental).
/// A stable C ABI is still a v0.5 target; until then breaking changes are
/// allowed but must bump this version and update `docs/versioning.md`.
pub const C_ABI_VERSION: Option<&str> = Some("0.1");

/// Stability level of a single compatibility surface.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompatibilityStatus {
    /// Versioned and intended to stay compatible within the same version.
    Stable,
    /// Usable now but may change before a stable release.
    Experimental,
    /// A strict, fail-closed subset of an external format.
    ReadOnlySubset,
    /// Designed but not implemented.
    Planned,
    /// Deliberately absent; no compatibility is claimed.
    NotProvided,
}

/// One compatibility surface with its version, status and boundary notes.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CompatibilityBoundary {
    pub surface: &'static str,
    pub version: Option<&'static str>,
    pub status: CompatibilityStatus,
    /// Whether this surface is a binary ABI (as opposed to a JSON/Rust source API).
    pub binary_abi: bool,
    pub notes: &'static str,
}

/// Serializable summary of the version and compatibility boundaries.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CompatibilityManifest {
    pub core_version: &'static str,
    pub graph_json_schema_version: &'static str,
    pub flowunit_rust_api_version: &'static str,
    pub legacy_dot_toml_read_api_version: &'static str,
    pub c_abi_version: Option<&'static str>,
    pub cpp_abi_binary_compatible: bool,
    pub boundaries: Vec<CompatibilityBoundary>,
}

/// Build the current compatibility manifest.
pub fn compatibility_manifest() -> CompatibilityManifest {
    CompatibilityManifest {
        core_version: env!("CARGO_PKG_VERSION"),
        graph_json_schema_version: GRAPH_JSON_SCHEMA_VERSION,
        flowunit_rust_api_version: FLOWUNIT_RUST_API_VERSION,
        legacy_dot_toml_read_api_version: LEGACY_DOT_TOML_READ_API_VERSION,
        c_abi_version: C_ABI_VERSION,
        cpp_abi_binary_compatible: false,
        boundaries: vec![
            CompatibilityBoundary {
                surface: "native_graph_json_schema",
                version: Some(GRAPH_JSON_SCHEMA_VERSION),
                status: CompatibilityStatus::Stable,
                binary_abi: false,
                notes: "GraphSpec interchange JSON; not a C++ or plugin binary ABI.",
            },
            CompatibilityBoundary {
                surface: "legacy_dot_toml_read",
                version: Some(LEGACY_DOT_TOML_READ_API_VERSION),
                status: CompatibilityStatus::ReadOnlySubset,
                binary_abi: false,
                notes:
                    "Strict CPU-text read-only import subset; not legacy functional equivalence.",
            },
            CompatibilityBoundary {
                surface: "flowunit_rust_api",
                version: Some(FLOWUNIT_RUST_API_VERSION),
                status: CompatibilityStatus::Experimental,
                binary_abi: false,
                notes: "Rust trait objects are source-compatible only, not a stable plugin ABI.",
            },
            CompatibilityBoundary {
                surface: "c_abi",
                version: C_ABI_VERSION,
                status: CompatibilityStatus::Experimental,
                binary_abi: true,
                notes: "Experimental C ABI shipped as modelbox-ffi 0.1; stable C ABI remains a v0.5 target.",
            },
            CompatibilityBoundary {
                surface: "cpp_plugin_abi",
                version: None,
                status: CompatibilityStatus::NotProvided,
                binary_abi: true,
                notes: "No original ModelBox C++ ABI or plugin binary compatibility is provided.",
            },
        ],
    }
}
