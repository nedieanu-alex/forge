//! `forge doctor`: where the data folder is, whether the daemon answers, whether the database
//! is healthy. It never asks a question, never starts the daemon and never creates the database.

use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context as _;
use forge_daemon::client::{Client, ClientError};
use forge_paths::DataDir;
use forge_paths::resolve::{self, DataDirSource};
use forge_store::SqliteStore;
use serde::Serialize;

/// How long doctor waits for the daemon to answer.
const IPC_TIMEOUT: Duration = Duration::from_secs(5);

/// Everything doctor found.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    /// Data folder and pointer file.
    pub paths: PathsSection,
    /// The daemon connection.
    pub ipc: IpcSection,
    /// The database.
    pub store: StoreSection,
}

/// Where Forge keeps things.
#[derive(Debug, Clone, Serialize)]
pub struct PathsSection {
    /// The data folder.
    pub data_dir: String,
    /// `flag`, `pointer` or `default`.
    pub source: String,
    /// The folder holding `forge.exe`.
    pub exe_dir: String,
    /// The pointer file (may not exist).
    pub pointer_file: String,
    /// The data folder is on the system drive (C:).
    pub on_system_drive: bool,
    /// The database file.
    pub db: String,
}

/// The daemon connection.
#[derive(Debug, Clone, Serialize)]
pub struct IpcSection {
    /// The pipe name or socket path.
    pub endpoint: String,
    /// `running`, `not running` or `error`.
    pub state: String,
    /// The daemon's process id when running.
    pub pid: Option<u32>,
    /// Connected clients (including doctor) when running.
    pub clients: Option<u32>,
    /// Why it is in error.
    pub detail: Option<String>,
}

/// The database.
#[derive(Debug, Clone, Serialize)]
pub struct StoreSection {
    /// The file exists.
    pub exists: bool,
    /// Schema version in the file.
    pub schema_version: u32,
    /// Highest version this build supports.
    pub supported: u32,
    /// For example `wal`.
    pub journal_mode: String,
    /// `PRAGMA quick_check` said ok.
    pub quick_check_ok: bool,
    /// Why it could not be read.
    pub error: Option<String>,
}

impl DoctorReport {
    /// Everything is fine: the daemon answers and the database is current and healthy.
    pub fn is_ok(&self) -> bool {
        self.ipc.state == "running"
            && self.store.error.is_none()
            && self.store.exists
            && self.store.quick_check_ok
            && self.store.schema_version == self.store.supported
    }

    /// The report as readable lines.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let yes_no = |b: bool| if b { "yes" } else { "no" };
        let _ = writeln!(out, "paths");
        let _ = writeln!(
            out,
            "  data folder   {} ({})",
            self.paths.data_dir, self.paths.source
        );
        let _ = writeln!(
            out,
            "  on C:         {}",
            yes_no(self.paths.on_system_drive)
        );
        let _ = writeln!(out, "  exe folder    {}", self.paths.exe_dir);
        let _ = writeln!(out, "  pointer file  {}", self.paths.pointer_file);
        let _ = writeln!(out, "  database      {}", self.paths.db);
        let _ = writeln!(out, "ipc");
        let _ = writeln!(out, "  endpoint      {}", self.ipc.endpoint);
        let _ = writeln!(out, "  daemon        {}", self.ipc.state);
        if let Some(pid) = self.ipc.pid {
            let _ = writeln!(out, "  daemon pid    {pid}");
        }
        if let Some(clients) = self.ipc.clients {
            let _ = writeln!(out, "  clients       {clients}");
        }
        if let Some(detail) = &self.ipc.detail {
            let _ = writeln!(out, "  detail        {detail}");
        }
        let _ = writeln!(out, "store");
        let _ = writeln!(out, "  file exists   {}", yes_no(self.store.exists));
        let _ = writeln!(
            out,
            "  schema        {} (supported {})",
            self.store.schema_version, self.store.supported
        );
        let _ = writeln!(out, "  journal mode  {}", self.store.journal_mode);
        let _ = writeln!(out, "  quick check   {}", yes_no(self.store.quick_check_ok));
        if let Some(error) = &self.store.error {
            let _ = writeln!(out, "  error         {error}");
        }
        let _ = writeln!(
            out,
            "result: {}",
            if self.is_ok() { "ok" } else { "problems" }
        );
        out
    }
}

/// Check everything and print the report. Exit 0 when all is well, 1 otherwise.
pub fn run_doctor(flag: Option<&Path>, json: bool) -> anyhow::Result<ExitCode> {
    let report = build_report(flag)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", report.to_text());
    }
    Ok(if report.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Gather the report. Fails only when there is no data folder to look at.
pub fn build_report(flag: Option<&Path>) -> anyhow::Result<DoctorReport> {
    let exe = resolve::exe_dir().context("cannot find the folder of forge.exe")?;
    let default = resolve::default_data_dir().context("cannot find the default data folder")?;
    build_report_with(flag, &exe, &default)
}

fn build_report_with(
    flag: Option<&Path>,
    exe: &Path,
    default: &Path,
) -> anyhow::Result<DoctorReport> {
    let found = resolve::resolve_or_default(flag, exe, default)
        .context("cannot resolve the data folder")?;
    let source = match found.source {
        DataDirSource::Flag => "flag",
        DataDirSource::Pointer => "pointer",
        DataDirSource::Default => "default",
    };
    let data = found.dir;
    let paths = PathsSection {
        data_dir: data.root().display().to_string(),
        source: source.into(),
        exe_dir: exe.display().to_string(),
        pointer_file: exe.join(resolve::POINTER_FILE_NAME).display().to_string(),
        on_system_drive: resolve::is_on_system_drive(data.root()),
        db: data.db_path().display().to_string(),
    };
    Ok(DoctorReport {
        ipc: check_ipc(&data),
        store: check_store(&data),
        paths,
    })
}

fn check_store(data: &DataDir) -> StoreSection {
    match SqliteStore::inspect(&data.db_path()) {
        Ok(health) => StoreSection {
            exists: health.exists,
            schema_version: health.schema_version,
            supported: health.supported,
            journal_mode: health.journal_mode,
            quick_check_ok: health.quick_check_ok,
            error: None,
        },
        Err(err) => StoreSection {
            exists: data.db_path().is_file(),
            schema_version: 0,
            supported: 0,
            journal_mode: String::new(),
            quick_check_ok: false,
            error: Some(err.to_string()),
        },
    }
}

fn check_ipc(data: &DataDir) -> IpcSection {
    let endpoint = match data.ipc_endpoint() {
        Ok(forge_paths::IpcEndpoint::Pipe(name)) => name,
        Ok(forge_paths::IpcEndpoint::Socket(path)) => path.display().to_string(),
        Err(err) => {
            return IpcSection {
                endpoint: String::new(),
                state: "error".into(),
                pid: None,
                clients: None,
                detail: Some(err.to_string()),
            };
        }
    };
    let section = |state: &str, pid, clients, detail| IpcSection {
        endpoint: endpoint.clone(),
        state: state.into(),
        pid,
        clients,
        detail,
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => return section("error", None, None, Some(err.to_string())),
    };
    let answer = runtime.block_on(async {
        let client = Client::connect(data, "forge-doctor").await?;
        let status = tokio::time::timeout(IPC_TIMEOUT, client.status())
            .await
            .map_err(|_| ClientError::Timeout)??;
        Ok::<_, ClientError>(status)
    });
    match answer {
        Ok(status) => section("running", Some(status.pid), Some(status.clients), None),
        Err(ClientError::NotRunning) => section("not running", None, None, None),
        Err(err) => section("error", None, None, Some(err.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(running: bool, schema: u32) -> DoctorReport {
        DoctorReport {
            paths: PathsSection {
                data_dir: "D".into(),
                source: "flag".into(),
                exe_dir: "E".into(),
                pointer_file: "E/forge-data-dir.txt".into(),
                on_system_drive: false,
                db: "D/forge.db".into(),
            },
            ipc: IpcSection {
                endpoint: "pipe".into(),
                state: if running { "running" } else { "not running" }.into(),
                pid: running.then_some(7),
                clients: running.then_some(1),
                detail: None,
            },
            store: StoreSection {
                exists: true,
                schema_version: schema,
                supported: 1,
                journal_mode: "wal".into(),
                quick_check_ok: true,
                error: None,
            },
        }
    }

    #[test]
    fn doctor_without_a_flag_or_pointer_uses_the_default() {
        let test_exe = std::env::current_exe().expect("test exe");
        let root = test_exe
            .parent()
            .expect("deps dir")
            .join("forge-doctor-default");
        let _ = std::fs::remove_dir_all(&root);
        let exe = root.join("exe");
        std::fs::create_dir_all(&exe).expect("exe");
        let default = root.join("default");
        let report = build_report_with(None, &exe, &default).expect("report");
        assert_eq!(report.paths.source, "default");
        assert_eq!(report.paths.data_dir, default.display().to_string());
        assert!(!exe.join(resolve::POINTER_FILE_NAME).exists());
    }

    #[test]
    fn ok_needs_daemon_up_and_current_schema() {
        assert!(sample(true, 1).is_ok());
        assert!(!sample(false, 1).is_ok(), "daemon down is a problem");
        assert!(!sample(true, 0).is_ok(), "old schema is a problem");
    }

    #[test]
    fn text_names_every_section_and_the_result() {
        let text = sample(true, 1).to_text();
        for needle in ["paths", "ipc", "store", "daemon pid    7", "result: ok"] {
            assert!(text.contains(needle), "{needle} missing in {text}");
        }
        assert!(sample(false, 1).to_text().contains("result: problems"));
    }

    #[test]
    fn json_has_the_three_sections() {
        let value = serde_json::to_value(sample(true, 1)).expect("json");
        for key in ["paths", "ipc", "store"] {
            assert!(value.get(key).is_some(), "{key}");
        }
        assert_eq!(value["ipc"]["pid"], 7);
    }
}
