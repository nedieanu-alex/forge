//! Pure mapping from the composer's Build/Plan/Ask modes to engine turn policy.
//! Plan and Ask have no path to `TurnMode::Build`; the only `Build` arm is
//! `AgentMode::Build`.

use forge_core::agent::{AgentMode, ModelId};
use forge_core::engine::EngineKind;

use crate::backend::TurnMode;

/// How one agent turn must be launched and framed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModePolicy {
    /// The engine-enforced write posture.
    pub turn_mode: TurnMode,
    /// Model override after mode-specific defaults.
    pub model: Option<ModelId>,
    /// Instruction prepended to the user's prompt.
    pub prompt_prefix: &'static str,
}

const PLAN_PREFIX: &str = "plan only: reply with a short numbered plan, change nothing";
const ASK_PREFIX: &str = "answer the question, read only";

fn cheap_default(engine: EngineKind) -> Option<ModelId> {
    match engine {
        EngineKind::Claude => ModelId::try_from("haiku").ok(),
        _ => None,
    }
}

/// Resolve a composer mode into the turn mode and model the daemon sends to an engine.
/// `chosen` is the composer model. `ask_model` is the session's Ask-model override.
pub fn resolve(
    mode: AgentMode,
    engine: EngineKind,
    chosen: Option<ModelId>,
    ask_model: Option<ModelId>,
) -> ModePolicy {
    match mode {
        AgentMode::Build => ModePolicy {
            turn_mode: TurnMode::Build,
            model: chosen,
            prompt_prefix: "",
        },
        AgentMode::Plan => ModePolicy {
            turn_mode: TurnMode::ReadOnly,
            model: chosen,
            prompt_prefix: PLAN_PREFIX,
        },
        AgentMode::Ask => ModePolicy {
            turn_mode: TurnMode::ReadOnly,
            model: ask_model.or_else(|| cheap_default(engine)),
            prompt_prefix: ASK_PREFIX,
        },
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;

    const ENGINES: [EngineKind; 7] = [
        EngineKind::Claude,
        EngineKind::Codex,
        EngineKind::CursorAgent,
        EngineKind::Opencode,
        EngineKind::AnthropicApi,
        EngineKind::OpenAiApi,
        EngineKind::Ollama,
    ];

    #[test]
    fn plan_and_ask_never_resolve_to_build() {
        for engine in ENGINES {
            for mode in [AgentMode::Plan, AgentMode::Ask] {
                let policy = resolve(mode, engine, None, None);
                assert_eq!(policy.turn_mode, TurnMode::ReadOnly, "{engine:?} {mode:?}");
                assert_ne!(policy.turn_mode, TurnMode::Build, "{engine:?} {mode:?}");
                assert!(!policy.prompt_prefix.is_empty(), "{engine:?} {mode:?}");
            }
        }
        assert_eq!(
            resolve(AgentMode::Build, EngineKind::Claude, None, None).turn_mode,
            TurnMode::Build
        );
    }

    #[test]
    fn ask_uses_cheap_model_claude_haiku() {
        let policy = resolve(AgentMode::Ask, EngineKind::Claude, None, None);
        assert_eq!(policy.model.as_ref().map(ModelId::as_str), Some("haiku"));

        for engine in [
            EngineKind::Codex,
            EngineKind::CursorAgent,
            EngineKind::Opencode,
            EngineKind::AnthropicApi,
            EngineKind::OpenAiApi,
            EngineKind::Ollama,
        ] {
            assert_eq!(
                resolve(AgentMode::Ask, engine, None, None).model,
                None,
                "{engine:?} keeps its own default because no cheap default is known"
            );
        }

        let override_model = ModelId::try_from("sonnet").expect("model");
        let policy = resolve(
            AgentMode::Ask,
            EngineKind::Claude,
            None,
            Some(override_model.clone()),
        );
        assert_eq!(policy.model, Some(override_model));
    }
}
