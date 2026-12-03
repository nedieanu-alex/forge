//! Command line of the `forge` binary.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// Frames rendered before a `--screenshot` is taken, unless `--exit-after-frames` says otherwise.
pub const DEFAULT_SCREENSHOT_FRAMES: u32 = 30;

/// Forge: run AI coding agents as a team, locally.
#[derive(Debug, Parser)]
#[command(name = "forge", version, about)]
pub struct Cli {
    /// Forge data folder. Without it the saved choice is used, or you are asked in the app.
    #[arg(long, value_name = "PATH", global = true)]
    pub data_dir: Option<PathBuf>,

    /// Save a PNG of the first frames to this file, then exit.
    #[arg(long, value_name = "PNG")]
    pub screenshot: Option<PathBuf>,

    /// Frames to render before the screenshot is taken (default 30 with `--screenshot`).
    #[arg(long, value_name = "N", requires = "screenshot")]
    pub exit_after_frames: Option<u32>,

    /// Log level: error, warn, info, debug or trace.
    #[arg(long, value_name = "LEVEL", default_value = "info", value_parser = parse_log_level, global = true)]
    pub log_level: String,

    /// Without a subcommand the window opens.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Headless subcommands. None of them opens a window or asks a question.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run the background daemon for the data folder (or stop it with `--stop`).
    Daemon {
        /// Ask the running daemon to exit now.
        #[arg(long)]
        stop: bool,
    },
    /// Check the data folder, the daemon connection and the database.
    Doctor {
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Connect to the daemon and print one JSON line (diagnostic).
    #[command(hide = true)]
    Ping {
        /// Start the daemon if it is not running.
        #[arg(long)]
        spawn: bool,
        /// Publish one `ping` event with this text.
        #[arg(long, value_name = "TEXT")]
        publish: Option<String>,
    },
    /// Inspect or manage the local code index.
    Index {
        /// Index operation.
        #[command(subcommand)]
        command: IndexCommand,
    },
    /// Inspect or install the agent browser.
    Browser {
        /// Browser operation.
        #[command(subcommand)]
        command: BrowserCommand,
    },
    /// Serve the per-turn Hydra MCP endpoint on stdio. Engines start this hidden command.
    #[command(hide = true)]
    McpServe {
        /// Turn-scoped lead capability, as 32 hexadecimal characters.
        #[arg(long, value_name = "HEX")]
        cap: String,
        /// Comma-separated tool groups minted for this turn (internal).
        #[arg(long, value_name = "GROUPS")]
        tool_groups: String,
        /// Maximum seconds one subagent_wait call may wait.
        #[arg(long, value_name = "N", default_value_t = forge_mcp::DEFAULT_MAX_WAIT_S)]
        max_wait_s: u32,
    },
}

/// Agent-browser subcommands.
#[derive(Debug, Subcommand)]
pub enum BrowserCommand {
    /// Print daemon-wide browser install status as JSON.
    Status,
    /// Install the pinned Chrome for Testing into a user-chosen folder.
    Install {
        /// Chosen install parent folder. There is no default because the user chooses locations.
        #[arg(long, value_name = "DIR", required = true)]
        dest: PathBuf,
        /// Confirm that a destination on the system drive was intentional.
        #[arg(long)]
        confirm_system_drive: bool,
        /// Agent session the user approved this install for.
        #[arg(long, value_name = "ID")]
        session: Option<i64>,
    },
}

/// Code-index subcommands.
#[derive(Debug, Subcommand)]
pub enum IndexCommand {
    /// Print daemon-wide index status as JSON.
    Status,
    /// Install the pinned CodeGraph backend into a user-chosen folder.
    Install {
        /// Chosen install parent folder. There is no default because the user chooses locations.
        #[arg(long, value_name = "DIR", required = true)]
        dest: PathBuf,
        /// Confirm that a destination on the system drive was intentional.
        #[arg(long)]
        confirm_system_drive: bool,
    },
    /// Synchronize one project's index.
    Sync {
        /// Forge project id.
        #[arg(long, value_name = "ID")]
        project: i64,
    },
    /// Ask one natural-language question of the project index.
    Explore {
        /// Query text.
        query: String,
    },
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
        assert_eq!(err.kind(), ErrorKind::InvalidSubcommand);
    }

    #[test]
    fn subcommands_parse_and_globals_work_after_them() {
        let cli = parse(["forge", "daemon", "--stop", "--data-dir", "d"]).expect("daemon");
        assert!(matches!(cli.command, Some(Command::Daemon { stop: true })));
        assert_eq!(cli.data_dir, Some(PathBuf::from("d")));
        let cli = parse(["forge", "doctor", "--json", "--log-level", "warn"]).expect("doctor");
        assert!(matches!(cli.command, Some(Command::Doctor { json: true })));
        assert_eq!(cli.log_level, "warn");
        let cli = parse(["forge", "ping", "--spawn", "--publish", "x"]).expect("ping");
        match cli.command {
            Some(Command::Ping { spawn, publish }) => {
                assert!(spawn);
                assert_eq!(publish.as_deref(), Some("x"));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(parse(["forge"]).expect("plain").command.is_none());
    }

    #[test]
    fn mcp_serve_parses_cap_and_wait_limit() {
        let cli = parse([
            "forge",
            "mcp-serve",
            "--data-dir",
            "data",
            "--cap",
            "0123456789abcdef0123456789abcdef",
            "--tool-groups",
            "heads,index",
            "--max-wait-s",
            "42",
        ])
        .expect("mcp-serve");
        match cli.command {
            Some(Command::McpServe {
                cap, max_wait_s, ..
            }) => {
                assert_eq!(cap, "0123456789abcdef0123456789abcdef");
                assert_eq!(max_wait_s, 42);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(cli.data_dir, Some(PathBuf::from("data")));

        let default = parse([
            "forge",
            "mcp-serve",
            "--cap",
            "0123456789abcdef0123456789abcdef",
            "--tool-groups",
            "index",
        ])
        .expect("default wait");
        match default.command {
            Some(Command::McpServe { max_wait_s, .. }) => {
                assert_eq!(max_wait_s, forge_mcp::DEFAULT_MAX_WAIT_S);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn cli_browser_install_has_no_default_dest() {
        let err = parse(["forge", "browser", "install"]).expect_err("dest is required");
        assert_eq!(err.kind(), ErrorKind::MissingRequiredArgument);
        let cli = parse([
            "forge",
            "browser",
            "install",
            "--dest",
            "chosen",
            "--session",
            "7",
        ])
        .expect("install parses");
        match cli.command {
            Some(Command::Browser {
                command:
                    BrowserCommand::Install {
                        dest,
                        confirm_system_drive,
                        session,
                    },
            }) => {
                assert_eq!(dest, PathBuf::from("chosen"));
                assert!(!confirm_system_drive);
                assert_eq!(session, Some(7));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn index_cli_install_requires_dest() {
        let err = parse(["forge", "index", "install"]).expect_err("dest is required");
        assert_eq!(err.kind(), ErrorKind::MissingRequiredArgument);

        let cli = parse([
            "forge",
            "index",
            "install",
            "--dest",
            "G:/Forge/tools",
            "--confirm-system-drive",
        ])
        .expect("install parses");
        match cli.command {
            Some(Command::Index {
                command:
                    IndexCommand::Install {
                        dest,
                        confirm_system_drive,
                    },
            }) => {
                assert_eq!(dest, PathBuf::from("G:/Forge/tools"));
                assert!(confirm_system_drive);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn log_level_is_case_insensitive_and_all_five_levels_work() {
        for level in ["error", "WARN", "Info", "debug", "TRACE"] {
            let cli = parse(["forge", "--log-level", level]).expect("parse");
            assert_eq!(cli.log_level, level.to_ascii_lowercase());
        }
    }
}
