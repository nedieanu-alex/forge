use egui::{Align2, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Ui, vec2};

use crate::agent::AgentPort;
use crate::drive::AgentControl;
use crate::ide::terminal_view::TerminalView;
use crate::theme::{Theme, font_medium, font_regular};

/// Bottom-panel tabs in canvas order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BottomTab {
    #[default]
    Terminal,
    Problems,
    Tests,
    Output,
}

impl BottomTab {
    pub const ALL: [BottomTab; 4] = [
        BottomTab::Terminal,
        BottomTab::Problems,
        BottomTab::Tests,
        BottomTab::Output,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BottomTab::Terminal => "Terminal",
            BottomTab::Problems => "Problems",
            BottomTab::Tests => "Tests",
            BottomTab::Output => "Output",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            BottomTab::Terminal => "terminal",
            BottomTab::Problems => "problems",
            BottomTab::Tests => "tests",
            BottomTab::Output => "output",
        }
    }
}

fn tab(ui: &mut Ui, theme: &Theme, active: bool, id: &str, label: &str) -> bool {
    let c = theme.colors;
    let font = if active {
        font_medium(theme.text.meta)
    } else {
        font_regular(theme.text.meta)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), c.text_muted);
    let width = galley.size().x + theme.space.s12;
    let height = theme.sizes.tab_bar - theme.space.s8;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if active {
        ui.painter().line_segment(
            [
                Pos2::new(rect.left() + theme.space.s6, rect.bottom() - 1.0),
                Pos2::new(rect.right() - theme.space.s6, rect.bottom() - 1.0),
            ],
            Stroke::new(1.0, c.text),
        );
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        if active { c.text } else { c.text_muted },
    );
    AgentControl::tab(id, label)
        .selected(active)
        .attach(ui, &response);
    response.clicked()
}

fn terminal_sample(ui: &mut Ui, theme: &Theme) {
    let c = theme.colors;
    let mono = egui::FontId::monospace(theme.text.terminal);
    ui.add_space(theme.space.s8);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("~/nedware-v2")
                .font(mono.clone())
                .color(theme.ansi.green),
        );
        ui.label(
            RichText::new(" $ npm test -- pager")
                .font(mono.clone())
                .color(c.text_2),
        );
    });
    for (text, color) in [
        ("  ✓ shows 10 posts on page 1 (12 ms)", c.text_muted),
        ("  ✓ reads ?page=2 from the URL (8 ms)", c.text_muted),
        ("  ✓ hides Next on the last page (5 ms)", c.text_muted),
    ] {
        ui.label(RichText::new(text).font(mono.clone()).color(color));
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new("Tests: ").font(mono.clone()).color(c.text_2));
        ui.label(RichText::new("3 passed").font(mono.clone()).color(c.ok));
        ui.label(RichText::new(", 3 total").font(mono).color(c.text_2));
    });
}

fn empty_line(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.add_space(theme.space.s18);
    ui.label(
        RichText::new(text)
            .font(font_regular(theme.text.small))
            .color(theme.colors.text_muted),
    );
}

fn output_lines(ui: &mut Ui, theme: &Theme, terminal: &TerminalView) {
    let lines = terminal.dev_output_lines();
    if lines.is_empty() {
        empty_line(
            ui,
            theme,
            "No output yet · start the dev server or run a command",
        );
        return;
    }
    ui.add_space(theme.space.s8);
    let mono = egui::FontId::monospace(theme.text.terminal);
    for line in lines.iter().rev().take(200).rev() {
        ui.label(
            RichText::new(line)
                .font(mono.clone())
                .color(theme.colors.text_2),
        );
    }
}

/// Draw the bottom panel contents into `rect`. Returns the selected tab after this frame.
#[allow(clippy::too_many_arguments)]
pub fn show_bottom_panel(
    ui: &mut Ui,
    theme: &Theme,
    rect: Rect,
    active_tab: &mut BottomTab,
    terminal: &mut TerminalView,
    project_name: Option<&str>,
    sample_mode: bool,
    port: Option<&mut dyn AgentPort>,
) {
    let mut port = port;
    let c = theme.colors;
    ui.painter().rect_filled(rect, CornerRadius::ZERO, c.panel);
    ui.painter()
        .hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, c.border));
    let tabs_rect = Rect::from_min_max(
        rect.min,
        Pos2::new(rect.right(), rect.top() + theme.sizes.tab_bar),
    );
    let mut tabs_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(tabs_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    tabs_ui.add_space(theme.space.s12);
    for item in BottomTab::ALL {
        let label = if item == BottomTab::Problems && sample_mode {
            "Problems 0"
        } else {
            item.label()
        };
        if tab(
            &mut tabs_ui,
            theme,
            *active_tab == item,
            &format!("bottom.tab.{}", item.slug()),
            label,
        ) {
            *active_tab = item;
        }
        tabs_ui.add_space(theme.space.s14);
    }
    tabs_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.add_space(theme.space.s12);
        if sample_mode {
            let shell = project_name.unwrap_or("project");
            ui.label(
                RichText::new(format!("bash · {shell} +"))
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
            );
        } else if let Some(port) = port.as_deref_mut() {
            terminal.show_tab_strip(ui, theme, project_name, port);
        } else {
            ui.label(
                RichText::new("shell · project")
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
            );
        }
    });
    ui.painter().hline(
        rect.x_range(),
        tabs_rect.bottom() - 0.5,
        Stroke::new(1.0, c.border),
    );

    let body = Rect::from_min_max(Pos2::new(rect.left(), tabs_rect.bottom()), rect.max);
    let mut body_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(body)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    if *active_tab == BottomTab::Terminal && !sample_mode {
        if let Some(port) = port {
            terminal.show(&mut body_ui, theme, body, port);
        } else {
            empty_line(&mut body_ui, theme, "Terminal needs a daemon connection");
        }
        return;
    }
    body_ui.add_space(theme.space.s4);
    body_ui.horizontal(|ui| {
        ui.add_space(theme.space.s12);
        ui.vertical(|ui| match *active_tab {
            BottomTab::Terminal => terminal_sample(ui, theme),
            BottomTab::Problems => empty_line(
                ui,
                theme,
                "No problems · language-server diagnostics are not wired yet",
            ),
            BottomTab::Tests => {
                empty_line(ui, theme, "No test run yet · test running is not wired yet")
            }
            BottomTab::Output => output_lines(ui, theme, terminal),
        });
    });
}
