# M1 — Paths, storage, daemon: plan

Author: architect · 2026-12-02 · Status: **draft, awaiting the user's answers in §9**

## 1. Goal and acceptance criteria

Goal: Forge can find its data folder (flag → pointer file → native folder picker), fence every child process (env + hidden console), record installs, spot new C:/home entries, keep state in SQLite, and run a console-less daemon that outlives the window and talks to clients over a token-checked local pipe/socket. `forge doctor` reports on all of it.

ROADMAP M1, verbatim:
- `forge-paths`: data folder (asked on first run, stored in a tiny pointer file next to the exe), project `.forge/` layout, `ProcessFence`, `InstallMap`, C:/home watch.
- `forge-store` (`Store` trait + SQLite/rusqlite, migrations, WAL). `forge-core` types. `forge-daemon` with IPC (named pipe / Unix socket + token), event hub with replay, single instance.
- `forge doctor` (paths, IPC, store).
- **Accept:** unit + integration tests for fence env, install map, C: watch (temp dirs), store migrations; UI ↔ daemon round-trip test; daemon survives UI restart.

Criterion → proof:

| Criterion | Test (slice) |
|---|---|
| fence env | `fence_sets_every_var_inside_project`, `fence_keeps_toolchain_home_if_set` (A) |
| no console window (user requirement) | `fenced_grandchild_console_is_not_visible`, `no_source_uses_detached_process` (A) |
| install map | `install_map_*` (A) |
| C: watch (temp dirs) | `cwatch_*` (A) |
| store migrations | `migrate_*` (B) |
| UI ↔ daemon round trip | `client_server_roundtrip_in_process` (C), `ping_spawns_daemon_and_round_trips` (D) |
| daemon survives UI restart | `daemon_survives_spawner_exit` (D) |
| doctor | `doctor_json_reports_paths_ipc_store` (D) |

Not in M1: any new UI (no canvas exists for it; the window looks the same), tray, engines, InstallMap **Move** (needs the Settings › Tools UI, M8), event retention.

## 2. Design in one page

**Data folder resolution** (forge-paths `resolve`): `--data-dir` > pointer file `forge-data-dir.txt` in the exe's folder (dev: `G:\Forge\target\debug\`) > ask. Ask = `rfd::FileDialog::pick_folder` on the main thread before eframe starts, titled "Choose Forge's data folder (settings, database, logs)", starting at the old pointer target if it vanished. Picked → pointer written atomically (tmp + rename in the exe folder). Cancel → exit 0, nothing written. `--data-dir` never writes the pointer (tests stay clean). CLI subcommands (`daemon`, `doctor`, `ping`) never prompt: no flag and no pointer → error exit 1.

**Data folder layout:** `forge.db` (+wal/shm), `logs/`, `ipc/{token, daemon.lock, forge.sock(macOS)}`, `installs.json`, `tmp/`, `cache/`, `tools/`.

**Project layout:** `<project>/.forge/{tools,cache,tmp,browser,android,index}` plus `.forge/.gitignore` containing `*` (the project's own `.gitignore` is not touched).

**ProcessFence** (Windows): every child gets `CREATE_NO_WINDOW` → it owns a console with no window, and every console grandchild that does not ask for a new console inherits that hidden console. `DETACHED_PROCESS` is banned (a detached child has no console, so each console grandchild allocates a new *visible* one). ConPTY is kept for the M5 terminal only. Env: the LOCAL-FIRST list, each var pointed into `.forge/` (or the data folder for non-project tools); `XDG_*` only under `cfg(unix)`. `std::process::Command::creation_flags` replaces flags, so the fence is the only code that sets them.

**Daemon:** `forge daemon --data-dir D` is the same GUI-subsystem exe (no console). The UI (and `forge ping`) connect, or spawn it via `forge_paths::os::spawn_background`: Windows `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB`, retried without breakaway if the parent job forbids it; macOS `process_group(0)`. stdio null, std handles of the spawner made non-inheritable first (otherwise a caller reading the spawner's stdout hangs until the daemon exits), cwd = data folder, `TEMP`/`TMP` = `D/tmp`. No job object ties it to the UI. Single instance = `std::fs::File::try_lock` on `ipc/daemon.lock` (+ `first_pipe_instance(true)` on Windows).

**IPC:** tokio only (`tokio::net::windows::named_pipe`, `tokio::net::UnixListener`). No TCP. Pipe name `\\.\pipe\forge-<16 hex FNV-1a-64 of the lowercased data path>`; socket `D/ipc/forge.sock` (0600; error if > 103 bytes). Frames: NDJSON, max 16 MiB per line. First client frame must be `Hello{token}` within 2 s; token = 32 random bytes (getrandom) hex in `ipc/token`, created by the daemon, compared in constant time, never logged (Debug redacts). Remote pipe clients rejected (`reject_remote_clients`, tokio default).

**Event hub:** `publish` = append to store, then broadcast, under one async mutex (store seq order == broadcast order). `subscribe(after)` = subscribe to broadcast first, replay `events_after(after)` from the store, then live events with `seq > last_replayed`; on `Lagged` re-read from the store. Store calls go through `spawn_blocking`.

**Store:** rusqlite (bundled). On open: `journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`, `temp_store=MEMORY` (so SQLite never writes temp files into the OS temp on C:). Migrations = ordered `&[Migration]`, version in `PRAGMA user_version`, each in its own transaction; DB newer than the binary → `StoreError::TooNew`.

**Console attach for CLI:** `forge doctor|ping|--help|--version` and clap errors call `os::attach_parent_console_for_cli()`, which does nothing if stdout is already valid (redirected/piped), else `AttachConsole(ATTACH_PARENT_PROCESS)`. The UI and the daemon never attach (attaching would tie the daemon to a terminal's close event).

**UI in M1:** after resolving the data folder, a background thread runs `connect_or_spawn` and logs the result. No visible change. `--screenshot` runs do not start the daemon.

**FFI:** all Win32 calls live in `crates/forge-paths/src/os.rs`, the only `#[allow(unsafe_code)]` module (reason: AttachConsole, GetStdHandle, SetHandleInformation, GetConsoleWindow, IsWindowVisible have no safe std equivalent). Each fn has a `cfg(not(windows))` twin.

## 3. Root `Cargo.toml` additions (add once, before the slices)

```toml
# [workspace.dependencies]
tokio = { version = "1.54.1", default-features = false, features = ["rt-multi-thread", "net", "io-util", "sync", "macros", "time"] }  # MIT; already in Cargo.lock
rusqlite = { version = "0.43.0", features = ["bundled"] }   # MIT (libsqlite3-sys MIT; SQLite public domain, compiled in). MSRV 1.89
serde = { version = "1.0.229", features = ["derive"] }      # MIT OR Apache-2.0; already in lock
serde_json = "1.0.154"                                       # MIT OR Apache-2.0
getrandom = "0.4.3"                                          # MIT OR Apache-2.0; already in lock
windows-sys = { version = "0.61.2", features = ["Win32_Foundation", "Win32_System_Console", "Win32_System_Threading", "Win32_UI_WindowsAndMessaging"] }  # MIT OR Apache-2.0; already in lock
rfd = { version = "0.18.0", default-features = false }      # MIT; MSRV 1.92. Used only on Windows/macOS (no gtk/portal features)
insta = { version = "1.49.0", features = ["json"] }         # Apache-2.0; dev-dependency only
forge-core = { path = "crates/forge-core" }
forge-store = { path = "crates/forge-store" }
forge-daemon = { path = "crates/forge-daemon" }
```

Per-crate deps (set in slice 0):
- `forge-core`: serde, serde_json, thiserror; dev: insta.
- `forge-paths`: thiserror, serde, serde_json; `[target.'cfg(windows)'.dependencies] windows-sys`.
- `forge-store`: forge-core, rusqlite, serde_json, thiserror; dev: insta.
- `forge-daemon`: forge-core, forge-paths, forge-store, tokio, serde, serde_json, getrandom, thiserror, tracing.
- `forge-app`: + forge-core, forge-store, forge-daemon, tokio, serde_json; `[target.'cfg(any(windows, target_os = "macos"))'.dependencies] rfd`; dev: insta.

Rejected: `interprocess` (tokio has both transports), `notify` (CC0-1.0, not in deny.toml; polling diff is enough), `uuid`/`chrono` (rowids + unix ms suffice), `tempfile` (tests use `CARGO_TARGET_TMPDIR`), `refinery`/`sqlx` (a 30-line migrator suffices).

## 4. Public API per crate (signatures only)

### forge-core (`src/lib.rs`, `src/ipc.rs`)
```rust
pub type UnixMs = i64;
pub fn now_ms() -> UnixMs;
// all: Debug, Clone, Copy where possible, PartialEq, Eq, Hash, Serialize, Deserialize, #[serde(transparent)] for ids
pub struct ProjectId(pub i64);
pub struct SessionId(pub i64);
pub struct EventSeq(pub u64);                 // + Ord
pub struct Topic(String);
impl Topic { pub fn new(s: impl Into<String>) -> Self; pub fn as_str(&self) -> &str;
             pub fn daemon() -> Self; pub fn project(id: ProjectId) -> Self; pub fn session(id: SessionId) -> Self; }
pub struct Project { pub id: ProjectId, pub root: PathBuf, pub name: String, pub created_at_ms: UnixMs }
pub struct Session { pub id: SessionId, pub project: ProjectId, pub title: String, pub created_at_ms: UnixMs }
pub struct NewEvent { pub topic: Topic, pub kind: String, pub payload: serde_json::Value }
pub struct Event { pub seq: EventSeq, pub at_ms: UnixMs, pub topic: Topic, pub kind: String, pub payload: serde_json::Value }

pub mod ipc {
    pub const PROTOCOL_VERSION: u32 = 1;
    pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
    pub const HELLO_TIMEOUT_MS: u64 = 2_000;
    pub type RequestId = u64;
    pub type SubId = u64;
    #[serde(tag = "t", rename_all = "snake_case")]
    pub enum ClientMsg { Hello { token: String, protocol: u32, client: String }, Request { id: RequestId, req: Request } }
    #[serde(tag = "op", rename_all = "snake_case")]
    pub enum Request { Ping, Status, Publish { event: NewEvent }, Subscribe { after: Option<EventSeq>, topic: Option<Topic> }, Unsubscribe { sub: SubId }, Shutdown }
    #[serde(tag = "t", rename_all = "snake_case")]
    pub enum ServerMsg { Welcome { protocol: u32, daemon_pid: u32 }, Response { id: RequestId, result: Result<Reply, IpcError> }, Event { sub: SubId, event: Event }, Bye { reason: IpcError } }
    pub enum Reply { Pong, Status(DaemonStatus), Published { seq: EventSeq }, Subscribed { sub: SubId }, Unsubscribed, ShuttingDown }
    pub struct DaemonStatus { pub pid: u32, pub started_at_ms: UnixMs, pub data_dir: PathBuf, pub schema_version: u32, pub clients: u32, pub last_seq: Option<EventSeq> }
    pub struct IpcError { pub code: IpcErrorCode, pub message: String }   // + thiserror Display
    pub enum IpcErrorCode { BadToken, BadProtocol, HelloRequired, FrameTooLarge, BadRequest, Store, Internal }
}
```

### forge-paths
```rust
// lib.rs (existing DataDir kept; new accessors)
impl DataDir {
    pub fn db_path(&self) -> PathBuf;                         // <root>/forge.db
    pub fn ipc_dir(&self) -> Result<PathBuf, PathsError>;    // created
    pub fn token_path(&self) -> PathBuf;                      // <root>/ipc/token
    pub fn lock_path(&self) -> PathBuf;                       // <root>/ipc/daemon.lock
    pub fn ipc_endpoint(&self) -> Result<IpcEndpoint, PathsError>;
    pub fn installs_path(&self) -> PathBuf;                   // <root>/installs.json
    pub fn tmp_dir(&self) -> Result<PathBuf, PathsError>;    // created
    pub fn cache_dir(&self) -> Result<PathBuf, PathsError>;  // created
    pub fn tools_dir(&self) -> Result<PathBuf, PathsError>;  // created
}
pub enum IpcEndpoint { Pipe(String), Socket(PathBuf) }       // Pipe on Windows, Socket on unix
// new PathsError variants: Pointer{path, source: io::Error}, SocketPathTooLong(PathBuf), NotAbsolute(PathBuf),
//   OutsideAllowedRoots(PathBuf), InstallMap{path, source: serde_json::Error}, Io{path, source: io::Error}

// resolve.rs
pub const POINTER_FILE_NAME: &str = "forge-data-dir.txt";
pub enum DataDirSource { Flag, Pointer, Picked }
pub struct Resolved { pub dir: DataDir, pub source: DataDirSource }
pub fn exe_dir() -> Result<PathBuf, PathsError>;
pub fn read_pointer(exe_dir: &Path) -> Result<Option<PathBuf>, PathsError>;   // empty/garbage → Ok(None)
pub fn write_pointer(exe_dir: &Path, data: &DataDir) -> Result<(), PathsError>; // tmp + rename
pub fn resolve_no_prompt(flag: Option<&Path>, exe_dir: &Path) -> Result<Option<Resolved>, PathsError>;
pub fn resolve_or_ask(flag: Option<&Path>, exe_dir: &Path,
                      ask: impl FnOnce(Option<&Path>) -> Option<PathBuf>) -> Result<Option<Resolved>, PathsError>; // None = cancelled

// os.rs  — the only #[allow(unsafe_code)] module
pub enum ConsoleState { Absent, Hidden, Visible }
pub fn console_state() -> ConsoleState;                       // non-Windows: Absent
pub fn attach_parent_console_for_cli() -> bool;               // non-Windows: true, no-op
pub fn hide_child_console(cmd: &mut std::process::Command);   // Windows: creation_flags(CREATE_NO_WINDOW); else no-op
pub fn spawn_background(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child>;
#[cfg(windows)] pub const CHILD_CREATION_FLAGS: u32;          // == CREATE_NO_WINDOW
#[cfg(windows)] pub const BACKGROUND_CREATION_FLAGS: u32;     // NO_WINDOW | NEW_PROCESS_GROUP (| BREAKAWAY tried first)

// project.rs
pub struct ProjectDirs { /* root */ }
impl ProjectDirs {
    pub fn open(root: &Path) -> Result<Self, PathsError>;     // must exist and be a folder; absolutized
    pub fn ensure(&self) -> Result<(), PathsError>;           // creates .forge/* and .forge/.gitignore ("*"); idempotent
    pub fn root(&self) -> &Path; pub fn forge_dir(&self) -> PathBuf;
    pub fn tools(&self) -> PathBuf; pub fn cache(&self) -> PathBuf; pub fn tmp(&self) -> PathBuf;
    pub fn browser(&self) -> PathBuf; pub fn android(&self) -> PathBuf; pub fn index(&self) -> PathBuf;
}

// fence.rs
pub const FENCED_VARS: &[&str];        // LOCAL-FIRST list; XDG_* only cfg(unix)
pub const KEEP_IF_SET: &[&str];        // ["CARGO_HOME", "RUSTUP_HOME", "ANDROID_SDK_ROOT"] — pending Q1
pub struct ProcessFence { /* root: PathBuf, vars: Vec<(&'static str, PathBuf)> */ }
impl ProcessFence {
    pub fn for_project(project: &ProjectDirs) -> Result<Self, PathsError>;          // reads std::env for KEEP_IF_SET
    pub fn for_project_with(project: &ProjectDirs, parent_env: &dyn Fn(&str) -> Option<OsString>) -> Result<Self, PathsError>;
    pub fn for_data(data: &DataDir) -> Result<Self, PathsError>;
    pub fn for_data_with(data: &DataDir, parent_env: &dyn Fn(&str) -> Option<OsString>) -> Result<Self, PathsError>;
    pub fn vars(&self) -> &[(&'static str, PathBuf)];
    pub fn command(&self, program: impl AsRef<OsStr>) -> std::process::Command;     // env + cwd + hidden console; creates target folders
    pub fn apply(&self, cmd: &mut std::process::Command);
}
// var → folder (project): CARGO_HOME tools/cargo, RUSTUP_HOME tools/rustup, npm_config_cache cache/npm,
// npm_config_prefix tools/npm, PIP_CACHE_DIR cache/pip, PIPX_HOME tools/pipx, UV_CACHE_DIR cache/uv,
// GRADLE_USER_HOME cache/gradle, ANDROID_SDK_ROOT android/sdk, ANDROID_AVD_HOME android/avd,
// PLAYWRIGHT_BROWSERS_PATH browser/playwright, TEMP+TMP tmp, XDG_CACHE_HOME cache/xdg,
// XDG_DATA_HOME tools/xdg-data, XDG_CONFIG_HOME tools/xdg-config. for_data: same names under the data folder.
// Engine config-dir vars are M2.

// install_map.rs  (JSON file, atomic write; forge-paths has no store dependency)
pub enum InstalledBy { User, Forge, Agent { session: String } }
pub struct NewInstall { pub name: String, pub version: Option<String>, pub path: PathBuf,
                        pub installed_by: InstalledBy, pub project_root: Option<PathBuf>, pub user_chosen_location: bool }
pub struct InstallRecord { pub name: String, pub version: Option<String>, pub path: PathBuf, pub size_bytes: u64,
                           pub installed_by: InstalledBy, pub installed_at_ms: i64 }
pub struct InstallMap { /* file, entries */ }
impl InstallMap {
    pub fn open(data: &DataDir) -> Result<Self, PathsError>;                // missing file → empty
    pub fn record(&mut self, new: NewInstall) -> Result<&InstallRecord, PathsError>; // upsert by (name, path); size by walking; rejects paths outside data root / project_root unless user_chosen_location
    pub fn list(&self) -> &[InstallRecord];
    pub fn forget(&mut self, name: &str, path: &Path) -> Result<bool, PathsError>;
    pub fn remove(&mut self, name: &str, path: &Path) -> Result<bool, PathsError>; // deletes files, then forgets
    pub fn refresh_sizes(&mut self) -> Result<(), PathsError>;
}

// cwatch.rs  (listing + mtime, never hashes; never fails — unreadable entries are skipped and counted)
pub struct WatchRoot { pub path: PathBuf, pub depth: u8 }
pub struct WatchRoots { /* Vec<WatchRoot>, excluded: Vec<PathBuf> */ }
impl WatchRoots {
    pub fn system() -> Self;   // Win: %AppData% d2, %LocalAppData% d2, %UserProfile% d1, %ProgramData% d1; macOS: ~/Library d2, ~/.cache, ~/.config, ~/.local d1
    pub fn new(roots: Vec<WatchRoot>) -> Self;
    pub fn excluding(self, paths: impl IntoIterator<Item = PathBuf>) -> Self;   // data folder, project folders
}
pub struct Snapshot { /* BTreeMap<PathBuf, (is_dir, mtime)>, skipped: u32 */ }
pub fn snapshot(roots: &WatchRoots) -> Snapshot;
pub enum ChangeKind { Created, Modified, Removed }
pub struct Change { pub path: PathBuf, pub kind: ChangeKind }
impl Snapshot { pub fn diff(&self, after: &Snapshot, noise: &Noise) -> Vec<Change>; pub fn len(&self) -> usize; pub fn skipped(&self) -> u32; }
pub struct Noise { /* patterns */ }
impl Noise { pub fn builtin() -> Self;  // include_str!("cwatch_noise.txt"): GPU caches, registry hive, IconCache — app-relevant subset of scripts/c-watch-noise.txt, same TAB format
             pub fn parse(text: &str) -> Self; pub fn is_noise(&self, path: &Path, kind: ChangeKind) -> bool; }
```

### forge-store
```rust
// lib.rs (slice 0)
pub trait Store: Send + Sync + 'static {
    fn schema_version(&self) -> Result<u32, StoreError>;
    fn append_event(&self, event: &NewEvent, at_ms: UnixMs) -> Result<Event, StoreError>;
    fn events_after(&self, after: Option<EventSeq>, topic: Option<&Topic>, limit: usize) -> Result<Vec<Event>, StoreError>;
    fn last_event_seq(&self) -> Result<Option<EventSeq>, StoreError>;
    fn upsert_project(&self, root: &Path, name: &str) -> Result<Project, StoreError>;
    fn projects(&self) -> Result<Vec<Project>, StoreError>;
    fn create_session(&self, project: ProjectId, title: &str) -> Result<Session, StoreError>;
    fn sessions(&self, project: ProjectId) -> Result<Vec<Session>, StoreError>;
}
pub enum StoreError { Sqlite(#[from] rusqlite::Error), Migration { version: u32, source: rusqlite::Error },
                      TooNew { found: u32, supported: u32 }, NotFound(&'static str), NonUtf8Path(PathBuf),
                      Json(#[from] serde_json::Error), Poisoned }
// sqlite.rs, migrate.rs (slice B)
pub struct Migration { pub version: u32, pub name: &'static str, pub sql: &'static str }
pub const MIGRATIONS: &[Migration];                 // v1 = migrations/0001_init.sql
pub fn migrate(conn: &mut rusqlite::Connection, migrations: &[Migration]) -> Result<u32, StoreError>;
pub struct SqliteStore { /* Mutex<Connection> */ }
impl SqliteStore {
    pub fn open(path: &Path) -> Result<Self, StoreError>;      // pragmas + migrate(MIGRATIONS)
    pub fn open_in_memory() -> Result<Self, StoreError>;
    pub fn inspect(path: &Path) -> Result<StoreHealth, StoreError>; // read-only, never migrates or creates (doctor)
}
impl Store for SqliteStore {}
pub struct StoreHealth { pub exists: bool, pub schema_version: u32, pub supported: u32, pub journal_mode: String, pub quick_check_ok: bool }
```
Schema v1: `projects(id INTEGER PK, root TEXT NOT NULL UNIQUE, name TEXT NOT NULL, created_at_ms INTEGER NOT NULL)`, `sessions(id INTEGER PK, project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE, title TEXT NOT NULL, created_at_ms INTEGER NOT NULL)`, `events(seq INTEGER PRIMARY KEY AUTOINCREMENT, at_ms INTEGER NOT NULL, topic TEXT NOT NULL, kind TEXT NOT NULL, payload TEXT NOT NULL)`, `INDEX events_topic_seq ON events(topic, seq)`.

### forge-daemon
```rust
pub struct DaemonConfig { pub data: DataDir, pub hello_timeout: Duration }
pub enum DaemonError { AlreadyRunning, Io(#[from] std::io::Error), Paths(#[from] PathsError), Store(#[from] StoreError), Token(String) }
pub struct InstanceLock { /* File */ }
impl InstanceLock { pub fn acquire(data: &DataDir) -> Result<Self, DaemonError>; }
pub struct Token(String);              // Debug prints "Token(***)"
impl Token { pub fn load_or_create(data: &DataDir) -> Result<Self, DaemonError>; pub fn load(data: &DataDir) -> Result<Self, DaemonError>;
             pub fn matches(&self, other: &str) -> bool; /* constant time */ pub fn expose(&self) -> &str; }
pub fn run(config: DaemonConfig, store: Arc<dyn Store>) -> Result<(), DaemonError>;   // blocking; own tokio runtime; acquires InstanceLock
pub async fn serve(config: DaemonConfig, store: Arc<dyn Store>, shutdown: impl Future<Output = ()> + Send) -> Result<(), DaemonError>;
pub mod hub {
    pub struct EventHub { /* store, broadcast::Sender<Event>, publish lock */ }
    impl EventHub { pub fn new(store: Arc<dyn Store>, capacity: usize) -> Self;
                    pub async fn publish(&self, event: NewEvent) -> Result<Event, StoreError>;
                    pub async fn subscribe(&self, after: Option<EventSeq>, topic: Option<Topic>) -> Result<Subscription, StoreError>; }
    pub struct Subscription { /* */ }
    impl Subscription { pub async fn next(&mut self) -> Option<Result<Event, StoreError>>; }
}
pub mod client {
    pub enum ClientError { NotRunning, Io(std::io::Error), Protocol(String), Rejected(IpcError), Timeout, Daemon(DaemonError) }
    pub struct Client { /* writer, pending: HashMap<RequestId, oneshot>, events: mpsc::Receiver<(SubId, Event)> */ }
    impl Client {
        pub async fn connect(data: &DataDir, client_name: &str) -> Result<Client, ClientError>;
        pub async fn connect_or_spawn(data: &DataDir, forge_exe: &Path, client_name: &str, wait: Duration) -> Result<Client, ClientError>;
        pub fn daemon_pid(&self) -> u32;
        pub async fn ping(&self) -> Result<Duration, ClientError>;
        pub async fn status(&self) -> Result<DaemonStatus, ClientError>;
        pub async fn publish(&self, event: NewEvent) -> Result<EventSeq, ClientError>;
        pub async fn subscribe(&self, after: Option<EventSeq>, topic: Option<Topic>) -> Result<SubId, ClientError>;
        pub async fn next_event(&mut self) -> Result<(SubId, Event), ClientError>;
        pub async fn shutdown(self) -> Result<(), ClientError>;
    }
    pub fn spawn_daemon(data: &DataDir, forge_exe: &Path) -> Result<u32, ClientError>;  // `<exe> daemon --data-dir <root>` via os::spawn_background
}
```

### forge-app (binary; module-level signatures)
```rust
// cli.rs: `--data-dir` and `--log-level` become `global = true`
pub enum Command {
    Daemon,
    Doctor { #[arg(long)] json: bool },
    #[command(hide = true)] Ping { #[arg(long)] spawn: bool, #[arg(long)] publish: Option<String> }, // prints one JSON line: {pid, seq, replayed}
}
pub struct Cli { /* existing */ #[command(subcommand)] pub command: Option<Command> }
// data_folder.rs
pub fn resolve_for_ui(flag: Option<&Path>) -> anyhow::Result<Option<Resolved>>;    // rfd picker (cfg twin: no picker → None)
// daemon_link.rs
pub struct DaemonLink { /* thread handle, status: Arc<Mutex<LinkStatus>> */ }
pub fn start_link(data: &DataDir, exe: PathBuf) -> DaemonLink;                    // background thread, current-thread runtime
pub fn ping_main(data: &DataDir, spawn: bool, publish: Option<String>) -> anyhow::Result<ExitCode>;
// doctor.rs
pub struct DoctorReport { pub paths: PathsSection, pub ipc: IpcSection, pub store: StoreSection }  // Serialize
pub fn run_doctor(flag: Option<&Path>, json: bool) -> anyhow::Result<ExitCode>;   // never prompts, never spawns, never creates the db
// logging.rs: init(data, level, prefix: &str) — "forge" for UI, "daemon" for the daemon; doctor/ping log to stderr only
```

## 5. Slices

```
S0 (one rust-implementer, on the m1 branch, ~1 h)   ── must merge first
A ║ B ║ C   parallel worktrees, any merge order
D           starts with S0, finishes after B and C are merged into its worktree (merges last)
T test-engineer → R reviewer → security-auditor (processes, IPC, files outside project) → fixes → docs-keeper
```

| Slice | Owns exclusively | Done when | Command |
|---|---|---|---|
| **S0** shared surface | root `Cargo.toml`, `Cargo.lock`, every `crates/{forge-core,forge-paths,forge-store,forge-daemon,forge-app}/Cargo.toml`; `forge-core/src/**`, `forge-core/tests/**`; `forge-paths/src/{lib.rs,resolve.rs,os.rs}`, `forge-paths/tests/resolve.rs`; `forge-store/src/lib.rs` (trait + error only) | §3 deps in; forge-core complete; DataDir accessors, IpcEndpoint, resolve, os.rs complete with tests; Store trait compiles; `cargo deny check` green; fmt/clippy/build workspace green | `cargo nextest run -p forge-core -p forge-paths` |
| **A** paths | `forge-paths/src/{fence.rs,project.rs,install_map.rs,cwatch.rs,cwatch_noise.txt}`, `forge-paths/src/bin/forge-console-probe.rs` (+ its `[[bin]]` entry), `forge-paths/tests/{fence.rs,no_console.rs,project.rs,install_map.rs,cwatch.rs}`; adds `pub mod` lines to `lib.rs` | tests in §6-A pass on Windows | `cargo nextest run -p forge-paths` |
| **B** store | `forge-store/src/{sqlite.rs,migrate.rs}`, `forge-store/migrations/**`, `forge-store/tests/**`; `mod`/`pub use` lines in `lib.rs` | tests in §6-B pass | `cargo nextest run -p forge-store` |
| **C** daemon | `crates/forge-daemon/src/**`, `crates/forge-daemon/tests/**` (uses its own `MemStore` test double implementing `Store`) | tests in §6-C pass | `cargo nextest run -p forge-daemon` |
| **D** app wiring | `crates/forge-app/src/{main,cli,logging,data_folder,daemon_link,doctor}.rs`, `crates/forge-app/tests/**` | tests in §6-D pass; `forge doctor` output pasted into `docs/evidence/M1/doctor.txt` | `cargo nextest run -p forge-app` |

D may start right after S0 with cli/data_folder/console attach/doctor-paths, then merge B and C in for the rest.

## 6. Tests to write (headless; scratch under `env!("CARGO_TARGET_TMPDIR")` or `G:\Forge\.tmp`, never the OS temp)

- **S0:** ipc JSON shapes (insta snapshot of one of each ClientMsg/ServerMsg); resolve: flag beats pointer, pointer used, no pointer → ask(None), pointer to missing folder → ask(Some(old)), cancel → `None` and no pointer written, flag never writes pointer, picked → pointer written, empty/garbage pointer → ask; pipe name stable and case-insensitive for the same folder, different for different folders; socket path > 103 bytes → `SocketPathTooLong` (unix); `background_flags_never_include_detached_process` (Windows).
- **A:** `fence_sets_every_var_inside_project` (every FENCED_VAR set, every value under `.forge/`, TEMP == TMP == `.forge/tmp`, a C:-pointing parent TEMP is replaced, PATH untouched); `fence_keeps_toolchain_home_if_set` (per Q1); `fence_for_data_*`; `fenced_child_sees_fenced_env` (spawn `cmd /c set` / `env`, compare); **`fenced_grandchild_console_is_not_visible`** (Windows: `fence.command("cmd").args(["/c", probe, out])`; probe = `forge-console-probe` writes `absent|hidden|visible` from `GetConsoleWindow`+`IsWindowVisible` via `os::console_state`; assert ≠ `visible`); `probe_direct_child_console_is_not_visible`; `no_source_uses_detached_process` (scans `crates/**/*.rs` except the test itself); project `ensure` creates all dirs + `.gitignore`, idempotent, refuses a file root; install map: record/list/upsert/forget/remove/size/persist-and-reload/atomic (no partial file)/corrupt file → error not panic/outside roots rejected unless user-chosen; cwatch on temp roots: created, modified, removed, unchanged → empty, noise filtered, excluded subtree ignored, missing root ok, depth respected, unreadable entry counted not fatal.
- **B:** `migrate_fresh_db_reaches_latest`, `migrate_is_idempotent_on_reopen`, `migrate_applies_synthetic_steps_in_order`, `migrate_failure_rolls_back_and_keeps_version`, `migrate_refuses_newer_db`, `open_sets_wal_fk_and_memory_temp`, `schema_v1_snapshot` (insta on `sqlite_master`), events append/after/topic/limit, project upsert unique on root, session FK cascade, `inspect_never_creates_or_migrates`.
- **C:** hub: publish order, replay after seq, `replay_then_live_has_no_gap_or_duplicate` under concurrent publishers, topic filter, lag recovery (capacity 4); server: bad token → `Bye{BadToken}`, no hello in 2 s → closed (use short config timeout), request before hello rejected, oversize frame closes, `client_server_roundtrip_in_process` (ping/status/publish/subscribe), second `serve` on same data dir → `AlreadyRunning`, stale socket file removed (unix), token: 64 hex, stable across restarts, Debug redacted.
- **D:** cli: subcommands parse, globals after subcommand, existing tests updated (`forge positional` is now `InvalidSubcommand`); data_folder with fake picker; doctor JSON insta snapshot with paths redacted; **`ping_spawns_daemon_and_round_trips`** (`CARGO_BIN_EXE_forge ping --spawn --publish x --data-dir D` via `.output()`; must return within 10 s — proves no inherited handle); **`daemon_survives_spawner_exit`** (first ping process has exited; second `ping` sees the same daemon pid and replays the first event's seq; finally `Client::shutdown`); `doctor_json_reports_paths_ipc_store` (daemon down → IPC "not running", exit 1; daemon up → ok, exit 0); every test that starts a daemon holds a Drop guard that sends Shutdown, then kills by pid. `gui_subsystem.rs` stays green.

## 7. Risks (one line each)

- `rusqlite` bundled compiles C: needs MSVC `cl.exe` (Windows) / Xcode CLT (macOS); check in S0 before anything else.
- A GUI exe attached to a console prints after the shell prompt has returned (`forge doctor` output lands below the prompt); accepted, documented in doctor's help.
- Grandchildren that explicitly ask for `CREATE_NEW_CONSOLE` or `DETACHED_PROCESS` (some engine CLIs' subagent spawns) still get a window; we cannot override them. M2 must test real engines' subagent spawns; if one flashes, look at ConPTY for engines then.
- Parent job forbids breakaway (some IDE terminals) → the daemon dies with that job; logged with a clear line.
- macOS socket path limit (104 bytes) with deep data folders → `SocketPathTooLong`, reported by doctor.
- Named-pipe default DACL; the token is the real guard. security-auditor reviews pipe ACL, token file permissions, frame limits.
- `events` table grows without bound in M1 (retention later).
- Leaked daemons from failed tests: every daemon test uses its own data dir and a Drop guard.

## 8. Rejected alternatives (one line each)

- ConPTY for every child: heavier, and does not stop explicit new consoles either; kept for the M5 terminal.
- `DETACHED_PROCESS` for the daemon: makes every console grandchild open a visible console.
- A separate console-subsystem `forge-cli.exe`: second binary, and it would open a console when double-clicked.
- TCP on localhost: forbidden by ARCHITECTURE/LOCAL-FIRST.
- `interprocess` crate: tokio already covers pipes and sockets.
- `notify` for the C: watch: CC0 licence not allowed; a listing diff after each turn is cheap.
- InstallMap in SQLite: would make forge-paths depend on forge-store.
- Pointer in the registry or AppData: violates the C: rule.
- Custom first-run screen: no approved canvas; the native picker covers the need.
- Length-prefixed binary frames: NDJSON is easier to debug and fast enough.
- UUID ids: one local DB, rowids are enough.

## 9. Open questions for the user

1. **Toolchain homes in the fence.** Redirecting `CARGO_HOME`/`RUSTUP_HOME`/`ANDROID_SDK_ROOT` into the project hides the user's existing Rust/Android install, so an agent's `cargo` would download a fresh toolchain into `.forge/tools`. Proposal: keep the parent's value when it is set (e.g. your `G:\rust`), redirect into the project only when unset. OK, or always redirect?
2. **Daemon lifetime before the tray exists.** With no tray, a daemon left running has no visible off switch. Proposal: it exits by itself 10 minutes after the last window disconnects when nothing is running; `forge daemon --stop` also stops it. OK?
3. **Data folder on C:.** If the user picks a folder on the system drive in the picker, should Forge accept silently (it is their choice), or show one "This is on C: — use it anyway?" confirmation?

## 10. New DECISIONS rows (docs-keeper adds them when M1 lands)

| # | Decision |
|---|---|
| D27 | Data folder resolution: `--data-dir` > `forge-data-dir.txt` next to the exe > native folder picker (`rfd`). The flag never writes the pointer; cancel exits with nothing written. CLI subcommands never prompt. (Extends D19.) |
| D28 | IPC is tokio named pipes (Windows) / Unix sockets in `<data>/ipc` (macOS), NDJSON frames ≤ 16 MiB, `Hello{token}` first within 2 s; token = 32 random bytes in `<data>/ipc/token`, constant-time compare, never logged. No TCP, no `interprocess`. |
| D29 | Single daemon per data folder via `File::try_lock` on `<data>/ipc/daemon.lock` (+ `first_pipe_instance` on Windows). |
| D30 | Daemon = `forge daemon` (same GUI-subsystem exe), started with `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP` (+ breakaway when allowed) / `process_group(0)`, null stdio, no inherited handles, cwd = data folder; no job ties it to the UI. |
| D31 | Every fenced child gets `CREATE_NO_WINDOW` so descendants inherit a hidden console; `DETACHED_PROCESS` is banned (source-scan test); ConPTY only for the M5 terminal. (Implements D23.) |
| D32 | All Win32 FFI lives in `forge-paths/src/os.rs`, the only `#[allow(unsafe_code)]` module, each fn with a non-Windows twin. |
| D33 | CLI subcommands attach to the parent console only when stdout is not already redirected; the UI and the daemon never attach. |
| D34 | InstallMap is `<data>/installs.json` (atomic write) in forge-paths; Move comes with the Settings › Tools UI (M8). |
| D35 | C:/home watch = listing + mtime snapshot diff (depth 1–2), built-in noise list; no `notify` (CC0). |
| D36 | SQLite pragmas: WAL, `synchronous=NORMAL`, `foreign_keys=ON`, `temp_store=MEMORY` (no SQLite temp files on C:); migrations by `user_version`, newer DB refused. |
| D37 | IDs are SQLite rowids, event seq is AUTOINCREMENT, times are unix ms (no uuid/chrono). |
| D38 | Event hub persists then broadcasts under one lock; subscribers replay from the store, then go live deduped by seq; lag → re-read store. |
| D39 | `--screenshot` runs never start the daemon. |
| D40 | Fence keeps or redirects toolchain homes per the user's answer to Q1. |
| D41 | Daemon idle exit per the user's answer to Q2. |

## User answers (2026-12-02)
1. Tool folders: keep the user's existing setting (e.g. CARGO_HOME, ANDROID_HOME) when it is set; point into the project only when it is not.
2. Daemon lifetime: exit 10 minutes after the last window disconnects when nothing is running; `forge daemon --stop` stops it now.
3. Data folder on C:: confirm once ("This is on C:, are you sure?") with an OS message box, then remember the answer in the pointer file.

## S0 as built (deviations from sections 3 and 4)

- `windows-sys` features also include `Win32_Security` and `Win32_Storage_FileSystem` (CreateFileW on `CONOUT$` so stdout/stderr work after `AttachConsole`).
- `resolve.rs` (answer 3, confirm C: once): pointer file = path line + optional `c-confirmed` line. `Resolved` has a third field `needs_c_confirmation: bool` (true for a Pointer/Picked folder on the system drive that is not yet confirmed; never for the flag). New fns: `PointerRecord`, `read_pointer_record`, `write_pointer_record(exe, data, confirmed)`, `confirm_c_folder(exe, data)` (call after the user says yes), `clear_pointer(exe)` (call after no, then ask again), `is_on_system_drive`, `is_on_drive` (Windows only; false elsewhere). The OS message box is slice D's job.
- `lib.rs` adds `pipe_name_for(root)`, `socket_path_for(root)`, `MAX_SOCKET_PATH_BYTES`, and already declares `pub mod os; pub mod resolve;`.
- `ipc::Reply` is tagged `#[serde(tag = "r", rename_all = "snake_case")]`.
- `forge-paths` lists `serde` (unused until slice A's install_map; cargo warns until then).
