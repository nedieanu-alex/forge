//! Browser install empty state and dialog, in the M6 install-dialog pattern.

use std::path::{Path, PathBuf};

use egui::{Align2, Area, CornerRadius, Frame, Margin, Order, RichText, Stroke, Ui, vec2};
use forge_core::browser::BrowserPhase;

use super::{BrowserAction, BrowserOutput, BrowserPane};
use crate::theme::{Theme, font_medium, font_regular, font_semibold};

/// User-visible install plan for the pinned Chrome for Testing download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserInstallPlan {
    pub version: String,
    pub url: String,
    pub size: u64,
    pub dest: PathBuf,
    pub sha256: Option<String>,
}

/// Local install dialog state.
#[derive(Clone, Debug, Default)]
pub struct BrowserInstallDialog {
    pub dest: Option<PathBuf>,
    pub plan: Option<BrowserInstallPlan>,
    pub c_confirmed: bool,
    pub installing: bool,
    pub error: Option<String>,
}

/// Install surface derived from the browser phase. Pure table for tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserInstallState {
    NotInstalled,
    Installing { pct: u8 },
    Installed,
    Crashed { message: String },
}

/// Map service phase to install surface.
pub fn phase_to_install_state(phase: &BrowserPhase) -> BrowserInstallState {
    match phase {
        BrowserPhase::NotInstalled => BrowserInstallState::NotInstalled,
        BrowserPhase::Installing { pct } => BrowserInstallState::Installing { pct: *pct },
        BrowserPhase::Ready | BrowserPhase::Starting | BrowserPhase::Running { .. } => {
            BrowserInstallState::Installed
        }
        BrowserPhase::Crashed { message } => BrowserInstallState::Crashed {
            message: message.clone(),
        },
    }
}

/// Whether `dest` is on the system drive and needs the explicit confirm.
pub fn dest_needs_c_confirm(dest: &Path) -> bool {
    forge_paths::resolve::is_on_system_drive(dest)
}

/// Whether Install is enabled.
pub fn install_ready(dialog: &BrowserInstallDialog) -> bool {
    if dialog.installing {
        return false;
    }
    let Some(dest) = &dialog.dest else {
        return false;
    };
    if dialog.plan.is_none() {
        return false;
    }
    if dest_needs_c_confirm(dest) && !dialog.c_confirmed {
        return false;
    }
    true
}

/// Format compressed bytes as the plan copy does.
pub fn size_mb(size: u64) -> String {
    format!("{} MB", size.div_ceil(1024 * 1024))
}

fn row(ui: &mut Ui, theme: &Theme, label: &str, value: &str) {
    let c = theme.colors;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(font_regular(theme.text.meta))
                .color(c.text_muted),
        );
        ui.label(
            RichText::new(value)
                .font(font_regular(theme.text.dense))
                .color(c.text_2),
        );
    });
}

fn small_button(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    let c = theme.colors;
    ui.add_enabled(
        enabled,
        egui::Button::new(
            RichText::new(label)
                .font(font_medium(theme.text.dense))
                .color(if primary { c.primary_text } else { c.text_2 }),
        )
        .fill(if primary { c.primary_bg } else { c.surface })
        .stroke(Stroke::new(
            1.0,
            if primary {
                c.primary_bg
            } else {
                c.border_strong
            },
        ))
        .corner_radius(CornerRadius::same(theme.radii.r8)),
    )
}

/// Empty state shown when Chrome for Testing is absent.
pub fn show_not_installed(
    ui: &mut Ui,
    theme: &Theme,
    pane: &mut BrowserPane,
    out: &mut BrowserOutput,
) {
    let c = theme.colors;
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("Chrome for Testing is not installed")
                    .font(font_semibold(theme.text.page_title))
                    .color(c.text),
            );
            ui.add_space(theme.space.s8);
            ui.label(
                RichText::new("The agent browser downloads Chrome only when you ask, into a folder you choose.")
                    .font(font_regular(theme.text.base))
                    .color(c.text_muted),
            );
            ui.add_space(theme.space.s16);
            if small_button(ui, theme, "Install Chrome for Testing", true, true).clicked() {
                pane.install_open = true;
            }
        });
    });
    if pane.install_open {
        show_install_dialog(ui, theme, pane, out);
    }
}

/// Centred modal install dialog. It only collects confirmation; the port performs the install.
#[allow(deprecated)]
pub fn show_install_dialog(
    ui: &mut Ui,
    theme: &Theme,
    pane: &mut BrowserPane,
    out: &mut BrowserOutput,
) {
    let c = theme.colors;
    let screen = ui.ctx().input(|input| input.viewport_rect());
    Area::new(egui::Id::new(("browser_install_dialog", "dim")))
        .order(Order::Foreground)
        .show(ui.ctx(), |ui| {
            ui.painter().rect_filled(screen, 0.0, c.shadow);
        });
    Area::new(egui::Id::new("browser_install_dialog"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(c.surface_2)
                .stroke(Stroke::new(1.0, c.border_strong))
                .corner_radius(CornerRadius::same(theme.radii.r12))
                .inner_margin(Margin::same(theme.space.s18 as i8))
                .show(ui, |ui| {
                    ui.set_width(theme.sizes.ide_right_panel + theme.sizes.chip_dot_large);
                    ui.label(
                        RichText::new("Install Chrome for Testing")
                            .font(font_semibold(theme.text.base))
                            .color(c.text),
                    );
                    ui.add_space(theme.space.s4);
                    ui.label(
                        RichText::new("Chrome renders pages for the agent browser. It downloads once, only because you asked.")
                            .font(font_regular(theme.text.dense))
                            .color(c.text_muted),
                    );
                    ui.add_space(theme.space.s8);
                    let version = pane
                        .install
                        .plan
                        .as_ref()
                        .map(|plan| plan.version.clone())
                        .unwrap_or_else(|| "158.0.8127.107".to_owned());
                    row(ui, theme, "Version", &format!("{version} · Chrome for Testing"));
                    if let Some(plan) = &pane.install.plan {
                        row(ui, theme, "Download", &size_mb(plan.size));
                        row(ui, theme, "Source", &plan.url);
                    } else {
                        row(ui, theme, "Download", "…");
                        row(ui, theme, "Source", "storage.googleapis.com/chrome-for-testing-public");
                    }
                    ui.add_space(theme.space.s8);
                    let dest_text = pane
                        .install
                        .dest
                        .as_ref()
                        .map(|dest| dest.display().to_string())
                        .unwrap_or_else(|| "No folder chosen".to_owned());
                    row(ui, theme, "Install into", &dest_text);
                    ui.add_space(theme.space.s4);
                    if small_button(ui, theme, "Choose folder…", false, !pane.install.installing).clicked() {
                        out.actions.push(BrowserAction::PickInstallFolder);
                    }
                    if let Some(dest) = pane.install.dest.clone() {
                        if pane.install.plan.is_none()
                            && small_button(ui, theme, "Check this folder", false, !pane.install.installing).clicked()
                        {
                            out.actions.push(BrowserAction::InstallPlan { dest: dest.clone() });
                        }
                        if dest_needs_c_confirm(&dest) {
                            ui.add_space(theme.space.s8);
                            ui.label(
                                RichText::new("This folder is on the system drive (C:). Forge keeps tools out of C: unless you choose it.")
                                    .font(font_regular(theme.text.dense))
                                    .color(c.warn),
                            );
                            let mut confirmed = pane.install.c_confirmed;
                            ui.checkbox(
                                &mut confirmed,
                                RichText::new("I choose to install on the system drive")
                                    .font(font_regular(theme.text.dense))
                                    .color(c.text_2),
                            );
                            pane.install.c_confirmed = confirmed;
                        }
                    }
                    if pane.install.installing {
                        ui.add_space(theme.space.s8);
                        ui.add(egui::ProgressBar::new(0.0).animate(true).text(
                            RichText::new("Downloading and installing…")
                                .font(font_regular(theme.text.meta))
                                .color(c.text_muted),
                        ));
                    }
                    if let Some(error) = &pane.install.error {
                        ui.add_space(theme.space.s8);
                        ui.label(RichText::new(error).font(font_regular(theme.text.dense)).color(c.error));
                    }
                    ui.add_space(theme.space.s16);
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if small_button(ui, theme, "Install", true, install_ready(&pane.install)).clicked()
                                && let (Some(dest), Some(plan)) = (pane.install.dest.clone(), pane.install.plan.clone())
                            {
                                pane.install.installing = true;
                                out.actions.push(BrowserAction::Install {
                                    dest,
                                    version: plan.version,
                                    c_confirmed: pane.install.c_confirmed,
                                });
                            }
                            if small_button(ui, theme, "Cancel", false, !pane.install.installing).clicked() {
                                pane.install_open = false;
                            }
                        });
                    });
                });
        });
}

/// Centred progress state while the pinned browser download runs.
pub fn show_installing(ui: &mut Ui, theme: &Theme, pct: u8) {
    let c = theme.colors;
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("Installing Chrome for Testing")
                    .font(font_semibold(theme.text.page_title))
                    .color(c.text),
            );
            ui.add_space(theme.space.s12);
            ui.add(
                egui::ProgressBar::new(f32::from(pct) / 100.0).text(
                    RichText::new(format!("{pct}%"))
                        .font(font_regular(theme.text.dense))
                        .color(c.text_muted),
                ),
            );
        });
    });
}
