//! Model lists for the picker (D134). Each engine's list comes from the best source it has:
//! the engine's own cache, the models.dev catalogue (fetched by the daemon behind a switch),
//! or Forge's built-in list. Everything here is pure parsing; IO lives in the daemon.

use std::collections::BTreeMap;

use forge_core::UnixMs;
use forge_core::agent::{EffortLevel, ModelId};
use forge_core::engine::EngineKind;
use forge_core::ipc::{ModelInfo, ModelSource};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The public catalogue Forge reads when "Update model lists" is on.
pub const MODELS_DEV_URL: &str = "https://models.dev/api.json";
/// How often the catalogue is fetched at most.
pub const REFRESH_EVERY_MS: i64 = 24 * 60 * 60 * 1000;
/// The models.dev providers Forge keeps, by engine.
pub fn catalogue_provider(engine: EngineKind) -> Option<&'static str> {
    match engine {
        EngineKind::Claude | EngineKind::AnthropicApi => Some("anthropic"),
        _ => None,
    }
}

/// What Forge keeps of the catalogue: a few providers' current models.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptCatalogue {
    pub fetched_at_ms: UnixMs,
    /// Current models by models.dev provider id, newest first.
    pub providers: BTreeMap<String, Vec<ModelInfo>>,
}

impl KeptCatalogue {
    pub fn stale(&self, now_ms: UnixMs) -> bool {
        now_ms.saturating_sub(self.fetched_at_ms) >= REFRESH_EVERY_MS
    }
}

fn efforts(values: impl IntoIterator<Item = String>) -> Vec<EffortLevel> {
    values
        .into_iter()
        .filter_map(|value| EffortLevel::try_from(value).ok())
        .collect()
}

fn model(id: &str, name: &str) -> Option<ModelInfo> {
    Some(ModelInfo {
        id: ModelId::try_from(id.to_owned()).ok()?,
        name: name.to_owned(),
        efforts: Vec::new(),
        default_effort: None,
        released: None,
    })
}

/// Keep only the wanted providers' current models from the models.dev `api.json`. Retired
/// (`deprecated`) models are dropped; the rest are ordered newest first.
pub fn keep_from_models_dev(
    api_json: &[u8],
    providers: &[&str],
    fetched_at_ms: UnixMs,
) -> Result<KeptCatalogue, serde_json::Error> {
    let all: BTreeMap<String, Value> = serde_json::from_slice(api_json)?;
    let mut kept = KeptCatalogue {
        fetched_at_ms,
        providers: BTreeMap::new(),
    };
    for provider in providers {
        let Some(models) = all
            .get(*provider)
            .and_then(|entry| entry.get("models"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        let mut list: Vec<ModelInfo> = models
            .values()
            .filter(|entry| entry.get("status").and_then(Value::as_str) != Some("deprecated"))
            .filter_map(|entry| {
                let id = entry.get("id")?.as_str()?;
                let name = entry.get("name").and_then(Value::as_str).unwrap_or(id);
                let mut info = model(id, name)?;
                info.efforts = efforts(
                    entry
                        .get("reasoning_options")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|option| {
                            option.get("type").and_then(Value::as_str) == Some("effort")
                        })
                        .filter_map(|option| option.get("values")?.as_array().cloned())
                        .flatten()
                        .filter_map(|value| value.as_str().map(str::to_owned)),
                );
                info.released = entry
                    .get("release_date")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                Some(info)
            })
            .collect();
        list.sort_by(|a, b| b.released.cmp(&a.released).then(a.id.cmp(&b.id)));
        kept.providers.insert((*provider).to_owned(), list);
    }
    Ok(kept)
}

/// Codex's own `models_cache.json`: the models Codex lists, in its order, with each one's
/// effort levels and default.
pub fn codex_cache_models(cache_json: &[u8]) -> Result<Vec<ModelInfo>, serde_json::Error> {
    #[derive(Deserialize)]
    struct Cache {
        #[serde(default)]
        models: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        slug: String,
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        visibility: Option<String>,
        #[serde(default)]
        priority: Option<i64>,
        #[serde(default)]
        default_reasoning_level: Option<String>,
        #[serde(default)]
        supported_reasoning_levels: Vec<Level>,
    }
    #[derive(Deserialize)]
    struct Level {
        effort: String,
    }
    let cache: Cache = serde_json::from_slice(cache_json)?;
    let mut entries: Vec<Entry> = cache
        .models
        .into_iter()
        .filter(|entry| entry.visibility.as_deref().unwrap_or("list") == "list")
        .collect();
    entries.sort_by_key(|entry| entry.priority.unwrap_or(i64::MAX));
    Ok(entries
        .into_iter()
        .filter_map(|entry| {
            let name = entry.display_name.as_deref().unwrap_or(&entry.slug);
            let mut info = model(&entry.slug, name)?;
            info.efforts = efforts(
                entry
                    .supported_reasoning_levels
                    .into_iter()
                    .map(|level| level.effort),
            );
            info.default_effort = entry
                .default_reasoning_level
                .and_then(|level| EffortLevel::try_from(level).ok());
            Some(info)
        })
        .collect())
}

/// Forge's own list, used when no better source is available. Kept short and current.
pub fn builtin_models(engine: EngineKind) -> Vec<ModelInfo> {
    let rows: &[(&str, &str, &str)] = match engine {
        EngineKind::Claude | EngineKind::AnthropicApi => &[
            ("claude-fable-5-2", "Claude Fable 5.2", "2026-11-09"),
            ("claude-opus-5-5", "Claude Opus 5.5", "2026-09-22"),
            ("claude-sonnet-5-5", "Claude Sonnet 5.5", "2026-09-28"),
            ("claude-haiku-5-5", "Claude Haiku 5.5", "2026-10-07"),
        ],
        _ => &[],
    };
    rows.iter()
        .filter_map(|(id, name, released)| {
            let mut info = model(id, name)?;
            info.efforts = efforts(
                ["low", "medium", "high", "xhigh", "max"]
                    .into_iter()
                    .map(str::to_owned),
            );
            info.released = Some((*released).to_owned());
            Some(info)
        })
        .collect()
}

/// Fetch the models.dev catalogue. Sends nothing about the user: a plain GET with a generic
/// user agent. Call only while "Update model lists" is on.
pub async fn fetch_models_dev() -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("Forge")
        .build()
        .map_err(|err| err.to_string())?;
    let response = client
        .get(MODELS_DEV_URL)
        .send()
        .await
        .map_err(|err| err.to_string())?
        .error_for_status()
        .map_err(|err| err.to_string())?;
    let bytes = response.bytes().await.map_err(|err| err.to_string())?;
    Ok(bytes.to_vec())
}

#[derive(Debug, Default)]
pub struct Sources<'a> {
    /// The engine's own list, when it has one and it parsed.
    pub engine: Option<Vec<ModelInfo>>,
    pub catalogue: Option<&'a KeptCatalogue>,
}

/// Choose the engine's model list: its own list, then the catalogue, then Forge's list.
pub fn engine_models(
    engine: EngineKind,
    sources: Sources<'_>,
) -> (Vec<ModelInfo>, Option<ModelSource>) {
    if let Some(list) = sources.engine.filter(|list| !list.is_empty()) {
        return (list, Some(ModelSource::Engine));
    }
    if let (Some(catalogue), Some(provider)) = (sources.catalogue, catalogue_provider(engine))
        && let Some(list) = catalogue
            .providers
            .get(provider)
            .filter(|list| !list.is_empty())
    {
        return (
            list.clone(),
            Some(ModelSource::Catalogue {
                fetched_at_ms: catalogue.fetched_at_ms,
            }),
        );
    }
    let builtin = builtin_models(engine);
    if builtin.is_empty() {
        (builtin, None)
    } else {
        (builtin, Some(ModelSource::BuiltIn))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

    const MODELS_DEV: &str = r#"{
      "anthropic": {"id": "anthropic", "models": {
        "claude-opus-4-6": {"id": "claude-opus-4-6", "name": "Claude Opus 4.6", "release_date": "2026-02-04",
          "reasoning_options": [{"type": "effort", "values": ["low", "medium", "high", "max"]}]},
        "claude-opus-5-5": {"id": "claude-opus-5-5", "name": "Claude Opus 5.5", "release_date": "2026-09-22",
          "reasoning_options": [{"type": "toggle"}, {"type": "effort", "values": ["low", "medium", "high", "xhigh", "max"]}]},
        "claude-opus-4-5": {"id": "claude-opus-4-5", "name": "Claude Opus 4.5", "release_date": "2025-11-24", "status": "deprecated"}
      }},
      "someone-else": {"id": "someone-else", "models": {"x": {"id": "x", "name": "X"}}}
    }"#;

    const CODEX_CACHE: &str = r#"{"fetched_at": "2026-12-03", "models": [
      {"slug": "gpt-hidden", "display_name": "Hidden", "visibility": "hide", "priority": 1},
      {"slug": "gpt-5.6-luna", "display_name": "GPT-5.6-Luna", "visibility": "list", "priority": 4,
       "default_reasoning_level": "medium",
       "supported_reasoning_levels": [{"effort": "low"}, {"effort": "medium"}, {"effort": "max"}]},
      {"slug": "gpt-6-luna", "display_name": "GPT-6-Luna", "visibility": "list", "priority": 2}
    ]}"#;

    fn ids(list: &[ModelInfo]) -> Vec<&str> {
        list.iter().map(|model| model.id.as_str()).collect()
    }

    #[test]
    fn models_dev_keeps_current_models_newest_first_with_their_efforts() {
        let kept = keep_from_models_dev(MODELS_DEV.as_bytes(), &["anthropic"], 7).expect("parse");
        assert_eq!(kept.fetched_at_ms, 7);
        assert_eq!(kept.providers.len(), 1, "only the wanted provider is kept");
        let anthropic = &kept.providers["anthropic"];
        assert_eq!(ids(anthropic), ["claude-opus-5-5", "claude-opus-4-6"]);
        assert_eq!(anthropic[0].name, "Claude Opus 5.5");
        let opus_46: Vec<&str> = anthropic[1]
            .efforts
            .iter()
            .map(EffortLevel::as_str)
            .collect();
        assert_eq!(
            opus_46,
            ["low", "medium", "high", "max"],
            "per-model efforts"
        );
    }

    #[test]
    fn codex_cache_lists_visible_models_in_codex_order() {
        let models = codex_cache_models(CODEX_CACHE.as_bytes()).expect("parse");
        assert_eq!(ids(&models), ["gpt-6-luna", "gpt-5.6-luna"]);
        assert_eq!(models[1].name, "GPT-5.6-Luna");
        assert_eq!(models[1].efforts.len(), 3);
        assert_eq!(
            models[1].default_effort.as_ref().map(EffortLevel::as_str),
            Some("medium")
        );
    }

    #[test]
    fn engine_list_beats_catalogue_beats_builtin() {
        let kept = keep_from_models_dev(MODELS_DEV.as_bytes(), &["anthropic"], 9).expect("parse");
        let (list, source) = engine_models(
            EngineKind::Claude,
            Sources {
                engine: None,
                catalogue: Some(&kept),
            },
        );
        assert_eq!(source, Some(ModelSource::Catalogue { fetched_at_ms: 9 }));
        assert_eq!(list[0].id.as_str(), "claude-opus-5-5");

        let (list, source) = engine_models(EngineKind::Claude, Sources::default());
        assert_eq!(source, Some(ModelSource::BuiltIn));
        assert!(ids(&list).contains(&"claude-opus-5-5"));

        let codex = codex_cache_models(CODEX_CACHE.as_bytes()).expect("parse");
        let (list, source) = engine_models(
            EngineKind::Codex,
            Sources {
                engine: Some(codex),
                catalogue: Some(&kept),
            },
        );
        assert_eq!(source, Some(ModelSource::Engine));
        assert_eq!(list.len(), 2);

        let (list, source) = engine_models(EngineKind::Opencode, Sources::default());
        assert!(list.is_empty());
        assert_eq!(source, None);
    }

    #[test]
    fn catalogue_goes_stale_after_a_day() {
        let kept = KeptCatalogue {
            fetched_at_ms: 1_000,
            providers: BTreeMap::new(),
        };
        assert!(!kept.stale(1_000 + REFRESH_EVERY_MS - 1));
        assert!(kept.stale(1_000 + REFRESH_EVERY_MS));
    }
}
