//! Bottom Console/Network/Elements/Recording panel.

use egui::{RichText, Sense, Ui};
use forge_core::browser::StepOutcome;

use super::{BrowserPane, DevtoolsTab, clock_hms};
use crate::drive::AgentControl;
use crate::theme::{Theme, font_regular};

pub fn show_devtools(ui: &mut Ui, theme: &Theme, pane: &mut BrowserPane) {
    let c = theme.colors;
    ui.add_space(theme.space.s8);
    ui.horizontal(|ui| {
        ui.add_space(theme.space.s14);
        for tab in DevtoolsTab::ALL {
            let active = pane.devtools == tab;
            let color = if active { c.text } else { c.text_muted };
            let response = ui.add(
                egui::Label::new(
                    RichText::new(tab.label())
                        .font(font_regular(theme.text.small))
                        .color(color),
                )
                .sense(Sense::click()),
            );
            AgentControl::tab(format!("browser.devtools.{}", tab.slug()), tab.label())
                .selected(active)
                .attach(ui, &response);
            if active {
                let rect = response.rect.expand2(egui::vec2(0.0, theme.space.s4));
                ui.painter().hline(
                    rect.x_range(),
                    rect.bottom(),
                    egui::Stroke::new(theme.space.s2, c.text_muted),
                );
            }
            if response.clicked() {
                pane.devtools = tab;
            }
            ui.add_space(theme.space.s18);
        }
    });
    ui.painter().hline(
        ui.max_rect().x_range(),
        ui.cursor().top() + theme.space.s4,
        egui::Stroke::new(1.0, c.border),
    );
    ui.add_space(theme.space.s8);

    let Some(tab) = pane.selected_tab() else {
        return;
    };
    let clip = egui::Rect::from_min_max(ui.cursor().min, ui.max_rect().max);
    let mut body = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(clip)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    body.shrink_clip_rect(clip);
    egui::ScrollArea::vertical().show(&mut body, |body| {
        body.add_space(theme.space.s2);
        match pane.devtools {
            DevtoolsTab::Console => {
                let lines = pane.console.get(&tab.id).cloned().unwrap_or_default();
                if lines.is_empty() {
                    mono_line(body, theme, "", "No console lines yet", false);
                }
                for line in lines {
                    let warn = line.level == "warn" || line.level == "warning";
                    mono_line(body, theme, &clock_hms(line.at_ms), &line.text, warn);
                }
            }
            DevtoolsTab::Network => {
                let rows = pane.network.get(&tab.id).cloned().unwrap_or_default();
                if rows.is_empty() {
                    mono_line(body, theme, "", "No network rows yet", false);
                }
                for row in rows {
                    let status = row
                        .status
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "…".to_owned());
                    let ms = row.ms.map(|ms| format!(" · {ms} ms")).unwrap_or_default();
                    mono_line(
                        body,
                        theme,
                        &clock_hms(row.at_ms),
                        &format!("{} {} → {}{}", row.method, row.url, status, ms),
                        false,
                    );
                }
            }
            DevtoolsTab::Elements => {
                mono_line(
                    body,
                    theme,
                    "",
                    "Elements shows the agent's snapshot tree with refs.",
                    false,
                );
                mono_line(
                    body,
                    theme,
                    "",
                    "It is approximate, not a raw DOM tree.",
                    false,
                );
                for step in pane
                    .view
                    .steps
                    .iter()
                    .filter(|step| step.tab == tab.id)
                    .rev()
                    .take(4)
                {
                    let mark = match step.outcome {
                        StepOutcome::Ok => "✓",
                        StepOutcome::Failed => "×",
                        StepOutcome::Info | StepOutcome::User => "·",
                    };
                    mono_line(
                        body,
                        theme,
                        &clock_hms(step.at_ms),
                        &format!("{mark} {}", step.what),
                        false,
                    );
                }
            }
            DevtoolsTab::Recording => {
                mono_line(body, theme, "", "Recording is not captured yet.", false);
                mono_line(
                    body,
                    theme,
                    "",
                    "The newest frame is kept per tab for replay later.",
                    false,
                );
            }
        }
    });
}

fn mono_line(ui: &mut Ui, theme: &Theme, time: &str, text: &str, warn: bool) {
    let c = theme.colors;
    ui.horizontal(|ui| {
        ui.add_space(theme.space.s14);
        if !time.is_empty() {
            ui.label(
                RichText::new(time)
                    .font(egui::FontId::monospace(theme.text.small))
                    .color(c.text_muted),
            );
        }
        ui.label(
            RichText::new(text)
                .font(egui::FontId::monospace(theme.text.small))
                .color(if warn { c.warn } else { c.text_2 }),
        );
    });
}
