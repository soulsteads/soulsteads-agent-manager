use anyhow::{Result, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;
use url::{Host, Url};

#[derive(Clone, Copy, Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Database {
    Postgres,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub(super) database: Database,
    database_url: String,
    api_key: String,
    llm_provider: String,
    llm_model: Option<String>,
    llm_url: Option<String>,
    llm_api_key: Option<String>,
    embeddings_provider: String,
    embeddings_model: Option<String>,
    embeddings_url: Option<String>,
    embeddings_api_key: Option<String>,
}

fn value(s: &str) -> bool {
    !s.is_empty() && s.len() <= 4096 && s.trim() == s && !s.chars().any(char::is_control)
}

fn provider_url(s: &str) -> bool {
    Url::parse(s).is_ok_and(|url| {
        let Some(host) = url.host() else { return false };
        let loopback = match host {
            Host::Domain(n) => n == "localhost",
            Host::Ipv4(ip) => ip.is_loopback(),
            Host::Ipv6(ip) => ip.is_loopback(),
        };
        (url.scheme() == "https" || url.scheme() == "http" && loopback)
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

fn postgres_url(s: &str) -> bool {
    Url::parse(s).is_ok_and(|url| {
        let Some(host) = url.host_str() else {
            return false;
        };
        let local = matches!(host, "127.0.0.1" | "[::1]");
        matches!(url.scheme(), "postgres" | "postgresql")
            && !url.username().is_empty()
            && url.password().is_some_and(|password| !password.is_empty())
            && url.path().len() > 1
            && url.fragment().is_none()
            && (url.query() == Some("sslmode=verify-full")
                || local && matches!(url.query(), None | Some("sslmode=disable")))
    })
}

impl Settings {
    pub(super) fn parse(text: &str) -> Result<Self> {
        // TOML errors can embed the source line, including secrets. Don't forward them.
        let s: Self = toml::from_str(text).map_err(|_| {
            anyhow::anyhow!(
                "invalid Hindsight settings TOML; database must use dedicated PostgreSQL"
            )
        })?;
        ensure!(
            s.api_key.len() >= 16 && value(&s.api_key),
            "configure a Hindsight API access key of at least 16 characters"
        );
        ensure!(
            value(&s.database_url) && postgres_url(&s.database_url),
            "use a password-authenticated dedicated PostgreSQL URL; non-loopback requires sslmode=verify-full"
        );
        for item in [
            &s.llm_model,
            &s.llm_api_key,
            &s.embeddings_model,
            &s.embeddings_api_key,
        ]
        .into_iter()
        .flatten()
        {
            ensure!(value(item), "invalid Hindsight model or credential value");
        }
        for item in [&s.llm_url, &s.embeddings_url].into_iter().flatten() {
            ensure!(
                value(item) && provider_url(item),
                "use a loopback HTTP or HTTPS model endpoint without credentials or query parameters"
            );
        }
        match s.llm_provider.as_str() {
            "none" => ensure!(
                s.llm_model.is_none() && s.llm_url.is_none() && s.llm_api_key.is_none(),
                "the none LLM provider takes no model, endpoint, or key"
            ),
            "ollama" | "lmstudio" => ensure!(
                s.llm_model.is_some() && s.llm_url.is_some(),
                "configure a local model and endpoint"
            ),
            "openai" | "openai-responses" | "anthropic" | "groq" => ensure!(
                s.llm_model.is_some() && s.llm_api_key.is_some(),
                "configure an LLM model and key"
            ),
            _ => anyhow::bail!("unsupported Hindsight LLM provider"),
        }
        match s.embeddings_provider.as_str() {
            "tei" => ensure!(
                s.embeddings_url.is_some()
                    && s.embeddings_model.is_none()
                    && s.embeddings_api_key.is_none(),
                "configure a TEI endpoint without a separate model or key"
            ),
            "openai" => ensure!(
                s.embeddings_model.is_some() && s.embeddings_api_key.is_some(),
                "configure an embedding model and key"
            ),
            _ => anyhow::bail!("unsupported Hindsight embeddings provider"),
        }
        Ok(s)
    }

    pub(super) fn environment(&self) -> BTreeMap<&'static str, &str> {
        [
            (
                "HINDSIGHT_API_DATABASE_URL",
                Some(self.database_url.as_str()),
            ),
            (
                "HINDSIGHT_API_TENANT_EXTENSION",
                Some("hindsight_api.extensions.builtin.tenant:ApiKeyTenantExtension"),
            ),
            ("HINDSIGHT_API_TENANT_API_KEY", Some(self.api_key.as_str())),
            (
                "HINDSIGHT_API_LLM_PROVIDER",
                Some(self.llm_provider.as_str()),
            ),
            ("HINDSIGHT_API_LLM_MODEL", self.llm_model.as_deref()),
            ("HINDSIGHT_API_LLM_BASE_URL", self.llm_url.as_deref()),
            ("HINDSIGHT_API_LLM_API_KEY", self.llm_api_key.as_deref()),
            (
                "HINDSIGHT_API_EMBEDDINGS_PROVIDER",
                Some(self.embeddings_provider.as_str()),
            ),
            (
                "HINDSIGHT_API_EMBEDDINGS_TEI_URL",
                (self.embeddings_provider == "tei")
                    .then_some(self.embeddings_url.as_deref())
                    .flatten(),
            ),
            (
                "HINDSIGHT_API_EMBEDDINGS_OPENAI_BASE_URL",
                (self.embeddings_provider == "openai")
                    .then_some(self.embeddings_url.as_deref())
                    .flatten(),
            ),
            (
                "HINDSIGHT_API_EMBEDDINGS_OPENAI_MODEL",
                self.embeddings_model.as_deref(),
            ),
            (
                "HINDSIGHT_API_EMBEDDINGS_OPENAI_API_KEY",
                self.embeddings_api_key.as_deref(),
            ),
            ("HINDSIGHT_API_RERANKER_PROVIDER", Some("rrf")),
            ("HINDSIGHT_API_KB_EMBEDDINGS_PROVIDER", Some("text")),
            ("HINDSIGHT_API_WORKER_ID", Some("soulsteads-hindsight")),
            ("HINDSIGHT_API_MCP_ENABLED", Some("false")),
        ]
        .into_iter()
        .filter_map(|(key, val)| val.map(|val| (key, val)))
        .collect()
    }
}
