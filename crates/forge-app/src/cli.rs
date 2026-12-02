//! Command line of the `forge` binary.

use std::path::PathBuf;

use clap::Parser;

/// Forge: run AI coding agents as a team, locally.
#[derive(Debug, Parser)]
#[command(name = "forge", version, about)]
pub struct Cli {
    /// Forge data folder. Without it nothing is written to disk (logs go to stderr only).
    #[arg(long, value_name = "PATH")]
    pub data_dir: Option<PathBuf>,

    /// Save a PNG of the first frames to this file, then exit.
    #[arg(long, value_name = "PNG")]
    pub screenshot: Option<PathBuf>,

    /// Frames to render before the screenshot is taken (default 30 with `--screenshot`).
    #[arg(long, value_name = "N")]
    pub exit_after_frames: Option<u32>,

    /// Log level: error, warn, info, debug or trace.
    #[arg(long, value_name = "LEVEL", default_value = "info")]
    pub log_level: String,
}
