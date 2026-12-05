use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::Mutex;
use std::time::Duration;

use forge_core::hydra::{McpCap, UiAccess};
use forge_core::ui_drive::{UiCall, UiError, UiReply, UiRequest, describe, ui_allows};
use forge_core::{NewEvent, ProjectId, SessionId, Topic};
use tokio::sync::{mpsc, oneshot};

use crate::hub::blocking;
use crate::server::Shared;

pub const UI_ACCESS_ENV: &str = "FORGE_DEV_UI_ACCESS";
const HOST_PUSH_CAP: usize = 16;
const CALL_DEADLINE: Duration = Duration::from_secs(15);
const WAIT_GRACE_S: u64 = 5;

pub fn ui_access_for(dev_build: bool, env: Option<&str>, is_head: bool) -> UiAccess {
    if !dev_build || is_head {
        return UiAccess::None;
    }
    match env.map(str::trim) {
        Some("read") => UiAccess::Read,
        Some("drive") => UiAccess::Drive,
        _ => UiAccess::None,
    }
}

pub const fn dev_build() -> bool {
    cfg!(feature = "dev-ui-drive")
}

#[cfg(feature = "dev-ui-drive")]
pub fn forge_source_root() -> Option<std::path::PathBuf> {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map(std::path::Path::to_path_buf)
}

#[cfg(not(feature = "dev-ui-drive"))]
pub fn forge_source_root() -> Option<std::path::PathBuf> {
    None
}

pub fn is_forge_project(
    forge_root: Option<&std::path::Path>,
    project_root: &std::path::Path,
) -> bool {
    let Some(forge_root) = forge_root else {
        return false;
    };
    let (Ok(forge), Ok(project)) = (forge_root.canonicalize(), project_root.canonicalize()) else {
        return false;
    };
    if cfg!(windows) {
        forge.to_string_lossy().to_lowercase() == project.to_string_lossy().to_lowercase()
    } else {
        forge == project
    }
}

pub fn env_value() -> Option<String> {
    if dev_build() {
        std::env::var(UI_ACCESS_ENV).ok()
    } else {
        None
    }
}

pub fn deadline_for(request: &UiRequest) -> Duration {
    match request {
        UiRequest::WaitFor { timeout_s, .. } => {
            Duration::from_secs(u64::from(*timeout_s) + WAIT_GRACE_S)
        }
        _ => CALL_DEADLINE,
    }
}

struct PendingCall {
    host: u64,
    reply: oneshot::Sender<Result<UiReply, UiError>>,
    ran: Vec<String>,
}

struct Inner {
    next_host: u64,
    next_call: u64,
    hosts: Vec<(u64, mpsc::Sender<(u64, UiCall)>)>,
    pending: HashMap<u64, PendingCall>,
}

fn call_id_base() -> u64 {
    let nonce = RandomState::new().hash_one(std::process::id());
    nonce & !u64::from(u32::MAX)
}

impl Default for Inner {
    fn default() -> Self {
        Inner {
            next_host: 0,
            next_call: call_id_base(),
            hosts: Vec::new(),
            pending: HashMap::new(),
        }
    }
}

#[derive(Default)]
pub struct UiHosts {
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for UiHosts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiHosts").finish_non_exhaustive()
    }
}

impl UiHosts {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn attach(&self) -> (u64, mpsc::Receiver<(u64, UiCall)>) {
        let (tx, rx) = mpsc::channel(HOST_PUSH_CAP);
        let mut inner = self.lock();
        inner.hosts.retain(|(_, host)| !host.is_closed());
        inner.next_host += 1;
        let id = inner.next_host;
        inner.hosts.push((id, tx));
        tracing::info!(target: "forge::ui", windows = inner.hosts.len(), "Forge window hosts ui calls");
        (id, rx)
    }

    pub fn detach(&self, host: u64) {
        let mut inner = self.lock();
        inner.hosts.retain(|(id, _)| *id != host);
        let lost: Vec<u64> = inner
            .pending
            .iter()
            .filter(|(_, call)| call.host == host)
            .map(|(id, _)| *id)
            .collect();
        for id in lost {
            if let Some(call) = inner.pending.remove(&id) {
                let _ = call.reply.send(Err(UiError::NoWindow));
            }
        }
    }

    pub async fn call(&self, call: UiCall, deadline: Duration) -> Result<UiReply, UiError> {
        let (id, answer) = {
            let mut inner = self.lock();
            inner.hosts.retain(|(_, host)| !host.is_closed());
            let Some((host_id, host)) = inner.hosts.last().cloned() else {
                return Err(UiError::NoWindow);
            };
            inner.next_call = inner.next_call.wrapping_add(1);
            let id = inner.next_call;
            match host.try_send((id, call)) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => return Err(UiError::Busy),
                Err(mpsc::error::TrySendError::Closed(_)) => return Err(UiError::NoWindow),
            }
            let (reply, answer) = oneshot::channel();
            inner.pending.insert(
                id,
                PendingCall {
                    host: host_id,
                    reply,
                    ran: Vec::new(),
                },
            );
            (id, answer)
        };
        match tokio::time::timeout(deadline, answer).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(UiError::NoWindow),
            Err(_) => {
                self.lock().pending.remove(&id);
                Err(UiError::NotVisible)
            }
        }
    }

    pub fn answer(&self, call: u64, result: Result<UiReply, UiError>) -> bool {
        let Some(pending) = self.lock().pending.remove(&call) else {
            return false;
        };
        let result = result.map(|mut reply| {
            if let UiReply::Acted(report) = &mut reply {
                report.ran.extend(pending.ran.iter().cloned());
            }
            reply
        });
        pending.reply.send(result).is_ok()
    }

    pub fn note_user_action(&self, id: &'static str) {
        for call in self.lock().pending.values_mut() {
            call.ran.push(id.to_owned());
        }
    }
}

pub(crate) struct HostGuard {
    pub(crate) hosts: std::sync::Arc<UiHosts>,
    pub(crate) host: u64,
}

impl Drop for HostGuard {
    fn drop(&mut self) {
        self.hosts.detach(self.host);
    }
}

pub(crate) async fn handle(
    shared: &Shared,
    cap: Option<McpCap>,
    request: UiRequest,
) -> Result<UiReply, UiError> {
    let Some(cap) = cap else {
        return Err(UiError::NotAllowed(
            "window calls need an agent turn".into(),
        ));
    };
    let Some((lead, scope)) = shared.caps.session(&cap) else {
        return Err(UiError::NotAllowed(
            "this turn has ended; start a new one".into(),
        ));
    };
    match scope.ui_access() {
        UiAccess::None => {
            return Err(UiError::NotAllowed(
                "window access is off for this turn".into(),
            ));
        }
        access if !ui_allows(access, &request) => {
            return Err(UiError::NotAllowed(
                "this turn may look at the window but not drive it".into(),
            ));
        }
        _ => {}
    }
    request.validate()?;
    let project = blocking(&shared.store, move |s| s.session_row(lead))
        .await
        .map_err(|err| UiError::Unavailable(err.to_string()))?
        .session
        .project;
    let deadline = deadline_for(&request);
    let (tool, step) = describe(&request);
    let result = shared
        .ui
        .call(
            UiCall {
                project: Some(project),
                request,
            },
            deadline,
        )
        .await;
    let event = step_event(project, lead, tool, step, &result);
    if let Err(err) = shared.hub.publish(event).await {
        tracing::warn!(target: "forge::ui", %err, "ui.step event could not be published");
    }
    result
}

fn step_event(
    project: ProjectId,
    session: SessionId,
    tool: &str,
    step: String,
    result: &Result<UiReply, UiError>,
) -> NewEvent {
    let outcome = match result {
        Ok(_) => "ok".to_owned(),
        Err(err) => err
            .to_text()
            .split(':')
            .next()
            .unwrap_or_default()
            .to_owned(),
    };
    NewEvent {
        topic: Topic::project(project),
        kind: "ui.step".into(),
        payload: serde_json::json!({
            "session": session,
            "tool": tool,
            "step": step,
            "outcome": outcome,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_core::ui_drive::{ActReport, Hit, UiCondition, UiTarget};

    fn call() -> UiCall {
        UiCall {
            project: None,
            request: UiRequest::Snapshot {
                root: None,
                depth: None,
                interactive_only: false,
            },
        }
    }

    fn acted() -> UiReply {
        UiReply::Acted(ActReport {
            hit: Hit::Target,
            focus: None,
            changes: Vec::new(),
            more_changes: 0,
            notices: Vec::new(),
            declared: None,
            ran: vec!["from.window".into()],
            settled: true,
            settled_ms: 0,
        })
    }

    #[test]
    fn ui_access_needs_dev_build_and_heads_never() {
        for env in [None, Some("read"), Some("drive"), Some("on"), Some("")] {
            assert_eq!(ui_access_for(false, env, false), UiAccess::None);
            assert_eq!(ui_access_for(true, env, true), UiAccess::None);
        }
        assert_eq!(ui_access_for(true, Some("read"), false), UiAccess::Read);
        assert_eq!(ui_access_for(true, Some("drive"), false), UiAccess::Drive);
        assert_eq!(ui_access_for(true, Some("DRIVE"), false), UiAccess::None);
        assert_eq!(ui_access_for(true, Some("yes"), false), UiAccess::None);
        assert_eq!(ui_access_for(true, None, false), UiAccess::None);
    }

    #[test]
    fn only_the_forge_root_counts_as_the_forge_project() {
        let base = std::env::temp_dir().join(format!("forge-ui-scope-{}", std::process::id()));
        let forge = base.join("forge");
        let other = base.join("other");
        std::fs::create_dir_all(&forge).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        assert!(is_forge_project(Some(&forge), &forge));
        assert!(!is_forge_project(Some(&forge), &other));
        assert!(!is_forge_project(Some(&forge), &forge.join("missing")));
        assert!(!is_forge_project(None, &forge));
        if cfg!(windows) {
            let shouted = std::path::PathBuf::from(forge.to_string_lossy().to_uppercase());
            assert!(is_forge_project(Some(&forge), &shouted));
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn wait_for_deadline_adds_grace_and_others_use_fifteen_seconds() {
        let wait = UiRequest::WaitFor {
            condition: UiCondition::Exists(UiTarget::Region(
                forge_core::ui_drive::UiRegion::Composer,
            )),
            timeout_s: 30,
        };
        assert_eq!(deadline_for(&wait), Duration::from_secs(35));
        assert_eq!(deadline_for(&call().request), CALL_DEADLINE);
    }

    #[tokio::test]
    async fn call_without_host_is_no_window_and_late_answer_is_dropped() {
        let hosts = UiHosts::default();
        assert_eq!(
            hosts.call(call(), Duration::from_secs(1)).await,
            Err(UiError::NoWindow)
        );
        let (_host, mut rx) = hosts.attach();
        assert_eq!(
            hosts.call(call(), Duration::from_millis(30)).await,
            Err(UiError::NotVisible)
        );
        let (id, _) = rx.recv().await.expect("pushed");
        assert!(!hosts.answer(id, Ok(acted())));
        assert!(!hosts.answer(999, Ok(acted())));
    }

    #[tokio::test]
    async fn answer_from_before_a_restart_matches_nothing() {
        let before = UiHosts::default();
        let (_old_host, mut old_rx) = before.attach();
        assert_eq!(
            before.call(call(), Duration::from_millis(10)).await,
            Err(UiError::NotVisible)
        );
        let (old_id, _) = old_rx.recv().await.expect("pushed");

        let after = std::sync::Arc::new(UiHosts::default());
        let (_host, mut rx) = after.attach();
        let waiting = {
            let after = std::sync::Arc::clone(&after);
            tokio::spawn(async move { after.call(call(), Duration::from_secs(5)).await })
        };
        let (new_id, _) = rx.recv().await.expect("pushed");
        assert_ne!(old_id, new_id);
        assert!(!after.answer(old_id, Ok(acted())));
        assert!(after.answer(new_id, Ok(acted())));
        assert!(waiting.await.expect("joined").is_ok());
    }

    #[tokio::test]
    async fn answer_appends_ran_and_detach_fails_pending() {
        let hosts = std::sync::Arc::new(UiHosts::default());
        let (host, mut rx) = hosts.attach();
        let waiting = {
            let hosts = std::sync::Arc::clone(&hosts);
            tokio::spawn(async move { hosts.call(call(), Duration::from_secs(5)).await })
        };
        let (id, _) = rx.recv().await.expect("pushed");
        hosts.note_user_action("session.create");
        assert!(hosts.answer(id, Ok(acted())));
        let Ok(UiReply::Acted(report)) = waiting.await.expect("joined") else {
            panic!("expected an act report");
        };
        assert_eq!(report.ran, ["from.window", "session.create"]);

        let waiting = {
            let hosts = std::sync::Arc::clone(&hosts);
            tokio::spawn(async move { hosts.call(call(), Duration::from_secs(5)).await })
        };
        rx.recv().await.expect("pushed");
        hosts.detach(host);
        assert_eq!(waiting.await.expect("joined"), Err(UiError::NoWindow));
    }
}
