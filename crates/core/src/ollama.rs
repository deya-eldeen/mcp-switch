use std::time::Duration;

use anyhow::{Context, Result, bail};
use rmcp::model::Tool;
use serde::{Deserialize, Serialize};

use crate::tester::validate_arguments;

#[derive(Clone)]
pub struct OllamaClient {
    http: reqwest::Client,
    endpoint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedCall {
    pub model: String,
    pub tool_name: String,
    pub arguments: serde_json::Value,
    pub valid: bool,
    pub message: String,
}

impl OllamaClient {
    pub fn new(endpoint: &str) -> Result<Self> {
        let endpoint = endpoint.trim_end_matches('/').to_owned();
        let url = reqwest::Url::parse(&endpoint).context("Invalid Ollama endpoint")?;
        if !matches!(url.scheme(), "http" | "https") {
            bail!("Ollama endpoint must use HTTP or HTTPS");
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .build()?;
        Ok(Self { http, endpoint })
    }

    pub async fn models(&self) -> Result<Vec<String>> {
        let response: serde_json::Value = self
            .http
            .get(format!("{}/api/tags", self.endpoint))
            .send()
            .await
            .context("Unable to reach Ollama")?
            .error_for_status()
            .context("Ollama model listing failed")?
            .json()
            .await?;
        Ok(response
            .get("models")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|model| model.get("name").and_then(|v| v.as_str()).map(Into::into))
            .collect())
    }

    pub async fn propose(&self, model: &str, prompt: &str, tools: &[Tool]) -> Result<ProposedCall> {
        if tools.is_empty() {
            bail!("Select at least one MCP tool");
        }
        let declarations: Vec<_> = tools.iter().map(ollama_tool).collect();
        let body = serde_json::json!({
            "model": model, "stream": false,
            "messages": [{"role":"user","content":prompt}],
            "tools": declarations,
        });
        let response: serde_json::Value = self
            .http
            .post(format!("{}/api/chat", self.endpoint))
            .json(&body)
            .send()
            .await?
            .error_for_status()
            .context("Ollama chat request failed")?
            .json()
            .await?;
        let message = response
            .get("message")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let calls = message
            .get("tool_calls")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if calls.len() != 1 {
            bail!(
                "Model did not produce exactly one tool call. Try a more explicit prompt or a tool-capable model; no tool was executed."
            );
        }
        let function = calls[0]
            .get("function")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let tool_name = function
            .get("name")
            .and_then(|v| v.as_str())
            .context("Model returned a tool call without a name")?
            .to_owned();
        let arguments = function
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let tool = tools
            .iter()
            .find(|tool| tool.name == tool_name)
            .context("Model selected a tool that was not presented to it")?;
        validate_arguments(tool, &arguments)?;
        Ok(ProposedCall {
            model: model.into(),
            tool_name,
            arguments,
            valid: true,
            message: message
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .into(),
        })
    }

    pub async fn follow_up(
        &self,
        proposal: &ProposedCall,
        prompt: &str,
        result: &serde_json::Value,
    ) -> Result<String> {
        let body = serde_json::json!({
            "model": proposal.model, "stream": false,
            "messages": [
                {"role":"user","content":prompt},
                {"role":"assistant","content":proposal.message,"tool_calls":[{"function":{"name":proposal.tool_name,"arguments":proposal.arguments}}]},
                {"role":"tool","content":serde_json::to_string(result)?}
            ]
        });
        let response: serde_json::Value = self
            .http
            .post(format!("{}/api/chat", self.endpoint))
            .json(&body)
            .send()
            .await?
            .error_for_status()
            .context("Ollama follow-up failed")?
            .json()
            .await?;
        response
            .pointer("/message/content")
            .and_then(|v| v.as_str())
            .map(Into::into)
            .context("Ollama returned no follow-up message")
    }
}

fn ollama_tool(tool: &Tool) -> serde_json::Value {
    serde_json::json!({
        "type":"function",
        "function":{
            "name":tool.name,
            "description":tool.description,
            "parameters":serde_json::Value::Object(tool.input_schema.as_ref().clone())
        }
    })
}
