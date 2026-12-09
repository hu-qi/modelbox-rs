use std::fmt;

#[derive(Debug)]
pub enum FlowError {
    InvalidGraph(String),
    UnknownUnit(String),
    Execution(String),
    NodeExecution {
        node_id: String,
        message: String,
    },
    /// Streaming session lifecycle, bounded-queue backpressure and timeout
    /// failures. Never used for graph validation or FlowUnit execution errors.
    Stream(String),
    Io(std::io::Error),
    Json(serde_json::Error),
}

impl FlowError {
    pub fn node_id(&self) -> Option<&str> {
        match self {
            Self::NodeExecution { node_id, .. } => Some(node_id),
            _ => None,
        }
    }
}

impl fmt::Display for FlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGraph(message) => write!(f, "invalid graph: {message}"),
            Self::UnknownUnit(message) => write!(f, "unknown flow unit: {message}"),
            Self::Execution(message) => write!(f, "execution error: {message}"),
            Self::NodeExecution { node_id, message } => {
                write!(f, "execution error at node {node_id}: {message}")
            }
            Self::Stream(message) => write!(f, "stream error: {message}"),
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::Json(error) => write!(f, "JSON error: {error}"),
        }
    }
}

impl std::error::Error for FlowError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for FlowError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for FlowError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}
