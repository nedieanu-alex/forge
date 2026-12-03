//! Scripted CDP transport for tests. It never opens sockets or processes.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;

use crate::cdp::{BoxFuture, CdpError, CdpEvent, CdpLink, CdpSession};

/// One recorded CDP command.
#[derive(Debug, Clone, PartialEq)]
pub struct CdpCall {
    /// Session, if any.
    pub session: Option<CdpSession>,
    /// Method.
    pub method: &'static str,
    /// Parameters.
    pub params: Value,
}

#[derive(Default)]
struct FakeState {
    calls: Vec<CdpCall>,
    responses: VecDeque<Result<Value, CdpError>>,
    method_responses: HashMap<&'static str, VecDeque<Result<Value, CdpError>>>,
    events: Vec<CdpEvent>,
}

/// Scripted fake transport.
pub struct FakeCdp {
    state: Mutex<FakeState>,
    events_tx: broadcast::Sender<CdpEvent>,
    live: bool,
}

impl Default for FakeCdp {
    fn default() -> Self {
        let (events_tx, _) = broadcast::channel(128);
        FakeCdp {
            state: Mutex::new(FakeState::default()),
            events_tx,
            live: false,
        }
    }
}

impl FakeCdp {
    /// Empty fake.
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

    /// Fake with canned events.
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

    /// Queue one failed response for one CDP method.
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

    /// Recorded calls.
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
            let mut state = self
                .state
                .lock()
                .map_err(|_| CdpError::Transport("fake CDP lock poisoned".into()))?;
            state.calls.push(CdpCall {
                session,
                method,
                params,
            });
            if let Some(queue) = state.method_responses.get_mut(method)
                && let Some(response) = queue.pop_front()
            {
                return response;
            }
            state.responses.pop_front().unwrap_or_else(|| Ok(json!({})))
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
