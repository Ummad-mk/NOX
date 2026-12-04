//! Adapter protocol types (JSON-RPC 2.0 over stdin/stdout, spec 2.10).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const ADAPTER_PROTOCOL_VERSION: &str = "1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: serde_json::Value,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JsonRpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: serde_json::Value,
    #[serde(default)]
    pub result: Option<serde_json::Value>,
    #[serde(default)]
    pub error: Option<JsonRpcError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(default)]
    pub data: Option<serde_json::Value>,
}

/// `initialize` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InitializeParams {
    pub protocol_version: String,
    pub nox_version: String,
}

/// `initialize` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InitializeResult {
    pub protocol_version: String,
    pub name: String,
    pub version: String,
    pub capabilities: AdapterCapabilities,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AdapterCapabilities {
    pub cancel: bool,
    pub streaming_progress: bool,
    pub models: Vec<String>,
    pub edit_formats: Vec<String>,
}

/// `run_task` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunTaskParams {
    pub task_id: String,
    pub attempt: u32,
    pub candidate: u32,
    pub workdir: String,
    pub prompt: String,
    pub model: TaskModel,
    pub edit_format: String,
    pub allowed_write_globs: Vec<String>,
    pub timeout_s: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TaskModel {
    pub id: String,
    pub endpoint: String,
    pub api_key_env: String,
}

/// `run_task` result; adapter's own claim, never trusted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunTaskResult {
    pub status: String,
    pub summary: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

/// Adapter `progress` notification params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProgressParams {
    pub task_id: String,
    pub attempt: u32,
    pub candidate: u32,
    pub message: String,
}

/// `cancel` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CancelParams {
    pub task_id: String,
    pub attempt: u32,
    pub candidate: u32,
}

/// Adapter JSON-RPC error codes (spec 2.10).
pub mod error_codes {
    pub const MODEL_UNREACHABLE: i64 = -32001;
    pub const RATE_LIMITED: i64 = -32002;
    pub const WORKDIR_INVALID: i64 = -32003;
    pub const UNSUPPORTED_EDIT_FORMAT: i64 = -32004;
    pub const INTERNAL_ADAPTER_ERROR: i64 = -32005;
}
