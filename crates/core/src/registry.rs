use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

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

/// Largest registry response read into memory.
const MAX_RESPONSE_BYTES: usize = 10 * 1024 * 1024;

impl Default for RegistryClient {
    fn default() -> Self {
        Self {
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(30))
                .build()
                .expect("HTTP client"),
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
        let mut response = self
            .http
            .get(url)
            .send()
            .await
            .context("Unable to reach MCP registry")?
            .error_for_status()
            .context("Registry returned an error")?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .context("Unable to read registry response")?
        {
            if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
                anyhow::bail!("Registry response is larger than 10 MB");
            }
            bytes.extend_from_slice(&chunk);
        }
        let body: serde_json::Value =
            serde_json::from_slice(&bytes).context("Registry returned invalid JSON")?;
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
        let (headers, secret_fields) = variables(remote.get("headers"), "header");
        let mut draft = Server::new(
            short_name,
            Transport::StreamableHttp {
                url: url.into(),
                headers,
            },
        );
        draft.secret_fields = secret_fields;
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
    let (env, secret_fields) = variables(package.get("environmentVariables"), "env");
    let mut draft = Server::new(
        short_name,
        Transport::Stdio {
            command: command.into(),
            args,
            cwd: None,
            env,
        },
    );
    draft.secret_fields = secret_fields;
    draft.description = description;
    Ok(Some(RegistryEntry {
        name: name.into(),
        description: draft.description.clone(),
        version,
        draft,
    }))
}

/// Reads registry `environmentVariables` or remote `headers` into values with
/// their defaults, plus the secret fields (`env:NAME` / `header:NAME`) for
/// those marked `isSecret` or named like credentials, so the values the user
/// enters are kept in the OS credential store.
fn variables(
    list: Option<&serde_json::Value>,
    kind: &str,
) -> (BTreeMap<String, String>, BTreeSet<String>) {
    let mut values = BTreeMap::new();
    let mut secret = BTreeSet::new();
    for variable in list.and_then(|v| v.as_array()).into_iter().flatten() {
        let Some(name) = variable.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let default = variable
            .get("default")
            .or_else(|| variable.get("value"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        values.insert(name.to_owned(), default.to_owned());
        if variable.get("isSecret").and_then(|v| v.as_bool()) == Some(true)
            || crate::import::looks_like_secret(name)
        {
            secret.insert(format!("{kind}:{name}"));
        }
    }
    (values, secret)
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
            "name":"io.example/notes", "description":"Review me", "version":"1.2.0",
            "packages":[{"registryType":"npm","identifier":"@example/notes","version":"1.2.0","environmentVariables":[{"name":"TOKEN","isSecret":true}]}]
        })).unwrap().unwrap();
        assert_eq!(entry.draft.name, "notes");
        assert!(entry.draft.env().unwrap().contains_key("TOKEN"));
        assert!(entry.draft.secret_fields.contains("env:TOKEN"));
    }

    #[test]
    fn marks_secret_variables_and_remote_headers() {
        let entry = registry_draft(&serde_json::json!({
            "name": "io.example/weather", "version": "1.0.0",
            "packages": [{"registryType": "pypi", "identifier": "weather", "environmentVariables": [
                {"name": "REGION", "default": "eu"},
                {"name": "OPAQUE", "isSecret": true},
                {"name": "WEATHER_API_KEY"}
            ]}]
        }))
        .unwrap()
        .unwrap();
        assert_eq!(entry.draft.env().unwrap()["REGION"], "eu");
        assert_eq!(
            entry.draft.secret_fields,
            ["env:OPAQUE", "env:WEATHER_API_KEY"]
                .map(String::from)
                .into()
        );

        let remote = registry_draft(&serde_json::json!({
            "name": "io.example/remote",
            "remotes": [{"type": "streamable-http", "url": "https://r.test/mcp",
                "headers": [{"name": "X-Tenant", "isSecret": true}]}]
        }))
        .unwrap()
        .unwrap();
        assert!(remote.draft.headers().unwrap().contains_key("X-Tenant"));
        assert!(remote.draft.secret_fields.contains("header:X-Tenant"));
    }
}
