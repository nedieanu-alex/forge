//! Scripted CDP transport for tests. It never opens sockets or processes.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use forge_core::browser::{BrowserError, TabId, TabOwner};

use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;

use crate::cdp::{BoxFuture, CdpError, CdpEvent, CdpLink, CdpSession};
use crate::views::ViewHost;

#[derive(Debug, Clone, PartialEq)]
pub struct CdpCall {
    pub session: Option<CdpSession>,
    pub method: &'static str,
    pub params: Value,
}

#[derive(Default)]
struct FakeState {
    calls: Vec<CdpCall>,
    responses: VecDeque<Result<Value, CdpError>>,
    method_responses: HashMap<&'static str, VecDeque<Result<Value, CdpError>>>,
    events: Vec<CdpEvent>,
    latency: Duration,
}

pub struct FakeCdp {
    state: Mutex<FakeState>,
    events_tx: broadcast::Sender<CdpEvent>,
    live: bool,
    in_flight: AtomicUsize,
    peak_in_flight: AtomicUsize,
}

impl Default for FakeCdp {
    fn default() -> Self {
        let (events_tx, _) = broadcast::channel(128);
        FakeCdp {
            state: Mutex::new(FakeState::default()),
            events_tx,
            live: false,
            in_flight: AtomicUsize::new(0),
            peak_in_flight: AtomicUsize::new(0),
        }
    }
}

impl FakeCdp {
    pub fn new() -> Self {
        Self::default()
    }

    /// Empty fake whose event stream stays open and accepts [`FakeCdp::push_event`].
    pub fn live() -> Self {
        FakeCdp {
            live: true,
            ..Self::default()
        }
    }

    pub fn with_events(events: Vec<CdpEvent>) -> Self {
        let fake = Self::default();
        if let Ok(mut state) = fake.state.lock() {
            state.events = events;
        }
        fake
    }

    /// Queue one successful response in FIFO order.
    pub fn respond(&self, value: Value) {
        if let Ok(mut state) = self.state.lock() {
            state.responses.push_back(Ok(value));
        }
    }

    /// Queue one successful response for one CDP method. Method responses are consumed before
    /// the generic FIFO queue so initialization traffic cannot misalign a scripted target id.
    pub fn respond_for(&self, method: &'static str, value: Value) {
        if let Ok(mut state) = self.state.lock() {
            state
                .method_responses
                .entry(method)
                .or_default()
                .push_back(Ok(value));
        }
    }

    pub fn fail_for(&self, method: &'static str, error: CdpError) {
        if let Ok(mut state) = self.state.lock() {
            state
                .method_responses
                .entry(method)
                .or_default()
                .push_back(Err(error));
        }
    }

    /// Push one live event to current subscribers.
    pub fn push_event(&self, event: CdpEvent) {
        let _ = self.events_tx.send(event);
    }

    pub fn set_latency(&self, latency: Duration) {
        if let Ok(mut state) = self.state.lock() {
            state.latency = latency;
        }
    }

    pub fn peak_in_flight(&self) -> usize {
        self.peak_in_flight.load(Ordering::SeqCst)
    }

    pub fn calls(&self) -> Vec<CdpCall> {
        self.state
            .lock()
            .map(|state| state.calls.clone())
            .unwrap_or_default()
    }
}

impl CdpLink for FakeCdp {
    fn send<'a>(
        &'a self,
        session: Option<CdpSession>,
        method: &'static str,
        params: Value,
    ) -> BoxFuture<'a, Result<Value, CdpError>> {
        Box::pin(async move {
            let (response, latency) = {
                let mut state = self
                    .state
                    .lock()
                    .map_err(|_| CdpError::Transport("fake CDP lock poisoned".into()))?;
                state.calls.push(CdpCall {
                    session,
                    method,
                    params,
                });
                let scripted = state
                    .method_responses
                    .get_mut(method)
                    .and_then(VecDeque::pop_front);
                let response = scripted
                    .or_else(|| state.responses.pop_front())
                    .unwrap_or_else(|| Ok(json!({})));
                (response, state.latency)
            };
            if !latency.is_zero() {
                let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                self.peak_in_flight.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(latency).await;
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
            }
            response
        })
    }

    fn events(&self) -> BoxStream<'static, CdpEvent> {
        let events = self
            .state
            .lock()
            .map(|state| state.events.clone())
            .unwrap_or_default();
        let initial = stream::iter(events);
        if self.live {
            let live = BroadcastStream::new(self.events_tx.subscribe())
                .filter_map(|event| async move { event.ok() });
            Box::pin(initial.chain(live))
        } else {
            Box::pin(initial)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeViewEvent {
    Opened {
        tab: TabId,
        owner: TabOwner,
        profile: PathBuf,
    },
    Closed {
        tab: TabId,
    },
}

pub struct FakeViews {
    cdp: Arc<FakeCdp>,
    attached: AtomicBool,
    events: Mutex<Vec<FakeViewEvent>>,
}

impl std::fmt::Debug for FakeViews {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeViews").finish_non_exhaustive()
    }
}

impl FakeViews {
    pub fn new(cdp: Arc<FakeCdp>) -> Arc<Self> {
        Arc::new(FakeViews {
            cdp,
            attached: AtomicBool::new(true),
            events: Mutex::new(Vec::new()),
        })
    }

    pub fn set_attached(&self, attached: bool) {
        self.attached.store(attached, Ordering::SeqCst);
    }

    pub fn target(tab: TabId) -> String {
        format!("view-{}", tab.0)
    }

    pub fn session(tab: TabId) -> CdpSession {
        CdpSession(Self::target(tab))
    }

    pub fn events(&self) -> Vec<FakeViewEvent> {
        self.events
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }

    fn record(&self, event: FakeViewEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event);
        }
    }
}

impl ViewHost for FakeViews {
    fn attached(&self) -> bool {
        self.attached.load(Ordering::SeqCst)
    }

    fn open_view(
        &self,
        tab: TabId,
        owner: TabOwner,
        profile: PathBuf,
        url: String,
    ) -> Result<(), BrowserError> {
        if !self.attached() {
            return Err(BrowserError::NoWindow);
        }
        let target = Self::target(tab);
        self.cdp.respond_for(
            "Target.getTargets",
            json!({"targetInfos": [{"targetId": target, "type": "page", "url": url}]}),
        );
        self.cdp
            .respond_for("Target.attachToTarget", json!({"sessionId": target}));
        self.record(FakeViewEvent::Opened {
            tab,
            owner,
            profile,
        });
        Ok(())
    }

    fn close_view(&self, tab: TabId) {
        self.record(FakeViewEvent::Closed { tab });
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use futures_util::StreamExt;

    use super::*;

    #[tokio::test]
    async fn cdp_fake_roundtrip_navigate_and_screencast_frame() {
        let frame = CdpEvent {
            session: Some(CdpSession("tab-1".into())),
            method: "Page.screencastFrame".into(),
            params: json!({"data":"jpeg","sessionId":1}),
        };
        let fake = FakeCdp::with_events(vec![frame]);
        fake.respond(json!({"frameId":"f1"}));
        let reply = fake
            .send(
                Some(CdpSession("tab-1".into())),
                "Page.navigate",
                json!({"url":"https://example.com"}),
            )
            .await
            .expect("navigate");
        assert_eq!(reply["frameId"], "f1");
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].method, "Page.navigate");
        let events = fake.events().collect::<Vec<_>>().await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].method, "Page.screencastFrame");
    }
}
