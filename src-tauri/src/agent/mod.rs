//! Read-only access for AI agents. `pilotlight.exe mcp` ([`mcp`]) is an MCP server an agent starts
//! over stdio. It holds no state: each tool call goes to the running Pilotlight ([`server`]), which
//! answers from the same code the UI uses ([`tools`]).
//!
//! Off unless `prefs.agent_access` is on. While it is, Pilotlight listens on 127.0.0.1 on a port
//! Windows picks, and writes that port with a new random token to `{home}\agent.json`. The two
//! speak one line of JSON each way rather than HTTP, so a web page can't talk to it.

pub mod mcp;
pub mod server;
pub mod tools;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where the running Pilotlight listens (`{home}\agent.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
}

pub fn endpoint_file(home: &Path) -> PathBuf {
    home.join("agent.json")
}

/// One tool call, from `pilotlight.exe mcp` to the app.
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub token: String,
    pub tool: String,
    #[serde(default)]
    pub args: Value,
    /// The agent's name, for Pilotlight's log.
    #[serde(default)]
    pub client: String,
}

/// The app's answer: the tool's text, or why there is none.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reply {
    Ok(String),
    Error(String),
}
