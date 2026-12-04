//! egui app: shell, title bar, activity bar, panels, theme and icons.

pub mod agent;
pub mod browser;
pub mod chrome;
pub mod composer;
pub mod copy;
pub mod drive;
pub mod editor;
pub mod heads;
pub mod heads_panel;
pub mod icons;
pub mod ide;
pub mod index_chip;
pub mod index_install;
pub mod popups;
pub mod project_menu;
pub mod sample;
pub mod sessions;
pub mod shell;
pub mod status_bar;
pub mod syntax;
pub mod theme;
pub mod title_bar;
pub mod transcript;

pub use shell::{AppKind, Shell, ShellOutput};
pub use theme::{AnsiColors, Colors, Radii, Sizes, Spacing, SyntaxColors, TextSizes, Theme};
pub use title_bar::{TitleBarInput, TitleBarOutput, title_bar};
