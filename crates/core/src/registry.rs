use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::model::{Server, Transport};

pub const OFFICIAL_REGISTRY: &str = "https://registry.modelcontextprotocol.io";

#[derive(Clone)]
pub struct RegistryClient {
    http: reqwest::Client,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryEntry {
    pub name: String,
    pub description: String,
    pub version: String,
    pub draft: Server,
}

impl Default for RegistryClient {
    fn default() -> Self {
        Self {
            http: reqwest::Client::new(),
        }
    }
}

impl RegistryClient {
    pub async fn search(
        &self,
        base_url: &str,
        query: &str,
        limit: u32,
    ) -> Result<Vec<RegistryEntry>> {
        let base = base_url.trim_end_matches('/');
        let mut url = reqwest::Url::parse(&format!("{base}/v0.1/servers"))?;
        url.query_pairs_mut()
            .append_pair("search", query)
            .append_pair("limit", &limit.clamp(1, 100).to_string());
        let response = self
            .http
            .get(url)
            .send()
            .await
            .context("Unable to reach MCP registry")?
            .error_for_status()
            .context("Registry returned an error")?;
        let body: serde_json::Value = response.json().await?;
        let entries = body
            .get("servers")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut output = vec![];
        for wrapper in entries {
            let value = wrapper.get("server").cloned().unwrap_or(wrapper);
            if let Some(entry) = registry_draft(&value)? {
                output.push(entry);
            }
        }
        Ok(output)
    }
}

pub fn registry_draft(value: &serde_json::Value) -> Result<Option<RegistryEntry>> {
    let name = value
        .get("name")
        .and_then(|v| v.as_str())
        .context("Registry entry has no name")?;
    let description = value
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned();
    let version = value
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("latest")
        .to_owned();
    let short_name = name
        .rsplit('/')
        .next()
        .unwrap_or(name)
        .replace(['.', '_'], "-");
    if let Some(remote) = value
        .get("remotes")
        .and_then(|v| v.as_array())
        .and_then(|items| {
            items
                .iter()
                .find(|item| item.get("type").and_then(|v| v.as_str()) == Some("streamable-http"))
        })
    {
        let url = remote
            .get("url")
            .and_then(|v| v.as_str())
            .context("Registry remote has no URL")?;
        let mut draft = Server::new(
            short_name,
            Transport::StreamableHttp {
                url: url.into(),
                headers: BTreeMap::new(),
            },
        );
        draft.description = description;
        return Ok(Some(RegistryEntry {
            name: name.into(),
            description: draft.description.clone(),
            version,
            draft,
        }));
    }
    let Some(package) = value
        .get("packages")
        .and_then(|v| v.as_array())
        .and_then(|items| items.first())
    else {
        return Ok(None);
    };
    let registry_type = package
        .get("registryType")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let identifier = package
        .get("identifier")
        .and_then(|v| v.as_str())
        .context("Registry package has no identifier")?;
    let package_version = package
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or(&version);
    let (command, mut args) = match registry_type {
        "npm" => (
            "npx",
            vec!["-y".into(), format!("{identifier}@{package_version}")],
        ),
        "pypi" => ("uvx", vec![format!("{identifier}=={package_version}")]),
        "nuget" => ("dnx", vec![format!("{identifier}@{package_version}")]),
        _ => return Ok(None),
    };
    if let Some(package_arguments) = package.get("packageArguments").and_then(|v| v.as_array()) {
        args.extend(package_arguments.iter().filter_map(argument_text));
    }
    let mut env = BTreeMap::new();
    if let Some(variables) = package
        .get("environmentVariables")
        .and_then(|v| v.as_array())
    {
        for variable in variables {
            if let Some(name) = variable.get("name").and_then(|v| v.as_str()) {
                env.insert(
                    name.into(),
                    variable
                        .get("default")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .into(),
                );
            }
        }
    }
    let mut draft = Server::new(
        short_name,
        Transport::Stdio {
            command: command.into(),
            args,
            cwd: None,
            env,
        },
    );
    draft.description = description;
    Ok(Some(RegistryEntry {
        name: name.into(),
        description: draft.description.clone(),
        version,
        draft,
    }))
}

fn argument_text(argument: &serde_json::Value) -> Option<String> {
    argument
        .get("value")
        .and_then(|v| v.as_str())
        .map(Into::into)
        .or_else(|| {
            argument
                .get("name")
                .and_then(|v| v.as_str())
                .map(Into::into)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_unsaved_npm_draft() {
        let entry = registry_draft(&serde_json::json!({
            "name":"io.example/jellyfish", "description":"Review me", "version":"1.2.0",
            "packages":[{"registryType":"npm","identifier":"@example/jellyfish","version":"1.2.0","environmentVariables":[{"name":"TOKEN","isSecret":true}]}]
        })).unwrap().unwrap();
        assert_eq!(entry.draft.name, "jellyfish");
        assert!(entry.draft.env().unwrap().contains_key("TOKEN"));
    }
}
