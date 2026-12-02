//! Command line of the `forge` binary.

use std::path::PathBuf;

use clap::Parser;

/// Frames rendered before a `--screenshot` is taken, unless `--exit-after-frames` says otherwise.
pub const DEFAULT_SCREENSHOT_FRAMES: u32 = 30;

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
    #[arg(long, value_name = "N", requires = "screenshot")]
    pub exit_after_frames: Option<u32>,

    /// Log level: error, warn, info, debug or trace.
    #[arg(long, value_name = "LEVEL", default_value = "info", value_parser = parse_log_level)]
    pub log_level: String,
}

impl Cli {
    /// Frames to render before exit: the flag, else 30 when `--screenshot` is set, else none.
    pub fn effective_exit_after_frames(&self) -> Option<u32> {
        self.exit_after_frames
            .or_else(|| self.screenshot.as_ref().map(|_| DEFAULT_SCREENSHOT_FRAMES))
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

    fn parse<const N: usize>(args: [&str; N]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(args)
    }

    #[test]
    fn exit_after_frames_zero_is_accepted() {
        let cli =
            parse(["forge", "--screenshot", "o.png", "--exit-after-frames", "0"]).expect("parse");
        assert_eq!(cli.exit_after_frames, Some(0));
        assert_eq!(cli.effective_exit_after_frames(), Some(0));
    }

    #[test]
    fn exit_after_frames_huge_value_bounds() {
        let max = parse([
            "forge",
            "--screenshot",
            "o.png",
            "--exit-after-frames",
            "4294967295",
        ])
        .expect("u32::MAX");
        assert_eq!(max.exit_after_frames, Some(u32::MAX));
        let err = parse([
            "forge",
            "--screenshot",
            "o.png",
            "--exit-after-frames",
            "4294967296",
        ])
        .expect_err("overflow");
        assert_eq!(err.kind(), ErrorKind::ValueValidation);
    }

    #[test]
    fn exit_after_frames_negative_or_garbage_is_rejected() {
        for bad in ["-1", "-5", "abc", "1.5", ""] {
            let args = ["forge", "--screenshot", "o.png", "--exit-after-frames", bad];
            assert!(parse(args).is_err(), "{bad:?} must be rejected");
        }
        let eq =
            parse(["forge", "--screenshot=o.png", "--exit-after-frames=-1"]).expect_err("negative");
        assert_eq!(eq.kind(), ErrorKind::ValueValidation);
    }

    #[test]
    fn exit_after_frames_requires_screenshot() {
        let err = parse(["forge", "--exit-after-frames", "5"]).expect_err("needs --screenshot");
        assert_eq!(err.kind(), ErrorKind::MissingRequiredArgument);
        let ok = parse(["forge", "--screenshot", "o.png", "--exit-after-frames", "5"])
            .expect("with screenshot");
        assert_eq!(ok.effective_exit_after_frames(), Some(5));
    }

    #[test]
    fn data_dir_with_spaces_is_one_value() {
        let cli = parse(["forge", "--data-dir", "My Data/forge data"]).expect("parse");
        assert_eq!(cli.data_dir, Some(PathBuf::from("My Data/forge data")));
        let eq = parse(["forge", "--data-dir=a b/c d"]).expect("parse");
        assert_eq!(eq.data_dir, Some(PathBuf::from("a b/c d")));
    }

    #[test]
    fn data_dir_without_value_is_an_error() {
        let err = parse(["forge", "--data-dir"]).expect_err("missing value");
        assert_eq!(err.kind(), ErrorKind::InvalidValue);
    }

    #[test]
    fn unknown_flag_is_a_clap_error() {
        let err = parse(["forge", "--bogus"]).expect_err("unknown flag");
        assert_eq!(err.kind(), ErrorKind::UnknownArgument);
        let err = parse(["forge", "positional"]).expect_err("no positionals");
        assert_eq!(err.kind(), ErrorKind::UnknownArgument);
    }

    #[test]
    fn log_level_is_case_insensitive_and_all_five_levels_work() {
        for level in ["error", "WARN", "Info", "debug", "TRACE"] {
            let cli = parse(["forge", "--log-level", level]).expect("parse");
            assert_eq!(cli.log_level, level.to_ascii_lowercase());
        }
    }
}
