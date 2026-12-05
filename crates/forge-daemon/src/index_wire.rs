//! Daemon-side wiring for the index service: backend construction from InstallMap, hub events,
//! busy guards, store-backed config, and `IndexCall` dispatch.

use std::path::Path;
use std::sync::Arc;

use forge_core::index::{IndexCall, IndexError, IndexKind, IndexReply};
use forge_core::ipc_index::IndexResponse;
use forge_core::{NewEvent, ProjectId, Topic};
use forge_index::install::{InstallOptions, install_codegraph, install_plan, locate_binary};
use forge_index::pins::CODEGRAPH_VERSION;
use forge_index::service::{Busy, Held, IndexEvents, IndexService};
use forge_index::{CodeGraph, Index, InstalledBinary, NoIndex};
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;
use forge_paths::install_map::{InstallMap, InstalledBy};
use forge_store::Store;

use crate::BusyCounter;
use crate::hub::{EventHub, blocking};

/// Publishes derived index phases as durable hub events on the project topic.
pub struct HubIndexEvents {
    hub: Arc<EventHub>,
}

impl HubIndexEvents {
    pub fn new(hub: Arc<EventHub>) -> Self {
        HubIndexEvents { hub }
    }
}

impl IndexEvents for HubIndexEvents {
    fn emit<'a>(
        &'a self,
        project: ProjectId,
        phase: &'a forge_core::index::IndexPhase,
    ) -> forge_index::BoxFuture<'a, ()> {
        Box::pin(async move {
            let event = NewEvent {
                topic: Topic::project(project),
                kind: "index.phase".into(),
                payload: serde_json::json!({
                    "project": project,
                    "phase": phase,
                }),
            };
            if let Err(err) = self.hub.publish(event).await {
                tracing::warn!(%err, "index phase event could not be published");
            }
        })
    }
}

/// Adapts the daemon busy counter to forge-index without a crate dependency cycle.
pub struct DaemonIndexBusy {
    busy: BusyCounter,
}

impl DaemonIndexBusy {
    pub fn new(busy: BusyCounter) -> Self {
        DaemonIndexBusy { busy }
    }
}

impl Busy for DaemonIndexBusy {
    fn guard(&self) -> Box<dyn Held> {
        Box::new(self.busy.guard())
    }
}

/// Construct the installed backend, or `NoIndex`. This performs no network IO and never
/// installs anything.
pub fn initial_backend(data: &DataDir) -> Arc<dyn Index> {
    let Ok(map) = InstallMap::open(data) else {
        return Arc::new(NoIndex);
    };
    let Some(record) = map
        .list()
        .iter()
        .rev()
        .find(|entry| entry.name == "codegraph")
    else {
        return Arc::new(NoIndex);
    };
    backend_from_install(&record.path, data).unwrap_or_else(|| Arc::new(NoIndex))
}

fn backend_from_install(path: &Path, data: &DataDir) -> Option<Arc<dyn Index>> {
    let binary = locate_binary(path)?;
    let binary = InstalledBinary::new(binary).ok()?;
    let fence = ProcessFence::for_data(data).ok()?;
    Some(Arc::new(CodeGraph::new(binary, fence)))
}

fn backend_error(err: impl std::fmt::Display) -> IndexError {
    IndexError::Backend(err.to_string())
}

/// Handle one additive index IPC call. Install is explicit and uses the user-chosen folder;
/// every other call performs no download.
pub async fn handle_index(
    service: &IndexService,
    store: &Arc<dyn Store>,
    data: &DataDir,
    call: IndexCall,
) -> IndexResponse {
    handle_index_scoped(service, store, data, call, None).await
}

/// Handle one index call with the project already resolved from a turn capability.
/// `None` keeps the user-actor single-open-project rule.
pub async fn handle_index_scoped(
    service: &IndexService,
    store: &Arc<dyn Store>,
    data: &DataDir,
    call: IndexCall,
    explore_project: Option<ProjectId>,
) -> IndexResponse {
    let result = match call {
        IndexCall::Status => Ok(IndexReply::View {
            view: service.view(),
        }),
        IndexCall::InstallPlan { dest } => install_plan(dest).map(|plan| IndexReply::Plan { plan }),
        IndexCall::Install {
            dest,
            version,
            c_confirmed,
        } => {
            let outcome = install_codegraph(
                data,
                InstallOptions {
                    dest,
                    version,
                    c_confirmed,
                    installed_by: InstalledBy::Forge,
                },
            )
            .await;
            match outcome {
                Ok(outcome) => {
                    let backend = InstalledBinary::new(outcome.binary)
                        .ok()
                        .and_then(|binary| {
                            ProcessFence::for_data(data)
                                .ok()
                                .map(|fence| (binary, fence))
                        })
                        .map(|(binary, fence)| {
                            Arc::new(CodeGraph::new(binary, fence)) as Arc<dyn Index>
                        });
                    match backend {
                        Some(backend) => match service.set_backend(backend).await {
                            Ok(()) => Ok(IndexReply::Installed {
                                view: service.view(),
                            }),
                            Err(err) => Err(err),
                        },
                        None => Err(IndexError::Backend(
                            "installed CodeGraph binary could not be validated".into(),
                        )),
                    }
                }
                Err(err) => Err(err),
            }
        }
        IndexCall::Refresh { project, full } => {
            if service.view().backend == IndexKind::None {
                Err(IndexError::NotInstalled)
            } else {
                service
                    .refresh(project, full)
                    .await
                    .map(|()| IndexReply::Ok)
            }
        }
        IndexCall::SetAuto { auto } => {
            service.set_auto(auto).await;
            let value = if auto { "true" } else { "false" };
            let stored = blocking(store, move |store| store.kv_set("index.config", value)).await;
            match stored {
                Ok(()) => Ok(IndexReply::Ok),
                Err(err) => Err(backend_error(err)),
            }
        }
        IndexCall::Explore { query } => {
            let resolved = match explore_project {
                Some(project) => Ok(project),
                None => {
                    let projects: Vec<ProjectId> = service
                        .view()
                        .projects
                        .iter()
                        .map(|(project, _)| *project)
                        .collect();
                    match projects.as_slice() {
                        [project] => Ok(*project),
                        [] => Err(IndexError::Refused(
                            "no project is open; open a project before exploring".into(),
                        )),
                        _ => Err(IndexError::Refused(
                            "explore is ambiguous while multiple projects are open".into(),
                        )),
                    }
                }
            };
            match resolved {
                Ok(project) => service
                    .explore(project, &query)
                    .await
                    .map(|explored| IndexReply::Explored { explored }),
                Err(err) => Err(err),
            }
        }
    };
    IndexResponse { result }
}

/// Read automatic-indexing configuration. Missing or malformed values fall back to enabled.
pub async fn read_auto_config(store: &Arc<dyn Store>) -> bool {
    blocking(store, |store| store.kv_get("index.config"))
        .await
        .ok()
        .flatten()
        .map(|value| value != "false")
        .unwrap_or(true)
}

/// Version used in the daemon status view once the pinned backend is installed.
pub fn installed_version() -> Option<String> {
    Some(CODEGRAPH_VERSION.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_index::{FakeIndex, ServiceConfig};
    use std::time::Duration;

    #[tokio::test]
    async fn explore_routes_to_backend() {
        let temp = tempfile::tempdir().expect("temp");
        std::fs::write(temp.path().join("main.rs"), "fn daemon_routed() {}\n").expect("write");
        let root = forge_core::index::RepoRoot::new(temp.path()).expect("root");
        let store: Arc<dyn Store> =
            Arc::new(forge_store::SqliteStore::open_in_memory().expect("store"));
        let data = DataDir::from_flag(&temp.path().join("data")).expect("data");
        let service = IndexService::new(
            Arc::new(FakeIndex::new()),
            Arc::new(crate::index_wire::HubIndexEvents::new(Arc::new(
                EventHub::new(Arc::clone(&store), 16),
            ))),
            None,
            ServiceConfig {
                auto: true,
                poll_interval: Duration::from_millis(10),
                debounce_quiet: Duration::from_millis(10),
                debounce_cap: Duration::from_millis(100),
                explore_sync_bound: Duration::from_secs(1),
            },
        );
        let project = ProjectId(1);
        service.ensure(project, root).await.expect("ensure");
        for _ in 0..100 {
            if matches!(
                service.view().projects.first().map(|(_, phase)| phase),
                Some(forge_core::index::IndexPhase::Ready { .. })
            ) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let reply = handle_index(
            &service,
            &store,
            &data,
            IndexCall::Explore {
                query: forge_core::index::ExploreQuery::new("daemon_routed").expect("query"),
            },
        )
        .await;
        let Ok(IndexReply::Explored { explored }) = reply.result else {
            panic!("explore failed: {:?}", reply.result);
        };
        assert!(explored.text.contains("daemon_routed"), "{}", explored.text);
        service.shutdown().await;
    }
}
