#![allow(dead_code)]

use tokio::sync::mpsc::UnboundedSender;

pub use crate::harness::types::{ProxyConfig, ProxyHandle, ProxyUsageEvent};

pub async fn spawn(
    _config: ProxyConfig,
    _usage_tx: UnboundedSender<ProxyUsageEvent>,
) -> Result<ProxyHandle, String> {
    Err("proxy not implemented yet (PLAN Lot 1A)".to_string())
}
