#![allow(dead_code)]

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct SpawnOptions {
    pub binary_override: Option<PathBuf>,
    pub workspace: PathBuf,
    pub config_root: PathBuf,
}

#[derive(Debug)]
pub struct HarnessProcess {
    base_url: String,
    version: String,
}

pub fn detect_binary(_override_path: Option<&Path>) -> Result<(PathBuf, String), String> {
    Err("opencode process detection not implemented yet (PLAN Lot 1B)".to_string())
}

impl HarnessProcess {
    pub async fn spawn(_options: SpawnOptions) -> Result<Self, String> {
        Err("opencode process manager not implemented yet (PLAN Lot 1B)".to_string())
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn logs(&self) -> Vec<String> {
        Vec::new()
    }

    pub fn stop(&mut self) {}
}
