use super::catalogue::{cut, snake, tokens};
use crate::agent::AgentMode;
use crate::{ProjectId, SessionId};

pub const PRIMER_MAX_BYTES: usize = 700;

const TOOLS_LINE: &str = "Forge tools: forge_find(\"word\") lists what you can read and do here; \
forge_read(resource), forge_do(action, input), forge_wait(topics, budget_s), forge_batch(steps). \
Ids are integers. Errors say how to fix the call.";

#[derive(Debug, Clone, Copy)]
pub struct PrimerFacts<'a> {
    pub project: &'a str,
    pub project_id: ProjectId,
    pub session: SessionId,
    pub mode: AgentMode,
    pub engine: &'a str,
    pub context_tokens: Option<u64>,
}

pub fn primer(facts: &PrimerFacts<'_>) -> String {
    let mut head = format!(
        "[forge] project \"{}\" #{} · session #{} · {} · {}",
        cut(facts.project, 60),
        facts.project_id.0,
        facts.session.0,
        snake(&facts.mode),
        cut(facts.engine, 60),
    );
    if let Some(context) = facts.context_tokens {
        head.push_str(&format!(" · context {} (last turn)", tokens(context)));
    }
    format!("{head}\n{TOOLS_LINE}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hydra::ENTRY_TOOLS;

    #[test]
    fn primer_fits_700_bytes_and_names_the_five_tools() {
        let facts = PrimerFacts {
            project: "Forge",
            project_id: ProjectId(3),
            session: SessionId(42),
            mode: AgentMode::Build,
            engine: "claude opus",
            context_tokens: Some(41_000),
        };
        let text = primer(&facts);
        for tool in ENTRY_TOOLS {
            assert!(text.contains(tool), "{tool}");
        }
        insta::assert_snapshot!(text);

        let long = "ü".repeat(500);
        let worst = primer(&PrimerFacts {
            project: &long,
            project_id: ProjectId(i64::MAX),
            session: SessionId(i64::MAX),
            mode: AgentMode::Plan,
            engine: &long,
            context_tokens: Some(u64::MAX),
        });
        assert!(worst.len() <= PRIMER_MAX_BYTES, "{}", worst.len());
        assert!(
            !primer(&PrimerFacts {
                context_tokens: None,
                ..facts
            })
            .contains("context")
        );
    }
}
