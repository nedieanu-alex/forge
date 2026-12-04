use std::io::Cursor;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;

use egui::{ColorImage, Context, FullOutput, RawInput};
use forge_core::ui_drive::{UiCall, UiError, UiReply};
use forge_daemon::client::Client;
use forge_paths::DataDir;
use forge_ui::drive::{Answer, DriveContext, UiDriver};
use tokio::sync::{mpsc, watch};

const RECONNECT: Duration = Duration::from_secs(1);

pub struct UiPump {
    driver: UiDriver,
    calls: std_mpsc::Receiver<(u64, UiCall)>,
    answers: mpsc::UnboundedSender<Answer>,
}

impl UiPump {
    pub fn new(
        driver: UiDriver,
        calls: std_mpsc::Receiver<(u64, UiCall)>,
        answers: mpsc::UnboundedSender<Answer>,
    ) -> Self {
        UiPump {
            driver,
            calls,
            answers,
        }
    }

    pub fn before_pass(&mut self, ctx: &Context, raw: &mut RawInput) {
        if !self.driver.busy()
            && let Ok((call, request)) = self.calls.try_recv()
            && let Err(error) = self.driver.submit(call, request)
        {
            let _ = self.answers.send((call, Err(error)));
        }
        self.driver.before_pass(ctx, raw);
    }

    pub fn after_pass(&mut self, ctx: &Context, out: &mut FullOutput, dctx: &DriveContext) {
        if let Some(answer) = self.driver.after_pass(ctx, out, dctx) {
            let _ = self.answers.send(answer);
        }
        if let Some(shot) = self.driver.take_shot() {
            let _ = self.answers.send((shot.call, encode_png(&shot.image)));
        }
    }
}

pub fn encode_png(image: &ColorImage) -> Result<UiReply, UiError> {
    let [width, height] = image.resolution();
    let bytes: Vec<u8> = image
        .pixels()
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect();
    let rgba = image::RgbaImage::from_raw(width as u32, height as u32, bytes)
        .ok_or_else(|| UiError::Unavailable("the screenshot has an inconsistent size".into()))?;
    let mut png = Cursor::new(Vec::new());
    rgba.write_to(&mut png, image::ImageFormat::Png)
        .map_err(|error| UiError::Unavailable(format!("cannot encode the screenshot: {error}")))?;
    Ok(UiReply::Shot {
        png: png.into_inner(),
        width: width as u32,
        height: height as u32,
    })
}

pub struct UiLink {
    shutdown: watch::Sender<bool>,
}

impl Drop for UiLink {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
    }
}

pub fn start(data: &DataDir, ctx: Context) -> (UiLink, UiPump) {
    let (call_tx, call_rx) = std_mpsc::channel();
    let (answer_tx, answer_rx) = mpsc::unbounded_channel();
    let (shutdown, shutdown_rx) = watch::channel(false);
    let data = data.clone();
    let spawned = std::thread::Builder::new()
        .name("forge-ui-drive-link".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::error!(%error, "ui drive link: cannot start the runtime");
                    return;
                }
            };
            runtime.block_on(run(data, ctx, call_tx, answer_rx, shutdown_rx));
        });
    if let Err(error) = spawned {
        tracing::error!(%error, "ui drive link: cannot start the thread");
    }
    let pump = UiPump::new(UiDriver::for_window(), call_rx, answer_tx);
    (UiLink { shutdown }, pump)
}

async fn run(
    data: DataDir,
    ctx: Context,
    calls: std_mpsc::Sender<(u64, UiCall)>,
    mut answers: mpsc::UnboundedReceiver<Answer>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        match host_once(&data, &ctx, &calls, &mut answers, &mut shutdown).await {
            Ok(()) => return,
            Err(error) => tracing::debug!(%error, "ui drive link: not hosting yet"),
        }
        tokio::select! {
            () = tokio::time::sleep(RECONNECT) => {}
            _ = shutdown.changed() => return,
        }
    }
}

async fn host_once(
    data: &DataDir,
    ctx: &Context,
    calls: &std_mpsc::Sender<(u64, UiCall)>,
    answers: &mut mpsc::UnboundedReceiver<Answer>,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<(), forge_daemon::client::ClientError> {
    let mut client = Client::connect(data, "forge-ui-drive").await?;
    client.ui_host().await?;
    tracing::info!("this window is a ui host for agent drive jobs");
    loop {
        tokio::select! {
            _ = shutdown.changed() => return Ok(()),
            incoming = client.next_ui_call() => {
                let (_, call, request) = incoming?;
                if calls.send((call, request)).is_err() {
                    return Ok(());
                }
                ctx.request_repaint();
            }
            answer = answers.recv() => {
                let Some((call, result)) = answer else {
                    return Ok(());
                };
                client.ui_answer(call, result).await?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_core::ui_drive::UiRequest;

    fn snapshot() -> UiCall {
        UiCall {
            project: None,
            request: UiRequest::Snapshot {
                root: None,
                depth: None,
                interactive_only: false,
            },
        }
    }

    #[test]
    fn inbox_hands_calls_to_driver_and_answers_back() {
        let ctx = Context::default();
        let (call_tx, call_rx) = std_mpsc::channel();
        let (answer_tx, mut answer_rx) = mpsc::unbounded_channel();
        let mut pump = UiPump::new(UiDriver::new(), call_rx, answer_tx);
        call_tx.send((7, snapshot())).unwrap();
        let dctx = DriveContext::default();
        let mut answer = None;
        for pass in 0..20 {
            let mut raw = RawInput {
                time: Some(f64::from(pass) / 60.0),
                ..Default::default()
            };
            pump.before_pass(&ctx, &mut raw);
            let mut out = ctx.run_ui(raw, |ui| {
                let _ = ui.button("Go");
            });
            out.textures_delta.clear();
            pump.after_pass(&ctx, &mut out, &dctx);
            if let Ok(found) = answer_rx.try_recv() {
                answer = Some(found);
                break;
            }
        }
        let (call, result) = answer.expect("the driver answered");
        assert_eq!(call, 7);
        match result {
            Ok(UiReply::Snapshot { text, .. }) => assert!(text.contains("Go"), "{text}"),
            other => panic!("unexpected answer {other:?}"),
        }
    }

    #[test]
    fn bad_calls_are_answered_at_once() {
        let (call_tx, call_rx) = std_mpsc::channel();
        let (answer_tx, mut answer_rx) = mpsc::unbounded_channel();
        let mut pump = UiPump::new(UiDriver::new(), call_rx, answer_tx);
        let bad = UiCall {
            project: None,
            request: UiRequest::Key {
                key: "Nope".into(),
                mods: Default::default(),
            },
        };
        call_tx.send((1, bad)).unwrap();
        let mut raw = RawInput::default();
        pump.before_pass(&Context::default(), &mut raw);
        let (call, result) = answer_rx.try_recv().expect("refused at once");
        assert_eq!(call, 1);
        assert!(matches!(result, Err(UiError::Bad(_))), "{result:?}");
    }

    #[test]
    fn screenshots_are_encoded_as_png() {
        let image = ColorImage::filled([3, 2], egui::Color32::TRANSPARENT);
        match encode_png(&image) {
            Ok(UiReply::Shot { png, width, height }) => {
                assert_eq!((width, height), (3, 2));
                assert_eq!(&png[..4], &[137, 80, 78, 71]);
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
