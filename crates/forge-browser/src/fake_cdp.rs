//! Scripted CDP transport for tests. It never opens sockets or processes.

use std::collections::VecDeque;
use std::sync::Mutex;

use futures_util::stream::{self, BoxStream};
use serde_json::{Value, json};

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
    events: Vec<CdpEvent>,
}

/// Scripted fake transport.
#[derive(Default)]
pub struct FakeCdp {
    state: Mutex<FakeState>,
}

impl FakeCdp {
    /// Empty fake.
    pub fn new() -> Self {
        Self::default()
    }

    /// Fake with one canned event.
    pub fn with_events(events: Vec<CdpEvent>) -> Self {
        FakeCdp {
            state: Mutex::new(FakeState {
                calls: Vec::new(),
                responses: VecDeque::new(),
                events,
            }),
        }
    }

    /// Queue one successful response.
    pub fn respond(&self, value: Value) {
        if let Ok(mut state) = self.state.lock() {
            state.responses.push_back(Ok(value));
        }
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
            state.responses.pop_front().unwrap_or_else(|| Ok(json!({})))
        })
    }

    fn events(&self) -> BoxStream<'static, CdpEvent> {
        let events = self
            .state
            .lock()
            .map(|state| state.events.clone())
            .unwrap_or_default();
        Box::pin(stream::iter(events))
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
