//! Model picker data and context-window facts. Unknown values stay `None`; Forge
//! does not invent them.

use forge_core::agent::{ModelChoice, ModelId};
use forge_core::engine::EngineKind;

fn model_id(text: &str) -> Option<ModelId> {
    ModelId::try_from(text).ok()
}

/// Model rows for one engine's picker. `Custom` means the picker offers validated
/// free text, not that a model named "custom" exists.
pub fn model_choices(engine: EngineKind) -> Vec<ModelChoice> {
    let mut choices = vec![ModelChoice::Default];
    if engine == EngineKind::Claude {
        choices.extend(
            ["opus", "sonnet", "haiku"]
                .into_iter()
                .filter_map(model_id)
                .map(|model| ModelChoice::Model { model }),
        );
    }
    choices.push(ModelChoice::Custom);
    choices
}

/// The known context-window size in tokens. Only values Forge has evidence for are
/// returned; unknown engines and models return `None` so the UI can leave the ring empty.
pub fn context_window(engine: EngineKind, model: Option<&ModelId>) -> Option<u32> {
    if !matches!(engine, EngineKind::Claude | EngineKind::AnthropicApi) {
        return None;
    }
    let model = model?.as_str();
    let is_known_claude = matches!(model, "opus" | "sonnet" | "haiku")
        || model.starts_with("claude-opus-")
        || model.starts_with("claude-sonnet-")
        || model.starts_with("claude-haiku-");
    is_known_claude.then_some(200_000)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

    fn id(text: &str) -> ModelId {
        ModelId::try_from(text).expect("valid model")
    }

    #[test]
    fn model_choices_are_engine_scoped_and_include_custom() {
        let claude = model_choices(EngineKind::Claude);
        assert_eq!(claude.first(), Some(&ModelChoice::Default));
        for name in ["opus", "sonnet", "haiku"] {
            assert!(
                claude.contains(&ModelChoice::Model { model: id(name) }),
                "claude picker misses {name}: {claude:?}"
            );
        }
        assert_eq!(claude.last(), Some(&ModelChoice::Custom));

        for engine in [
            EngineKind::Codex,
            EngineKind::CursorAgent,
            EngineKind::Opencode,
        ] {
            assert_eq!(
                model_choices(engine),
                vec![ModelChoice::Default, ModelChoice::Custom],
                "{engine:?}"
            );
        }
    }

    #[test]
    fn context_window_is_known_only_for_claude_models() {
        for name in ["haiku", "claude-sonnet-4-5", "claude-opus-4-5"] {
            let model = id(name);
            assert_eq!(
                context_window(EngineKind::Claude, Some(&model)),
                Some(200_000),
                "{name}"
            );
        }
        let api_model = id("claude-haiku-4-5-20251001");
        assert_eq!(
            context_window(EngineKind::AnthropicApi, Some(&api_model)),
            Some(200_000)
        );
        let unknown = id("gpt-5.2");
        assert_eq!(context_window(EngineKind::Claude, Some(&unknown)), None);
        assert_eq!(context_window(EngineKind::Claude, None), None);
        let haiku = id("haiku");
        assert_eq!(context_window(EngineKind::Codex, Some(&haiku)), None);
    }
}
