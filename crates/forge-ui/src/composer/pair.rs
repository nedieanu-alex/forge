//! Hydra pair chip and recipe picker for the composer.

use egui::{Color32, Frame, Margin, RichText, Stroke};

use forge_core::agent::SessionSettings;
use forge_core::engine::EngineKind;
use forge_core::hydra::{EngineSpec, HeadsConfig, RecipeId, builtin_recipe, builtin_recipes};

use crate::composer::ComposerOutput;
use crate::theme::{Theme, font_regular, font_semibold};

/// Cursor's CLI has no supported per-turn MCP mechanism, so it cannot lead a pair in M4.
pub fn pair_lead_supported(engine: EngineKind) -> bool {
    engine != EngineKind::CursorAgent
}

/// Persistable pair selection. The recipe id is the only session state; the lead cannot
/// override any head engine, model or effort because those live only in the recipe.
pub fn select_pair_recipe(settings: &mut SessionSettings, recipe: Option<RecipeId>) {
    settings.pair = recipe;
}

fn engine_name(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Claude => "Claude",
        EngineKind::Codex => "Codex",
        EngineKind::CursorAgent => "Cursor",
        EngineKind::Opencode => "OpenCode",
        EngineKind::AnthropicApi => "Anthropic API",
        EngineKind::OpenAiApi => "OpenAI API",
        EngineKind::Ollama => "Ollama",
    }
}

fn spec_name(spec: &EngineSpec) -> String {
    if let Some(model) = &spec.model {
        match model.as_str() {
            "opus" => "Opus 5.5".to_owned(),
            "sonnet" => "Sonnet 4.5".to_owned(),
            "haiku" => "Haiku 4.5".to_owned(),
            other => other.to_owned(),
        }
    } else {
        engine_name(spec.engine).to_owned()
    }
}

/// Compact pair-chip label in the approved canvas form (`Opus 5.5 → Codex ×2`).
pub fn pair_chip_label(settings: &SessionSettings) -> Option<String> {
    let id = settings.pair.as_ref()?;
    let pair = builtin_recipe(id)?;
    let heads = match &pair.heads {
        HeadsConfig::Uniform(spec) => format!("{} ×{}", spec_name(spec), pair.max_heads),
        HeadsConfig::PerRole(_) => pair
            .label
            .split(" leads ")
            .nth(1)
            .unwrap_or(pair.label.as_str())
            .to_owned(),
    };
    Some(format!("{} → {} ⌄", spec_name(&pair.lead), heads))
}

/// Narrow-composer pair label. The full recipe details remain visible in the picker.
pub fn compact_pair_chip_label(settings: &SessionSettings) -> Option<String> {
    let id = settings.pair.as_ref()?;
    let pair = builtin_recipe(id)?;
    Some(format!("Pair ×{} ⌄", pair.max_heads))
}

/// Popup rows for choosing a built-in pair recipe or turning the pair off.
pub fn pair_picker(
    button: &egui::Response,
    theme: &Theme,
    settings: &mut SessionSettings,
    output: &mut ComposerOutput,
) {
    let c = theme.colors;
    let frame = Frame::new()
        .fill(c.surface_2)
        .stroke(Stroke::new(1.0, c.border_strong))
        .corner_radius(egui::CornerRadius::same(theme.radii.r10))
        .inner_margin(Margin::same(theme.space.s6 as i8));
    egui::Popup::menu(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .gap(theme.space.s4)
        .frame(frame)
        .width(270.0)
        .show(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
            let lead_supported = pair_lead_supported(settings.engine);
            if !lead_supported {
                ui.label(
                    RichText::new("Cursor can't lead yet")
                        .font(font_regular(theme.text.meta))
                        .color(c.text_disabled),
                );
                ui.add_space(theme.space.s4);
            }
            for pair in builtin_recipes() {
                let active = settings.pair.as_ref() == Some(&pair.id);
                let label = if active {
                    RichText::new(&pair.label)
                        .font(font_semibold(theme.text.dense))
                        .color(c.text)
                } else if lead_supported {
                    RichText::new(&pair.label)
                        .font(font_regular(theme.text.dense))
                        .color(c.text_2)
                } else {
                    RichText::new(format!("{} — Cursor can't lead yet", pair.label))
                        .font(font_regular(theme.text.dense))
                        .color(c.text_disabled)
                };
                let response = ui.add_enabled(
                    lead_supported,
                    egui::Button::new(label)
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE),
                );
                if response.clicked() {
                    select_pair_recipe(settings, Some(pair.id.clone()));
                    output.settings_changed = true;
                    egui::Popup::close_all(ui.ctx());
                }
                ui.label(
                    RichText::new(format!(
                        "{} live heads · lead {}",
                        pair.max_heads,
                        engine_name(pair.lead.engine)
                    ))
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
                );
            }
            ui.add_space(theme.space.s4);
            let none_active = settings.pair.is_none();
            let response = ui.add(
                egui::Button::new(
                    RichText::new("No pair")
                        .font(if none_active {
                            font_semibold(theme.text.dense)
                        } else {
                            font_regular(theme.text.dense)
                        })
                        .color(if none_active { c.text } else { c.text_2 }),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE),
            );
            if response.clicked() && settings.pair.is_some() {
                select_pair_recipe(settings, None);
                output.settings_changed = true;
                egui::Popup::close_all(ui.ctx());
            }
        });
}
