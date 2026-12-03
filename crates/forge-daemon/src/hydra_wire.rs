//! Wiring between the daemon's turn/event services and `forge-hydra`.

use std::collections::HashMap;
use std::sync::Arc;

use forge_core::agent::TurnId;
use forge_core::hydra::{McpCap, McpScope};
use forge_core::{NewEvent, SessionId};
use forge_hydra::{HeadEventSink, HeadTurnError, HeadTurnLaunch, HeadTurns};
use forge_store::StoreError;
use tokio::sync::watch;

use crate::hub::EventHub;
use crate::turns::{TurnError, TurnService};

/// In-memory turn-scoped capability registry. Caps are never persisted or logged.
#[derive(Default)]
pub struct McpCaps {
    inner: std::sync::Mutex<HashMap<String, CapEntry>>,
}

#[derive(Clone, Copy)]
struct CapEntry {
    lead: SessionId,
    turn: Option<TurnId>,
    scope: McpScope,
}

impl std::fmt::Debug for McpCaps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("McpCaps(<redacted>)")
    }
}

impl McpCaps {
    /// Mint a fresh 128-bit capability for a lead session and tool scope.
    pub fn mint(&self, lead: SessionId, scope: McpScope) -> McpCap {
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
        let cap = McpCap::try_from(text).unwrap_or_else(|_| unreachable!());
        let mut guard = lock_caps(&self.inner);
        guard.insert(
            cap.as_str().to_owned(),
            CapEntry {
                lead,
                turn: None,
                scope,
            },
        );
        cap
    }

    /// Attach the freshly minted capability to its turn row.
    pub fn attach(&self, cap: &McpCap, turn: TurnId) {
        let mut guard = lock_caps(&self.inner);
        if let Some(entry) = guard.get_mut(cap.as_str()) {
            entry.turn = Some(turn);
        }
    }

    /// Resolve a Hydra-authorized capability to its lead session.
    pub fn lead(&self, cap: &McpCap) -> Option<SessionId> {
        lock_caps(&self.inner)
            .get(cap.as_str())
            .filter(|entry| entry.scope.allows_heads())
            .map(|entry| entry.lead)
    }

    /// Resolve an index-authorized capability to its lead session.
    pub fn index_lead(&self, cap: &McpCap) -> Option<SessionId> {
        lock_caps(&self.inner)
            .get(cap.as_str())
            .filter(|entry| entry.scope.allows_index())
            .map(|entry| entry.lead)
    }

    /// The tool scope recorded for one capability.
    pub fn scope(&self, cap: &McpCap) -> Option<McpScope> {
        lock_caps(&self.inner)
            .get(cap.as_str())
            .map(|entry| entry.scope)
    }

    /// Revoke every capability attached to one turn.
    pub fn revoke_turn(&self, turn: TurnId) {
        lock_caps(&self.inner).retain(|_, entry| entry.turn != Some(turn));
    }

    /// Revoke one capability that never reached a turn row.
    pub fn revoke_cap(&self, cap: &McpCap) {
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
    mutex: &'a std::sync::Mutex<HashMap<String, CapEntry>>,
) -> std::sync::MutexGuard<'a, HashMap<String, CapEntry>> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
