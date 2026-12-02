//! egui app: shell, title bar, activity bar, panels, theme and icons.

pub mod shell;
pub mod theme;
pub mod title_bar;

pub use shell::{AppKind, Shell, ShellOutput};
pub use theme::{Colors, Radii, Sizes, Spacing, TextSizes, Theme};
pub use title_bar::{TitleBarOutput, title_bar};
