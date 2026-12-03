//! Dev-server command detection and the small command prompt.

use std::path::Path;

use egui::{CornerRadius, Key, Order, Pos2, Rect, Stroke, vec2};

use crate::theme::{Theme, font_medium, font_regular};

/// What the title-bar dev button represents this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DevButtonState {
    /// No dev terminal is running.
    #[default]
    Idle,
    /// Forge is opening the dev terminal.
    Starting,
    /// The dev terminal is open.
    Running,
    /// The dev command exited.
    Exited,
    /// The dev terminal could not open.
    Failed,
}

impl DevButtonState {
    /// Button copy in the canvas style.
    pub fn label(self) -> &'static str {
        match self {
            DevButtonState::Idle => "▶ Run dev",
            DevButtonState::Starting => "Starting…",
            DevButtonState::Running => "■ Stop dev",
            DevButtonState::Exited => "▶ Run dev",
            DevButtonState::Failed => "▶ Run dev",
        }
    }
}

/// Detect the project's development command. npm `dev` wins over npm `start`; a Rust
/// project without either uses `cargo run`.
pub fn detect_dev_command(root: &Path) -> Option<String> {
    let package_json = root.join("package.json");
    if let Ok(text) = std::fs::read_to_string(package_json)
        && let Ok(json) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(scripts) = json.get("scripts").and_then(serde_json::Value::as_object)
    {
        if scripts
            .get("dev")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|script| !script.trim().is_empty())
        {
            return Some("npm run dev".to_owned());
        }
        if scripts
            .get("start")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|script| !script.trim().is_empty())
        {
            return Some("npm start".to_owned());
        }
    }
    root.join("Cargo.toml")
        .is_file()
        .then(|| "cargo run".to_owned())
}

/// What the small dev-command prompt produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevPromptAction {
    /// Still editing.
    Editing,
    /// Run this command.
    Run(String),
    /// Close without running.
    Cancel,
}

/// Draw the canvas-style command input under the dev button.
pub fn show_command_prompt(
    ctx: &egui::Context,
    theme: &Theme,
    anchor: Rect,
    input: &mut String,
) -> DevPromptAction {
    let mut action = DevPromptAction::Editing;
    egui::Area::new(egui::Id::unique("forge-dev-command-prompt"))
        .order(Order::Foreground)
        .fixed_pos(Pos2::new(
            anchor.right() - 320.0,
            anchor.bottom() + theme.space.s4,
        ))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(theme.colors.surface_2)
                .stroke(Stroke::new(1.0, theme.colors.border_strong))
                .corner_radius(CornerRadius::same(theme.radii.r10))
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(300.0);
                    ui.label(
                        egui::RichText::new("Dev command")
                            .font(font_medium(theme.text.small))
                            .color(theme.colors.text),
                    );
                    ui.add_space(theme.space.s6);
                    let edit = egui::TextEdit::singleline(input)
                        .font(font_regular(theme.text.small))
                        .hint_text("npm run dev");
                    let response =
                        ui.add_sized(vec2(ui.available_width(), theme.sizes.button), edit);
                    if response.gained_focus() || (!response.has_focus() && input.is_empty()) {
                        response.request_focus();
                    }
                    ui.add_space(theme.space.s8);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("No dev script found")
                                .font(font_regular(theme.text.meta))
                                .color(theme.colors.text_muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Run").clicked()
                                || (response.has_focus()
                                    && ui.input(|input| input.key_pressed(Key::Enter)))
                            {
                                let command = input.trim().to_owned();
                                if !command.is_empty() {
                                    action = DevPromptAction::Run(command);
                                }
                            }
                            if ui.button("Cancel").clicked()
                                || ui.input(|input| input.key_pressed(Key::Escape))
                            {
                                action = DevPromptAction::Cancel;
                            }
                        });
                    });
                });
        });
    action
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|time| time.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "forge-dev-detect-{name}-{}-{unique}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap_or_else(|err| panic!("create {root:?}: {err}"));
        root
    }

    #[test]
    fn dev_command_detection() {
        let npm = scratch("npm");
        std::fs::write(
            npm.join("package.json"),
            r#"{"scripts":{"dev":"vite","start":"node server.js"}}"#,
        )
        .unwrap_or_else(|err| panic!("write package.json: {err}"));
        assert_eq!(detect_dev_command(&npm), Some("npm run dev".to_owned()));

        let start = scratch("start");
        std::fs::write(
            start.join("package.json"),
            r#"{"scripts":{"start":"node server.js"}}"#,
        )
        .unwrap_or_else(|err| panic!("write package.json: {err}"));
        assert_eq!(detect_dev_command(&start), Some("npm start".to_owned()));

        let cargo = scratch("cargo");
        std::fs::write(cargo.join("Cargo.toml"), "[package]\nname='x'\n")
            .unwrap_or_else(|err| panic!("write Cargo.toml: {err}"));
        assert_eq!(detect_dev_command(&cargo), Some("cargo run".to_owned()));

        let empty = scratch("empty");
        assert_eq!(detect_dev_command(&empty), None);

        let _ = std::fs::remove_dir_all(npm);
        let _ = std::fs::remove_dir_all(start);
        let _ = std::fs::remove_dir_all(cargo);
        let _ = std::fs::remove_dir_all(empty);
    }
}
