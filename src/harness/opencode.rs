#![allow(dead_code)]

use tokio::sync::mpsc::UnboundedSender;

use crate::harness::types::{
    AgentEvent, AgentMessage, AgentSessionSummary, FileDiff, HarnessClient, HarnessFuture,
    PermissionDecision, PromptRequest,
};

#[derive(Clone, Debug)]
pub struct OpenCodeClient {
    base_url: String,
    client: reqwest::Client,
}

impl OpenCodeClient {
    pub fn new(base_url: impl Into<String>, client: reqwest::Client) -> Self {
        Self {
            base_url: base_url.into(),
            client,
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.client
    }
}

fn not_implemented<T>() -> Result<T, String> {
    Err("opencode client not implemented yet (PLAN Lot 1C)".to_string())
}

impl HarnessClient for OpenCodeClient {
    fn health(&self) -> HarnessFuture<'_, String> {
        Box::pin(async { not_implemented() })
    }

    fn list_sessions(&self) -> HarnessFuture<'_, Vec<AgentSessionSummary>> {
        Box::pin(async { not_implemented() })
    }

    fn create_session(&self, _title: Option<&str>) -> HarnessFuture<'_, AgentSessionSummary> {
        Box::pin(async { not_implemented() })
    }

    fn get_messages<'a>(&'a self, _session_id: &'a str) -> HarnessFuture<'a, Vec<AgentMessage>> {
        Box::pin(async { not_implemented() })
    }

    fn send_prompt<'a>(
        &'a self,
        _session_id: &'a str,
        _req: PromptRequest,
    ) -> HarnessFuture<'a, ()> {
        Box::pin(async { not_implemented() })
    }

    fn abort<'a>(&'a self, _session_id: &'a str) -> HarnessFuture<'a, ()> {
        Box::pin(async { not_implemented() })
    }

    fn revert<'a>(
        &'a self,
        _session_id: &'a str,
        _message_id: &'a str,
    ) -> HarnessFuture<'a, AgentSessionSummary> {
        Box::pin(async { not_implemented() })
    }

    fn fork<'a>(
        &'a self,
        _session_id: &'a str,
        _message_id: Option<&'a str>,
    ) -> HarnessFuture<'a, AgentSessionSummary> {
        Box::pin(async { not_implemented() })
    }

    fn delete_session<'a>(&'a self, _session_id: &'a str) -> HarnessFuture<'a, ()> {
        Box::pin(async { not_implemented() })
    }

    fn get_diff<'a>(
        &'a self,
        _session_id: &'a str,
        _message_id: Option<&'a str>,
    ) -> HarnessFuture<'a, Vec<FileDiff>> {
        Box::pin(async { not_implemented() })
    }

    fn reply_permission<'a>(
        &'a self,
        _request_id: &'a str,
        _decision: PermissionDecision,
        _message: Option<&'a str>,
    ) -> HarnessFuture<'a, ()> {
        Box::pin(async { not_implemented() })
    }

    fn reply_question<'a>(
        &'a self,
        _request_id: &'a str,
        _answers: Vec<Vec<String>>,
    ) -> HarnessFuture<'a, ()> {
        Box::pin(async { not_implemented() })
    }

    fn reject_question<'a>(&'a self, _request_id: &'a str) -> HarnessFuture<'a, ()> {
        Box::pin(async { not_implemented() })
    }

    fn subscribe_events(&self, _tx: UnboundedSender<AgentEvent>) -> HarnessFuture<'_, ()> {
        Box::pin(async { not_implemented() })
    }
}
