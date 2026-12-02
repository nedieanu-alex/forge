//! The window shell: title bar plus the (so far empty) body.

use egui::{CentralPanel, Frame, RichText, Ui};

use crate::copy;
use crate::theme::Theme;
use crate::title_bar::{TitleBarOutput, title_bar};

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
}

/// Top-level UI state.
pub struct Shell {
    theme: Theme,
    app: AppKind,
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
        }
    }

    /// The active theme.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Draw one frame into the root `ui`.
    pub fn show(&mut self, ui: &mut Ui) -> ShellOutput {
        let title = title_bar(ui, &self.theme, &mut self.app);
        let c = self.theme.colors;
        CentralPanel::no_frame()
            .frame(Frame::new().fill(c.bg))
            .show(ui, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new(self.app.empty_state()).color(c.text_muted));
                });
            });
        ShellOutput {
            title_bar: title,
            app: self.app,
        }
    }
}
