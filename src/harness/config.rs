#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::harness::types::{ModelOverride, PermissionPolicy};

#[derive(Clone, Debug, Default)]
pub struct OpenCodeConfigInput {
    pub proxy_base_url: String,
    pub local_token: String,
    pub policy: PermissionPolicy,
    pub default_model: String,
    pub model_overrides: BTreeMap<String, ModelOverride>,
    pub mcp: BTreeMap<String, Value>,
}

pub fn harness_root(base_dir: &Path) -> PathBuf {
    base_dir.join("harness").join("opencode")
}

pub fn write_isolated_config(
    _base_dir: &Path,
    _input: &OpenCodeConfigInput,
) -> Result<PathBuf, String> {
    Err("opencode config generation not implemented yet (PLAN Lot 1B)".to_string())
}
