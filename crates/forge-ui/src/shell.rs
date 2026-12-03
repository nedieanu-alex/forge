//! The window shell: merged title bar, sessions pane, transcript region, Heads pane and status bar.

use std::time::Duration;

use egui::{
    CentralPanel, Color32, CornerRadius, Frame, Margin, Panel, RichText, Sense, Stroke, StrokeKind,
    Ui, vec2,
};
use forge_core::agent::SessionStatus;

use crate::agent::AgentPort;
use crate::copy;
use crate::sample::{SampleBlockKind, SampleData, sample_data};
use crate::theme::{Theme, font_medium, font_regular, font_semibold};
use crate::title_bar::{TitleBarInput, TitleBarOutput, title_bar};

/// The three apps in the title bar's switch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppKind {
    /// The IDE / agent workspace.
    #[default]
    Code,
    /// The SEO app.
    Seo,
    /// The automations app.
    Automations,
}

impl AppKind {
    /// Every app, in title-bar order.
    pub const ALL: [AppKind; 3] = [AppKind::Code, AppKind::Seo, AppKind::Automations];

    /// The label shown in the app switch.
    pub fn label(self) -> &'static str {
        match self {
            AppKind::Code => copy::APP_CODE,
            AppKind::Seo => copy::APP_SEO,
            AppKind::Automations => copy::APP_AUTOMATIONS,
        }
    }

    /// The calm empty state shown in the body until the app has something to show.
    pub fn empty_state(self) -> &'static str {
        match self {
            AppKind::Code => copy::EMPTY_CODE,
            AppKind::Seo => copy::EMPTY_SEO,
            AppKind::Automations => copy::EMPTY_AUTOMATIONS,
        }
    }
}

/// What the shell reports back after a frame.
#[derive(Clone, Copy, Debug)]
pub struct ShellOutput {
    /// Title bar geometry.
    pub title_bar: TitleBarOutput,
    /// The app that is active after this frame.
    pub app: AppKind,
    /// Sessions pane geometry, absent when hidden.
    pub left: Option<egui::Rect>,
    /// Transcript/workspace geometry.
    pub center: egui::Rect,
    /// Heads pane geometry, absent when hidden.
    pub right: Option<egui::Rect>,
    /// Status bar geometry.
    pub status_bar: egui::Rect,
}

/// Top-level UI state.
pub struct Shell {
    theme: Theme,
    app: AppKind,
    left_visible: bool,
    right_visible: bool,
    sample: Option<SampleData>,
    port: Option<Box<dyn AgentPort>>,
}

impl Shell {
    /// Install fonts, image loaders and the Forge Dark theme on `ctx`.
    pub fn new(ctx: &egui::Context) -> Self {
        egui_extras::install_image_loaders(ctx);
        Theme::install_fonts(ctx);
        let theme = Theme::forge_dark();
        theme.apply(ctx);
        Self {
            theme,
            app: AppKind::default(),
            left_visible: true,
            right_visible: true,
            sample: None,
            port: None,
        }
    }

    /// Attach the agent bridge. S4 and S5 apply the drained state; draining here already keeps
    /// the stream bounded and proves the UI thread never waits for IPC.
    pub fn set_port(&mut self, port: Box<dyn AgentPort>) {
        self.port = Some(port);
    }

    /// A shell preloaded with the sample session, used only by headless tests and screenshots.
    pub fn new_sample(ctx: &egui::Context) -> Self {
        let mut shell = Self::new(ctx);
        shell.sample = Some(sample_data());
        shell
    }

    /// The active theme.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Draw one frame into the root `ui`.
    pub fn show(&mut self, ui: &mut Ui) -> ShellOutput {
        if let Some(port) = &mut self.port {
            let _drained = port.drain_events(Duration::from_millis(2));
        }
        let project_name = self.sample.as_ref().map(|s| s.project.name.as_str());
        let branch = self.sample.as_ref().and_then(|s| s.branch.as_deref());
        let agents_running = self.sample.as_ref().map_or(0, |s| s.agents_running);
        let mut input = TitleBarInput {
            app: &mut self.app,
            project_name,
            branch,
            agents_running,
            left_visible: &mut self.left_visible,
            right_visible: &mut self.right_visible,
        };
        let title = title_bar(ui, &self.theme, &mut input);

        let c = self.theme.colors;
        let status = Panel::bottom("forge_status_bar")
            .exact_size(self.theme.sizes.status_bar)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(c.panel)
                    .inner_margin(Margin::symmetric(10, 0)),
            )
            .show(ui, |ui| self.status_bar(ui))
            .response
            .rect;

        let left = self.left_visible.then(|| {
            Panel::left("forge_sessions")
                .resizable(false)
                .exact_size(self.theme.sizes.sidebar)
                .show_separator_line(false)
                .frame(Frame::new().fill(c.panel))
                .show(ui, |ui| self.sessions_panel(ui))
                .response
                .rect
        });
        let right = self.right_visible.then(|| {
            Panel::right("forge_heads")
                .resizable(false)
                .exact_size(self.theme.sizes.right_panel)
                .show_separator_line(false)
                .frame(Frame::new().fill(c.panel))
                .show(ui, |ui| self.heads_panel(ui))
                .response
                .rect
        });
        let center = CentralPanel::no_frame()
            .frame(Frame::new().fill(c.bg))
            .show(ui, |ui| self.center_panel(ui))
            .response
            .rect;

        ui.painter().hline(
            status.x_range(),
            status.top() + 0.5,
            Stroke::new(1.0, c.border),
        );
        if let Some(rect) = left {
            ui.painter().vline(
                rect.right() - 0.5,
                rect.y_range(),
                Stroke::new(1.0, c.border),
            );
        }
        if let Some(rect) = right {
            ui.painter().vline(
                rect.left() + 0.5,
                rect.y_range(),
                Stroke::new(1.0, c.border),
            );
        }

        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        crate::chrome::handle_resize(ui, ui.ctx().input(|i| i.viewport_rect()), maximized);

        ShellOutput {
            title_bar: title,
            app: self.app,
            left,
            center,
            right,
            status_bar: status,
        }
    }

    fn sessions_panel(&self, ui: &mut Ui) {
        let c = self.theme.colors;
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(
                RichText::new("Sessions")
                    .font(font_semibold(self.theme.text.dense))
                    .color(c.text),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("+")
                        .font(font_regular(self.theme.text.base))
                        .color(c.text_muted),
                );
            });
        });
        ui.add_space(6.0);
        let filter = egui::Rect::from_min_size(
            ui.cursor().min + vec2(10.0, 0.0),
            vec2(ui.available_width() - 20.0, self.theme.sizes.button),
        );
        ui.painter().rect(
            filter,
            CornerRadius::same(self.theme.radii.r7),
            c.surface,
            Stroke::new(1.0, c.border_strong),
            StrokeKind::Inside,
        );
        ui.painter().text(
            filter.left_center() + vec2(9.0, 0.0),
            egui::Align2::LEFT_CENTER,
            "Filter sessions",
            font_regular(self.theme.text.small),
            c.text_disabled,
        );
        ui.allocate_rect(filter, Sense::hover());
        ui.add_space(8.0);

        if let Some(sample) = &self.sample {
            ui.label(
                RichText::new("  Active")
                    .font(font_regular(self.theme.text.micro))
                    .color(c.text_muted),
            );
            for row in &sample.sessions {
                session_row(ui, &self.theme, row, row.session.id == sample.selected);
            }
            ui.label(
                RichText::new("  Earlier")
                    .font(font_regular(self.theme.text.micro))
                    .color(c.text_muted),
            );
            for name in ["Hero redesign", "Sitemap and robots.txt", "Footer links"] {
                older_row(ui, &self.theme, name);
            }
        } else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(copy::EMPTY_CODE).color(c.text_muted));
            });
        }
    }

    fn center_panel(&self, ui: &mut Ui) {
        let c = self.theme.colors;
        if let Some(sample) = &self.sample {
            // Header row: S5 owns the interactive pieces; S3 shows the canvas arrangement.
            ui.add_space(9.0);
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                let title = sample
                    .sessions
                    .iter()
                    .find(|row| row.session.id == sample.selected)
                    .map(|row| row.session.title.as_str())
                    .unwrap_or("Session");
                ui.label(
                    RichText::new(title)
                        .font(font_semibold(self.theme.text.session_title))
                        .color(c.text),
                );
                ui.label(
                    RichText::new("Opus leads Codex ×2")
                        .font(font_medium(self.theme.text.chip))
                        .color(c.text_muted),
                );
                ui.label(
                    RichText::new("own worktree")
                        .font(font_medium(self.theme.text.chip))
                        .color(c.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(18.0);
                    ui.label(
                        RichText::new("Checkpoint 4 · Rewind")
                            .font(font_regular(self.theme.text.meta))
                            .color(c.text_muted),
                    );
                });
            });
            ui.add_space(9.0);
            ui.painter().hline(
                ui.available_rect_before_wrap().x_range(),
                ui.cursor().top(),
                Stroke::new(1.0, c.border),
            );

            Panel::bottom("forge_composer_placeholder")
                .resizable(false)
                .exact_size(112.0)
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(c.bg)
                        .inner_margin(Margin::symmetric(18, 0)),
                )
                .show(ui, |ui| composer_placeholder(ui, &self.theme));

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let width = self
                        .theme
                        .sizes
                        .composer_max_width
                        .min(ui.available_width() - 36.0)
                        .max(240.0);
                    ui.vertical_centered(|ui| {
                        ui.allocate_ui(vec2(width, ui.available_height()), |ui| {
                            ui.add_space(18.0);
                            for block in &sample.transcript {
                                sample_block(ui, &self.theme, block.kind, block.text, block.lines);
                                ui.add_space(12.0);
                            }
                            ui.add_space(40.0);
                        });
                    });
                });
        } else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(self.app.empty_state()).color(c.text_muted));
            });
        }
    }

    fn heads_panel(&self, ui: &mut Ui) {
        let c = self.theme.colors;
        ui.add_space(9.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(
                RichText::new("Heads")
                    .font(font_semibold(self.theme.text.dense))
                    .color(c.text),
            );
            ui.label(
                RichText::new("2 running · 1 waiting")
                    .font(font_regular(self.theme.text.small))
                    .color(c.text_muted),
            );
        });
        ui.add_space(9.0);
        ui.painter().hline(
            ui.available_rect_before_wrap().x_range(),
            ui.cursor().top(),
            Stroke::new(1.0, c.border),
        );
        ui.add_space(10.0);
        if self.sample.is_some() {
            head_card(ui, &self.theme, "Head 1", "worker", "building", c.ok);
            ui.add_space(10.0);
            head_card(ui, &self.theme, "Head 2", "tester", "testing", c.ok);
            ui.add_space(10.0);
            head_card(
                ui,
                &self.theme,
                "Verifier",
                "reviewer",
                "starts after merge",
                c.text_disabled,
            );
        } else {
            ui.label(
                RichText::new("No heads yet")
                    .font(font_regular(self.theme.text.small))
                    .color(c.text_muted),
            );
        }
    }

    fn status_bar(&self, ui: &mut Ui) {
        let c = self.theme.colors;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let branch = self
                .sample
                .as_ref()
                .and_then(|s| s.branch.as_deref())
                .unwrap_or("no project");
            ui.label(
                RichText::new(branch)
                    .font(font_regular(self.theme.text.micro))
                    .color(c.text_muted),
            );
            ui.colored_label(c.ok, RichText::new("●").font(font_regular(7.0)));
            ui.label(
                RichText::new("Index synced")
                    .font(font_regular(self.theme.text.micro))
                    .color(c.text_muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new("Forge 0.1")
                        .font(font_regular(self.theme.text.micro))
                        .color(c.text_muted),
                );
                ui.label(
                    RichText::new("Remote · 1 phone")
                        .font(font_regular(self.theme.text.micro))
                        .color(c.text_muted),
                );
                ui.label(
                    RichText::new("Terminal")
                        .font(font_regular(self.theme.text.micro))
                        .color(c.text_muted),
                );
            });
        });
    }
}

fn status_color(theme: &Theme, status: SessionStatus) -> Color32 {
    match status {
        SessionStatus::Idle => theme.colors.dot_idle,
        SessionStatus::Running => theme.colors.ok,
        SessionStatus::PlanWaiting => theme.colors.warn,
    }
}

fn session_row(ui: &mut Ui, theme: &Theme, row: &forge_core::agent::SessionRow, selected: bool) {
    let c = theme.colors;
    let width = ui.available_width() - 12.0;
    let rect = egui::Rect::from_min_size(ui.cursor().min + vec2(6.0, 0.0), vec2(width, 26.0));
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(theme.radii.r6), c.selected);
    }
    let color = if selected { c.text_strong } else { c.text_2 };
    ui.painter().circle_filled(
        rect.left_center() + vec2(10.0, 0.0),
        theme.sizes.chip_dot / 2.0,
        status_color(theme, row.status),
    );
    ui.painter().text(
        rect.left_center() + vec2(20.0, 0.0),
        egui::Align2::LEFT_CENTER,
        &row.session.title,
        font_regular(theme.text.small),
        color,
    );
    let meta = match row.status {
        SessionStatus::Running => "running",
        SessionStatus::PlanWaiting => "needs you",
        SessionStatus::Idle => "idle",
    };
    ui.painter().text(
        rect.right_center() - vec2(8.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        meta,
        font_regular(theme.text.micro),
        c.text_muted,
    );
    ui.allocate_rect(rect, Sense::click());
}

fn older_row(ui: &mut Ui, theme: &Theme, name: &str) {
    let c = theme.colors;
    let width = ui.available_width() - 12.0;
    let rect = egui::Rect::from_min_size(ui.cursor().min + vec2(6.0, 0.0), vec2(width, 24.0));
    ui.painter().circle_filled(
        rect.left_center() + vec2(10.0, 0.0),
        theme.sizes.chip_dot / 2.0,
        c.dot_idle,
    );
    ui.painter().text(
        rect.left_center() + vec2(20.0, 0.0),
        egui::Align2::LEFT_CENTER,
        name,
        font_regular(theme.text.small),
        c.text_2,
    );
    ui.allocate_rect(rect, Sense::click());
}

fn sample_block(ui: &mut Ui, theme: &Theme, kind: SampleBlockKind, text: &str, lines: &[&str]) {
    let c = theme.colors;
    match kind {
        SampleBlockKind::User => {
            let width = (ui.available_width() * 0.72).min(470.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                let frame = Frame::new()
                    .fill(c.user_bubble())
                    .corner_radius(CornerRadius::same(theme.radii.r10))
                    .inner_margin(Margin::symmetric(12, 9));
                frame.show(ui, |ui| {
                    ui.set_max_width(width);
                    ui.label(
                        RichText::new(text)
                            .font(font_regular(theme.text.base))
                            .color(c.text),
                    );
                });
            });
        }
        SampleBlockKind::Tool | SampleBlockKind::Notice => {
            let prefix = if kind == SampleBlockKind::Tool {
                "▸ "
            } else {
                "→ "
            };
            ui.label(
                RichText::new(format!("{prefix}{text}"))
                    .font(font_regular(theme.text.small))
                    .color(c.text_muted),
            );
        }
        SampleBlockKind::Assistant => {
            ui.label(
                RichText::new(text)
                    .font(font_regular(theme.text.base))
                    .color(c.text),
            );
        }
        SampleBlockKind::Plan => {
            Frame::new()
                .fill(c.card_bg())
                .stroke(Stroke::new(1.0, c.border))
                .corner_radius(CornerRadius::same(theme.radii.r10))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(text)
                            .font(font_semibold(theme.text.dense))
                            .color(c.text),
                    );
                    for line in lines {
                        let color = if line.starts_with('3') {
                            c.text_muted
                        } else {
                            c.text_2
                        };
                        ui.label(
                            RichText::new(*line)
                                .font(font_regular(theme.text.dense))
                                .color(color),
                        );
                    }
                });
        }
    }
}

fn composer_placeholder(ui: &mut Ui, theme: &Theme) {
    let c = theme.colors;
    let width = theme
        .sizes
        .composer_max_width
        .min(ui.available_width())
        .max(240.0);
    ui.vertical_centered(|ui| {
        ui.allocate_ui(vec2(width, ui.available_height()), |ui| {
            let status = egui::Rect::from_min_size(ui.cursor().min, vec2(width, 30.0));
            ui.painter().rect(
                status,
                CornerRadius::same(theme.radii.r8),
                c.panel,
                Stroke::new(1.0, c.border),
                StrokeKind::Inside,
            );
            ui.painter().circle_filled(
                status.left_center() + vec2(12.0, 0.0),
                theme.sizes.chip_dot_small / 2.0,
                c.ok,
            );
            ui.painter().text(
                status.left_center() + vec2(22.0, 0.0),
                egui::Align2::LEFT_CENTER,
                "Lead waiting · Head 1 building · Head 2 testing",
                font_regular(theme.text.small),
                c.text_2,
            );
            ui.allocate_rect(status, Sense::hover());
            ui.add_space(6.0);

            let box_rect = egui::Rect::from_min_size(ui.cursor().min, vec2(width, 70.0));
            ui.painter().rect(
                box_rect,
                CornerRadius::same(theme.radii.r12),
                c.surface,
                Stroke::new(1.0, c.border_focus),
                StrokeKind::Inside,
            );
            ui.painter().text(
                box_rect.left_top() + vec2(12.0, 10.0),
                egui::Align2::LEFT_TOP,
                "Describe the change… @ file · / commands · /pair · /agent",
                font_regular(theme.text.base),
                c.text_disabled,
            );
            ui.painter().text(
                box_rect.left_bottom() + vec2(12.0, -10.0),
                egui::Align2::LEFT_BOTTOM,
                "+   Opus 5.5 → Codex ×2   high   Agent: default   Build | Plan | Ask",
                font_regular(theme.text.meta),
                c.text_muted,
            );
            ui.painter().circle_filled(
                box_rect.right_bottom() - vec2(24.0, 20.0),
                theme.sizes.send_btn / 2.0,
                c.primary_bg,
            );
            ui.painter().text(
                box_rect.right_bottom() - vec2(24.0, 20.0),
                egui::Align2::CENTER_CENTER,
                "↑",
                font_semibold(theme.text.base),
                c.primary_text,
            );
            ui.allocate_rect(box_rect, Sense::hover());
        });
    });
}

fn head_card(ui: &mut Ui, theme: &Theme, name: &str, role: &str, now: &str, dot: Color32) {
    let c = theme.colors;
    Frame::new()
        .fill(c.card_bg())
        .stroke(Stroke::new(1.0, c.border))
        .corner_radius(CornerRadius::same(theme.radii.r10))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.colored_label(dot, RichText::new("●").font(font_regular(7.0)));
                ui.label(
                    RichText::new(name)
                        .font(font_semibold(theme.text.dense))
                        .color(c.text),
                );
                ui.label(
                    RichText::new(role)
                        .font(font_medium(theme.text.chip_small))
                        .color(c.text_muted),
                );
            });
            ui.label(
                RichText::new(format!("Now: {now}"))
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
            );
        });
}
