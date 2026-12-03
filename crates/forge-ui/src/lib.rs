//! egui app: shell, title bar, activity bar, panels, theme and icons.

pub mod agent;
pub mod chrome;
pub mod copy;
pub mod icons;
pub mod project_menu;
pub mod sample;
pub mod shell;
pub mod theme;
pub mod title_bar;
pub mod transcript;

pub use shell::{AppKind, Shell, ShellOutput};
pub use theme::{Colors, Radii, Sizes, Spacing, SyntaxColors, TextSizes, Theme};
pub use title_bar::{TitleBarInput, TitleBarOutput, title_bar};
