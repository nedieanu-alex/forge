//! Secret redaction for model-facing browser text. Secrets enter only through the sign-in
//! injection boundary; this module keeps their values out of snapshots, console rows, network
//! rows, steps and replies.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};

use futures_util::stream::BoxStream;
use serde_json::Value;

use crate::cdp::{BoxFuture, CdpError, CdpEvent, CdpLink, CdpSession};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

/// Exact-value secret set for one browser service.
#[derive(Debug, Default)]
pub(crate) struct Redactor {
    secrets: Mutex<BTreeSet<String>>,
}

impl Redactor {
    /// Empty redactor.
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Register one secret value. Empty values are ignored because replacing them would erase
    /// every string.
    pub(crate) fn add_secret(&self, secret: impl Into<String>) {
        let secret = secret.into();
        if !secret.is_empty() {
            lock(&self.secrets).insert(secret);
        }
    }

    /// Replace every registered exact secret occurrence.
    pub(crate) fn redact(&self, text: impl AsRef<str>) -> String {
        let mut out = text.as_ref().to_owned();
        let secrets = lock(&self.secrets).clone();
        for secret in secrets.into_iter().rev() {
            out = out.replace(&secret, "<redacted>");
        }
        out
    }

    /// Whether secrets are registered. Used by tests and cheap diagnostics only.
    #[cfg(test)]
    pub(crate) fn has_secrets(&self) -> bool {
        !lock(&self.secrets).is_empty()
    }
}

/// CDP wrapper passed to the sign-in provider. It observes only the injection traffic and
/// registers text inserted into the page as secret before forwarding the command unchanged.
pub(crate) struct SecretTap<'a> {
    inner: &'a dyn CdpLink,
    redactor: Arc<Redactor>,
}

impl<'a> SecretTap<'a> {
    /// Wrap one CDP link for one sign-in injection.
    pub(crate) fn new(inner: &'a dyn CdpLink, redactor: Arc<Redactor>) -> Self {
        SecretTap { inner, redactor }
    }
}

impl CdpLink for SecretTap<'_> {
    fn send<'a>(
        &'a self,
        session: Option<CdpSession>,
        method: &'static str,
        params: Value,
    ) -> BoxFuture<'a, Result<Value, CdpError>> {
        if method == "Input.insertText"
            && let Some(text) = params.get("text").and_then(Value::as_str)
        {
            self.redactor.add_secret(text.to_owned());
        }
        if method == "Runtime.callFunctionOn"
            && let Some(args) = params.get("arguments").and_then(Value::as_array)
        {
            for value in args.iter().filter_map(|arg| arg.get("value")) {
                collect_secret_strings(value, &self.redactor);
            }
        }
        self.inner.send(session, method, params)
    }

    fn events(&self) -> BoxStream<'static, CdpEvent> {
        self.inner.events()
    }
}

fn collect_secret_strings(value: &Value, redactor: &Arc<Redactor>) {
    match value {
        Value::String(text) => redactor.add_secret(text.clone()),
        Value::Array(values) => {
            for value in values {
                collect_secret_strings(value, redactor);
            }
        }
        Value::Object(map) => {
            for value in map.values() {
                collect_secret_strings(value, redactor);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use serde_json::json;

    use super::*;
    use crate::fake_cdp::FakeCdp;

    #[tokio::test]
    async fn insert_text_through_tap_is_registered_without_changing_cdp() {
        let fake = FakeCdp::new();
        let redactor = Redactor::new();
        let tap = SecretTap::new(&fake, redactor.clone());
        tap.send(
            Some(CdpSession("tab".into())),
            "Input.insertText",
            json!({"text":"s3cret"}),
        )
        .await
        .expect("insert");
        assert!(redactor.has_secrets());
        assert_eq!(redactor.redact("echo s3cret"), "echo <redacted>");
        assert_eq!(fake.calls()[0].params["text"], "s3cret");
    }
}
