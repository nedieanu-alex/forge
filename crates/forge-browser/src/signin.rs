//! Saved sign-in seam. The Vault implementation comes later; models only ever see labels.

use crate::cdp::{BoxFuture, CdpError, CdpLink, CdpSession};

/// Saved sign-in provider.
pub trait SignIns: Send + Sync {
    /// Labels available for one origin. Labels are safe to show to the model; values are not.
    fn labels(&self, origin: &str) -> Vec<String>;

    /// Inject one labelled sign-in inside the daemon. No value is returned or logged.
    fn inject<'a>(
        &'a self,
        cdp: &'a dyn CdpLink,
        tab: CdpSession,
        label: &'a str,
    ) -> BoxFuture<'a, Result<(), CdpError>>;
}

/// Provider used until the Vault milestone exists.
pub struct NoSignIns;

impl SignIns for NoSignIns {
    fn labels(&self, _origin: &str) -> Vec<String> {
        Vec::new()
    }

    fn inject<'a>(
        &'a self,
        _cdp: &'a dyn CdpLink,
        _tab: CdpSession,
        label: &'a str,
    ) -> BoxFuture<'a, Result<(), CdpError>> {
        Box::pin(async move {
            Err(CdpError::Chrome(format!(
                "no saved sign-in named {label} is available"
            )))
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;
    use crate::fake_cdp::FakeCdp;

    #[test]
    fn no_signins_has_no_labels() {
        assert!(NoSignIns.labels("https://example.com").is_empty());
    }

    #[tokio::test]
    async fn no_signins_never_exposes_values() {
        let cdp = FakeCdp::new();
        let err = NoSignIns
            .inject(&cdp, CdpSession("tab".into()), "label")
            .await
            .expect_err("no signins must fail");
        assert!(err.to_string().contains("no saved sign-in"));
        assert!(cdp.calls().is_empty());
    }
}
