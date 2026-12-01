//! Command error type. Serialises as `{ "kind": "<camelCase>", "message": "..." }`; its TypeScript
//! (`CmdError` in src/lib/bindings) is generated from it.

use serde::Serialize;
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, thiserror::Error, TS)]
#[serde(tag = "kind", content = "message", rename_all = "camelCase")]
pub enum CmdError {
    #[error("{0}")]
    LaragonRunning(String),
    #[error("{0}")]
    PortInUse(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Manifest(String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Win32(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Busy(String),
    #[error("{0}")]
    Cancelled(String),
}

pub type CmdResult<T> = Result<T, CmdError>;

impl From<std::io::Error> for CmdError {
    fn from(e: std::io::Error) -> Self {
        CmdError::Io(e.to_string())
    }
}

impl From<serde_json::Error> for CmdError {
    fn from(e: serde_json::Error) -> Self {
        CmdError::Io(e.to_string())
    }
}

impl CmdError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        CmdError::Invalid(msg.into())
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        CmdError::NotFound(msg.into())
    }
    pub fn win32(msg: impl Into<String>) -> Self {
        CmdError::Win32(msg.into())
    }

    /// Same kind, with `suffix` appended to the message.
    pub fn with_suffix(self, suffix: &str) -> Self {
        use CmdError::*;
        match self {
            LaragonRunning(m) => LaragonRunning(m + suffix),
            PortInUse(m) => PortInUse(m + suffix),
            NotFound(m) => NotFound(m + suffix),
            Manifest(m) => Manifest(m + suffix),
            Io(m) => Io(m + suffix),
            Win32(m) => Win32(m + suffix),
            Invalid(m) => Invalid(m + suffix),
            Busy(m) => Busy(m + suffix),
            Cancelled(m) => Cancelled(m + suffix),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialises_as_kind_and_message() {
        let v =
            serde_json::to_value(CmdError::LaragonRunning("Laragon is running".into())).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "kind": "laragonRunning", "message": "Laragon is running" })
        );
        let v = serde_json::to_value(CmdError::PortInUse("x".into())).unwrap();
        assert_eq!(v["kind"], "portInUse");
        let v = serde_json::to_value(CmdError::Cancelled("no".into())).unwrap();
        assert_eq!(v["kind"], "cancelled");
    }
}
