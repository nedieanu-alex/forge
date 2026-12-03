//! Wiring between the daemon's turn/event services and `forge-hydra`.

use std::collections::HashMap;
use std::sync::Arc;

use forge_core::agent::TurnId;
use forge_core::hydra::HeadCap;
use forge_core::{NewEvent, SessionId};
use forge_hydra::{HeadEventSink, HeadTurnError, HeadTurnLaunch, HeadTurns};
use forge_store::StoreError;
use tokio::sync::watch;

use crate::hub::EventHub;
use crate::turns::{TurnError, TurnService};

/// In-memory turn-scoped capability registry. Caps are never persisted or logged.
#[derive(Default)]
pub struct HeadCaps {
    inner: std::sync::Mutex<HashMap<String, (SessionId, Option<TurnId>)>>,
}

impl std::fmt::Debug for HeadCaps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HeadCaps(<redacted>)")
    }
}

impl HeadCaps {
    /// Mint a fresh 128-bit capability for a lead session.
    pub fn mint(&self, lead: SessionId) -> HeadCap {
        let mut bytes = [0_u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            // The OS CSPRNG failing is already fatal elsewhere in the daemon; this fallback
            // still never reuses a value because it includes time and an atomic counter.
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let now = forge_core::now_ms() as u64;
            let n = NEXT.fetch_add(1, Ordering::SeqCst);
            bytes[..8].copy_from_slice(&now.to_le_bytes());
            bytes[8..].copy_from_slice(&n.to_le_bytes());
        }
        let text = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let cap = HeadCap::try_from(text).unwrap_or_else(|_| unreachable!());
        let mut guard = lock_caps(&self.inner);
        guard.insert(cap.as_str().to_owned(), (lead, None));
        cap
    }

    /// Attach the freshly minted capability to its turn row.
    pub fn attach(&self, cap: &HeadCap, turn: TurnId) {
        let mut guard = lock_caps(&self.inner);
        if let Some((_, slot)) = guard.get_mut(cap.as_str()) {
            *slot = Some(turn);
        }
    }

    /// Resolve a capability to its lead session.
    pub fn lead(&self, cap: &HeadCap) -> Option<SessionId> {
        lock_caps(&self.inner)
            .get(cap.as_str())
            .map(|(lead, _)| *lead)
    }

    /// Revoke every capability attached to one turn.
    pub fn revoke_turn(&self, turn: TurnId) {
        lock_caps(&self.inner).retain(|_, (_, attached)| *attached != Some(turn));
    }

    /// Revoke one capability that never reached a turn row.
    pub fn revoke_cap(&self, cap: &HeadCap) {
        lock_caps(&self.inner).remove(cap.as_str());
    }
}

/// `HeadEventSink` over the daemon event hub.
pub struct HubHeadEvents {
    hub: Arc<EventHub>,
}

impl HubHeadEvents {
    /// Wrap the hub.
    pub fn new(hub: Arc<EventHub>) -> Self {
        Self { hub }
    }
}

impl HeadEventSink for HubHeadEvents {
    fn publish<'a>(
        &'a self,
        event: NewEvent,
    ) -> forge_hydra::BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move { self.hub.publish(event).await.map(|_| ()) })
    }
}

/// `HeadTurns` over the daemon-owned turn service.
pub struct DaemonHeadTurns {
    turns: TurnService,
}

impl DaemonHeadTurns {
    /// Wrap the turn service.
    pub fn new(turns: TurnService) -> Self {
        Self { turns }
    }
}

impl HeadTurns for DaemonHeadTurns {
    fn start<'a>(
        &'a self,
        launch: HeadTurnLaunch,
    ) -> forge_hydra::BoxFuture<'a, Result<TurnId, HeadTurnError>> {
        Box::pin(async move {
            self.turns
                .start_turn_in(
                    launch.start,
                    launch.project_root,
                    launch.cwd,
                    launch.fence_slug.as_ref(),
                )
                .await
                .map_err(map_turn_error)
        })
    }

    fn interrupt<'a>(&'a self, turn: TurnId) -> forge_hydra::BoxFuture<'a, ()> {
        Box::pin(async move { self.turns.interrupt_turn(turn).await })
    }

    fn ended(&self) -> watch::Receiver<u64> {
        self.turns.turn_endings()
    }

    fn lead_running<'a>(&'a self, lead: SessionId) -> forge_hydra::BoxFuture<'a, bool> {
        Box::pin(async move { self.turns.session_running(lead).await })
    }
}

fn map_turn_error(err: TurnError) -> HeadTurnError {
    match err {
        TurnError::SessionBusy(message) => HeadTurnError::Busy(message.to_owned()),
        TurnError::NoEngine => HeadTurnError::NoEngine,
        TurnError::BadInput(message) => HeadTurnError::BadInput(message),
        other => HeadTurnError::Other(other.to_string()),
    }
}

fn lock_caps<'a>(
    mutex: &'a std::sync::Mutex<HashMap<String, (SessionId, Option<TurnId>)>>,
) -> std::sync::MutexGuard<'a, HashMap<String, (SessionId, Option<TurnId>)>> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
