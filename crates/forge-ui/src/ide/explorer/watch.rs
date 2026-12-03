//! The local, swappable Explorer backend: directory polling plus `git status` through the
//! process fence. S2 replaces this with daemon repo IPC; no UI code depends on how these
//! bytes are produced.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use forge_paths::fence::ProcessFence;
use forge_paths::project::ProjectDirs;

use super::badges::{GitBadge, parse_porcelain_v2_z};
use super::tree::{DEFAULT_DIR_CAP, DirListing, scan_dir};

/// Commands the Explorer sends to its worker.
#[derive(Debug)]
pub enum ExplorerCommand {
    SetRoot(PathBuf),
    Scan { dir: PathBuf, cap: usize },
    Watch(BTreeSet<PathBuf>),
    Shutdown,
}

/// Results the worker returns to the UI thread.
#[derive(Debug)]
pub enum ExplorerUpdate {
    Dir {
        dir: PathBuf,
        listing: DirListing,
        modified: Option<SystemTime>,
    },
    GitStatus {
        badges: BTreeMap<String, GitBadge>,
    },
}

/// Handle for the worker thread. Dropping the handle asks it to stop and joins it.
pub struct ExplorerWorker {
    tx: Sender<ExplorerCommand>,
    thread: Option<JoinHandle<()>>,
}

impl ExplorerWorker {
    pub fn start(
        poll_interval: Duration,
        repaint: Option<egui::Context>,
    ) -> (Self, Receiver<ExplorerUpdate>) {
        let (command_tx, command_rx) = channel();
        let (update_tx, update_rx) = channel();
        let thread = std::thread::Builder::new()
            .name("forge-explorer".into())
            .spawn(move || worker_loop(command_rx, update_tx, poll_interval, repaint))
            .ok();
        (
            Self {
                tx: command_tx,
                thread,
            },
            update_rx,
        )
    }

    pub fn send(&self, command: ExplorerCommand) {
        let _ = self.tx.send(command);
    }
}

impl Drop for ExplorerWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(ExplorerCommand::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn dir_mtime(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

/// The temporary local git adapter. It uses argv only (never a shell), hides the console
/// through `ProcessFence`, and takes no optional index lock while polling.
pub fn git_status_porcelain_z(root: &Path) -> Result<Vec<u8>, String> {
    let project = ProjectDirs::open(root).map_err(|err| err.to_string())?;
    let fence = ProcessFence::for_project(&project).map_err(|err| err.to_string())?;
    let mut command = fence.command("git");
    command
        .arg("-C")
        .arg(root)
        .arg("--no-optional-locks")
        .arg("status")
        .arg("--porcelain=v2")
        .arg("-z")
        .arg("--branch");
    let output = command.output().map_err(|err| err.to_string())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

struct WorkerState {
    root: Option<PathBuf>,
    watched: BTreeSet<PathBuf>,
    mtimes: BTreeMap<PathBuf, Option<SystemTime>>,
    scan_now: BTreeMap<PathBuf, usize>,
}

impl WorkerState {
    fn scan_due(&self) -> Vec<(PathBuf, usize)> {
        let mut due: Vec<(PathBuf, usize)> = self
            .scan_now
            .iter()
            .map(|(dir, cap)| (dir.clone(), *cap))
            .collect();
        for dir in &self.watched {
            let now = dir_mtime(dir);
            let old = self.mtimes.get(dir).copied().flatten();
            if old != now && !due.iter().any(|(due_dir, _)| due_dir == dir) {
                due.push((dir.clone(), DEFAULT_DIR_CAP));
            }
        }
        due.sort();
        due
    }
}

fn worker_loop(
    rx: Receiver<ExplorerCommand>,
    tx: Sender<ExplorerUpdate>,
    poll_interval: Duration,
    repaint: Option<egui::Context>,
) {
    let mut state = WorkerState {
        root: None,
        watched: BTreeSet::new(),
        mtimes: BTreeMap::new(),
        scan_now: BTreeMap::new(),
    };
    let mut status_counter = 0_u8;
    loop {
        match rx.recv_timeout(poll_interval) {
            Ok(ExplorerCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(ExplorerCommand::SetRoot(root)) => {
                state.root = Some(root.clone());
                state.watched.clear();
                state.mtimes.clear();
                state.scan_now.clear();
                state.watched.insert(root.clone());
                state.scan_now.insert(root, DEFAULT_DIR_CAP);
                status_counter = 0;
            }
            Ok(ExplorerCommand::Scan { dir, cap }) => {
                state.scan_now.insert(dir, cap);
            }
            Ok(ExplorerCommand::Watch(dirs)) => {
                state.watched = dirs;
                state.mtimes.retain(|dir, _| state.watched.contains(dir));
            }
            Err(RecvTimeoutError::Timeout) => {}
        }

        let Some(root) = state.root.clone() else {
            continue;
        };
        let mut emitted = false;
        for (dir, cap) in state.scan_due() {
            let listing = scan_dir(&root, &dir, cap);
            let modified = dir_mtime(&dir);
            state.mtimes.insert(dir.clone(), modified);
            if tx
                .send(ExplorerUpdate::Dir {
                    dir,
                    listing,
                    modified,
                })
                .is_err()
            {
                return;
            }
            emitted = true;
        }
        state.scan_now.clear();
        // Poll git on a slower cadence. A failure (not a repo, git missing) leaves the
        // previous badges in place; S2 reports that state properly through repo IPC.
        if status_counter == 0
            && let Ok(bytes) = git_status_porcelain_z(&root)
        {
            if tx
                .send(ExplorerUpdate::GitStatus {
                    badges: parse_porcelain_v2_z(&bytes),
                })
                .is_err()
            {
                return;
            }
            emitted = true;
        }
        status_counter = (status_counter + 1) % 2;
        if emitted && let Some(ctx) = &repaint {
            ctx.request_repaint();
        }
    }
}
