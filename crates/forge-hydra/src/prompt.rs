//! Prompt prefixes for pair leads and heads.

use forge_core::hydra::{HeadSlug, HydraPair, Role};

/// Instructions prepended to a pair lead's Build prompt.
pub fn lead_prefix(pair: &HydraPair) -> String {
    let roles = pair
        .view()
        .roles
        .into_iter()
        .map(|role| format!("{} ({})", role.id.as_str(), role.verb))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "You are the lead of a Forge Hydra pair: {}. Use the forge subagent tools for delegating implementation, review or exploration. Available roles: {roles}. The pair allows at most {} live heads; wait for a head or close one before creating another. Heads work independently and do not wake you automatically; use subagent_wait when you need their results.",
        pair.label, pair.max_heads
    )
}

/// Standing instructions prepended to a head's first turn.
pub fn head_prefix(role: &Role, slug: &HeadSlug) -> String {
    let placement = match role.access {
        forge_core::hydra::Access::Edit => format!(
            "You are head `{}` in your own git worktree. Commit early; never push.",
            slug.as_str()
        ),
        forge_core::hydra::Access::ReadOnly => format!(
            "You are head `{}` in the lead's checkout. Read-only mode is enforced; do not edit files.",
            slug.as_str()
        ),
    };
    format!(
        "{placement}\n\n{}\n\nAnswer the lead concisely with files changed, verification and anything left undone.",
        role.instructions
    )
}
