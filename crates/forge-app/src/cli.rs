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
    #[arg(long, value_name = "LEVEL", default_value = "info", value_parser = parse_log_level)]
    pub log_level: String,
}

impl Cli {
    /// Frames to render before exit: the flag, else 30 when `--screenshot` is set, else none.
    // Used by main.rs once slice C wires it in; tests cover it now.
    #[allow(dead_code)]
    pub fn effective_exit_after_frames(&self) -> Option<u32> {
        self.exit_after_frames
            .or_else(|| self.screenshot.as_ref().map(|_| 30))
    }
}

/// Accept only the five level names (case-insensitive); returns the lowercase name.
fn parse_log_level(raw: &str) -> Result<String, String> {
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "error" | "warn" | "info" | "debug" | "trace" => Ok(lower),
        _ => Err(format!(
            "invalid log level {raw:?} (use error, warn, info, debug or trace)"
        )),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use clap::error::ErrorKind;

    use super::*;

    #[test]
    fn cli_parses_all_flags() {
        let cli = Cli::try_parse_from([
            "forge",
            "--data-dir",
            "data",
            "--screenshot",
            "out.png",
            "--exit-after-frames",
            "5",
            "--log-level",
            "DEBUG",
        ])
        .expect("parse");
        assert_eq!(cli.data_dir, Some(PathBuf::from("data")));
        assert_eq!(cli.screenshot, Some(PathBuf::from("out.png")));
        assert_eq!(cli.exit_after_frames, Some(5));
        assert_eq!(cli.log_level, "debug");
    }

    #[test]
    fn cli_screenshot_defaults_exit_after_frames_to_30() {
        // The default is applied where the flag is consumed (main.rs); the CLI keeps `None`
        // so "not given" stays distinguishable, and the default level is info.
        let cli = Cli::try_parse_from(["forge", "--screenshot", "out.png"]).expect("parse");
        assert_eq!(cli.exit_after_frames, None);
        assert_eq!(cli.effective_exit_after_frames(), Some(30));
        assert_eq!(cli.log_level, "info");
        let plain = Cli::try_parse_from(["forge"]).expect("parse");
        assert_eq!(plain.effective_exit_after_frames(), None);
    }

    #[test]
    fn cli_rejects_bad_log_level() {
        let err = Cli::try_parse_from(["forge", "--log-level", "loud"]).expect_err("must fail");
        assert_eq!(err.kind(), ErrorKind::ValueValidation);
    }
}
