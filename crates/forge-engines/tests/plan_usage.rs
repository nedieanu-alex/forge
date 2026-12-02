//! Plan-usage reader seam tests.

use forge_core::engine::EngineKind;
use forge_engines::plan_usage::reader_for;

#[test]
fn unsupported_engine_has_no_plan_reader() {
    for kind in [
        EngineKind::Claude,
        EngineKind::Codex,
        EngineKind::CursorAgent,
        EngineKind::Opencode,
        EngineKind::AnthropicApi,
        EngineKind::OpenAiApi,
        EngineKind::Ollama,
    ] {
        assert!(
            reader_for(kind).is_none(),
            "{kind:?} has no documented headless plan-usage reader in M2"
        );
    }
}
