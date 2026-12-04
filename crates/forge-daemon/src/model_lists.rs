//! Per-engine model lists for the picker (D134): the engine's own list, the kept models.dev
//! catalogue, or Forge's built-in list. The catalogue is fetched at most once a day while the
//! "Update model lists" switch is on.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use forge_core::engine::EngineKind;
use forge_core::ipc::EngineInfo;
use forge_core::now_ms;
use forge_engines::catalogue::{
    KeptCatalogue, Sources, catalogue_provider, codex_cache_models, engine_models,
    fetch_models_dev, keep_from_models_dev,
};
use forge_paths::DataDir;
use forge_store::Store;

use crate::hub::blocking;

/// The store key of the "Update model lists" switch. Missing or anything but "off" is on.
pub const SWITCH_KEY: &str = "models.update";
/// How often the background task looks whether the catalogue is due.
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

pub fn kept_path(data: &DataDir) -> PathBuf {
    data.root().join("model-catalogue.json")
}

/// Read the kept catalogue; a missing or unreadable file is "none yet".
pub async fn read_kept(data: &DataDir) -> Option<KeptCatalogue> {
    let bytes = tokio::fs::read(kept_path(data)).await.ok()?;
    serde_json::from_slice(&bytes).ok()
}

async fn read_codex(cache: Option<PathBuf>) -> Option<Vec<forge_core::ipc::ModelInfo>> {
    let bytes = tokio::fs::read(cache?).await.ok()?;
    codex_cache_models(&bytes).ok()
}

/// Fill every engine row's model list from its best source.
pub async fn fill(infos: &mut [EngineInfo], data: &DataDir, codex_cache: Option<PathBuf>) {
    let kept = read_kept(data).await;
    let codex = read_codex(codex_cache).await;
    for info in infos {
        let engine = match info.kind {
            EngineKind::Codex => codex.clone(),
            _ => None,
        };
        let (models, source) = engine_models(
            info.kind,
            Sources {
                engine,
                catalogue: kept.as_ref(),
            },
        );
        info.models = models;
        info.models_source = source;
    }
}

pub async fn switch_on(store: &Arc<dyn Store>) -> bool {
    !matches!(
        blocking(store, |store| store.kv_get(SWITCH_KEY)).await,
        Ok(Some(value)) if value == "off"
    )
}

/// Store the switch: "on" or "off".
pub async fn set_switch(store: &Arc<dyn Store>, on: bool) -> Result<(), forge_store::StoreError> {
    let value = if on { "on" } else { "off" };
    blocking(store, move |store| store.kv_set(SWITCH_KEY, value)).await
}

/// Keep a freshly fetched catalogue: only the needed providers, written atomically.
pub async fn keep(data: &DataDir, api_json: &[u8]) -> Result<KeptCatalogue, String> {
    let providers: Vec<&str> = [EngineKind::Claude]
        .into_iter()
        .filter_map(catalogue_provider)
        .collect();
    let kept =
        keep_from_models_dev(api_json, &providers, now_ms()).map_err(|err| err.to_string())?;
    let bytes = serde_json::to_vec_pretty(&kept).map_err(|err| err.to_string())?;
    write_atomic(&kept_path(data), &bytes)
        .await
        .map_err(|err| err.to_string())?;
    Ok(kept)
}

async fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    tokio::fs::write(&tmp, bytes).await?;
    tokio::fs::rename(&tmp, path).await
}

/// Fetch and keep the catalogue when the switch is on and the kept one is missing or a day
/// old. Returns whether a new catalogue was kept.
pub async fn refresh_if_due(data: &DataDir, store: &Arc<dyn Store>) -> bool {
    if !switch_on(store).await {
        return false;
    }
    crate::acp_agents::refresh_registry_if_due(
        data,
        store,
        forge_engines::acp::agents::fetch_registry,
    )
    .await;
    if read_kept(data)
        .await
        .is_some_and(|kept| !kept.stale(now_ms()))
    {
        return false;
    }
    tracing::info!(
        url = forge_engines::catalogue::MODELS_DEV_URL,
        "updating model lists"
    );
    let fetched = match fetch_models_dev().await {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!(%error, "model list update failed; keeping the last list");
            return false;
        }
    };
    match keep(data, &fetched).await {
        Ok(kept) => {
            tracing::info!(providers = kept.providers.len(), "model lists updated");
            true
        }
        Err(error) => {
            tracing::warn!(%error, "model list update could not be kept");
            false
        }
    }
}

/// Background task for the real daemon: check now, then every hour.
pub fn spawn_refresher(data: DataDir, store: Arc<dyn Store>) {
    tokio::spawn(async move {
        loop {
            refresh_if_due(&data, &store).await;
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;
    use forge_core::engine::Capabilities;

    fn info(kind: EngineKind) -> EngineInfo {
        EngineInfo {
            kind,
            command: String::new(),
            installed: true,
            version: None,
            capabilities: Capabilities {
                streaming_text: true,
                thinking: false,
                tool_calls: true,
                usage: false,
                exact_cost: false,
                resume: true,
                plan_usage: false,
                effort: true,
            },
            model_choices: Vec::new(),
            models: Vec::new(),
            models_source: None,
            acp: None,
        }
    }

    #[tokio::test]
    async fn rows_take_codex_cache_kept_catalogue_or_builtin() {
        let temp = tempfile::tempdir().unwrap();
        let data = DataDir::from_flag(&temp.path().join("data")).unwrap();
        let mut rows = vec![info(EngineKind::Claude), info(EngineKind::Codex)];

        fill(&mut rows, &data, None).await;
        assert_eq!(
            rows[0].models_source,
            Some(forge_core::ipc::ModelSource::BuiltIn)
        );
        assert!(rows[1].models.is_empty(), "no Codex cache, no Codex models");

        let api = br#"{"anthropic": {"models": {"claude-new-6": {"id": "claude-new-6", "name": "Claude New 6", "release_date": "2027-01-01"}}}}"#;
        keep(&data, api).await.unwrap();
        let codex = temp.path().join("models_cache.json");
        std::fs::write(
            &codex,
            br#"{"models": [{"slug": "gpt-x", "display_name": "GPT-X", "visibility": "list"}]}"#,
        )
        .unwrap();
        fill(&mut rows, &data, Some(codex)).await;
        assert_eq!(rows[0].models[0].name, "Claude New 6");
        assert!(matches!(
            rows[0].models_source,
            Some(forge_core::ipc::ModelSource::Catalogue { .. })
        ));
        assert_eq!(rows[1].models[0].id.as_str(), "gpt-x");
        assert_eq!(
            rows[1].models_source,
            Some(forge_core::ipc::ModelSource::Engine)
        );
    }
}
