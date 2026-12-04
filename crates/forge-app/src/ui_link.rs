use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::time::{Duration, Instant};

use egui::{ColorImage, Context, FullOutput, RawInput};
use forge_core::ui_drive::{UiCall, UiError, UiReply};
use forge_daemon::client::Client;
use forge_daemon::ui_wire::deadline_for;
use forge_paths::DataDir;
use forge_ui::drive::{Answer, DriveContext, UiDriver};
use tokio::sync::{mpsc, watch};

const RECONNECT: Duration = Duration::from_secs(1);
const QUEUE_CAP: usize = 8;
const EXPIRY_MARGIN: Duration = Duration::from_millis(500);

pub struct Queued {
    epoch: u64,
    call: u64,
    request: UiCall,
    arrived: Instant,
}

impl Queued {
    fn expired(&self) -> bool {
        self.arrived.elapsed() + EXPIRY_MARGIN >= deadline_for(&self.request.request)
    }
}

type Tagged = (u64, Answer);

enum Enqueued {
    Queued,
    Refused(UiError),
    Closed,
}

fn queue() -> (std_mpsc::SyncSender<Queued>, std_mpsc::Receiver<Queued>) {
    std_mpsc::sync_channel(QUEUE_CAP)
}

fn enqueue(calls: &std_mpsc::SyncSender<Queued>, queued: Queued) -> Enqueued {
    match calls.try_send(queued) {
        Ok(()) => Enqueued::Queued,
        Err(std_mpsc::TrySendError::Full(_)) => Enqueued::Refused(UiError::Busy),
        Err(std_mpsc::TrySendError::Disconnected(_)) => Enqueued::Closed,
    }
}

pub struct UiPump {
    fresh: fn() -> UiDriver,
    driver: UiDriver,
    epoch: Arc<AtomicU64>,
    seen: u64,
    calls: std_mpsc::Receiver<Queued>,
    answers: mpsc::UnboundedSender<Tagged>,
}

impl UiPump {
    pub fn new(
        fresh: fn() -> UiDriver,
        epoch: Arc<AtomicU64>,
        calls: std_mpsc::Receiver<Queued>,
        answers: mpsc::UnboundedSender<Tagged>,
    ) -> Self {
        UiPump {
            fresh,
            driver: fresh(),
            epoch,
            seen: 0,
            calls,
            answers,
        }
    }

    fn send(&self, answer: Answer) {
        let _ = self.answers.send((self.seen, answer));
    }

    pub fn before_pass(&mut self, ctx: &Context, raw: &mut RawInput) {
        let epoch = self.epoch.load(Ordering::Acquire);
        if epoch != self.seen {
            self.seen = epoch;
            self.driver = (self.fresh)();
        }
        while !self.driver.busy() {
            let Ok(queued) = self.calls.try_recv() else {
                break;
            };
            if queued.epoch != self.seen {
                continue;
            }
            if queued.expired() {
                self.send((queued.call, Err(UiError::NotVisible)));
                continue;
            }
            if let Err(error) = self.driver.submit(queued.call, queued.request) {
                self.send((queued.call, Err(error)));
            }
        }
        self.driver.before_pass(ctx, raw);
    }

    pub fn after_pass(&mut self, ctx: &Context, out: &mut FullOutput, dctx: &DriveContext) {
        if let Some(answer) = self.driver.after_pass(ctx, out, dctx) {
            self.send(answer);
        }
        if let Some(shot) = self.driver.take_shot() {
            self.send((shot.call, encode_png(&shot.image)));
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
    let (call_tx, call_rx) = queue();
    let (answer_tx, answer_rx) = mpsc::unbounded_channel();
    let (shutdown, shutdown_rx) = watch::channel(false);
    let epoch = Arc::new(AtomicU64::new(0));
    let link = Hosting {
        ctx,
        calls: call_tx,
        epoch: Arc::clone(&epoch),
    };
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
            runtime.block_on(run(data, link, answer_rx, shutdown_rx));
        });
    if let Err(error) = spawned {
        tracing::error!(%error, "ui drive link: cannot start the thread");
    }
    let pump = UiPump::new(UiDriver::for_window, epoch, call_rx, answer_tx);
    (UiLink { shutdown }, pump)
}

struct Hosting {
    ctx: Context,
    calls: std_mpsc::SyncSender<Queued>,
    epoch: Arc<AtomicU64>,
}

async fn run(
    data: DataDir,
    link: Hosting,
    mut answers: mpsc::UnboundedReceiver<Tagged>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        match host_once(&data, &link, &mut answers, &mut shutdown).await {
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
    link: &Hosting,
    answers: &mut mpsc::UnboundedReceiver<Tagged>,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<(), forge_daemon::client::ClientError> {
    let mut client = Client::connect(data, "forge-ui-drive").await?;
    client.ui_host().await?;
    let epoch = link.epoch.fetch_add(1, Ordering::AcqRel) + 1;
    link.ctx.request_repaint();
    tracing::info!("this window is a ui host for agent drive jobs");
    loop {
        tokio::select! {
            _ = shutdown.changed() => return Ok(()),
            incoming = client.next_ui_call() => {
                let (_, call, request) = incoming?;
                let queued = Queued { epoch, call, request, arrived: Instant::now() };
                match enqueue(&link.calls, queued) {
                    Enqueued::Queued => link.ctx.request_repaint(),
                    Enqueued::Refused(error) => client.ui_answer(call, Err(error)).await?,
                    Enqueued::Closed => return Ok(()),
                }
            }
            answer = answers.recv() => {
                let Some((tag, (call, result))) = answer else {
                    return Ok(());
                };
                if tag == epoch {
                    client.ui_answer(call, result).await?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_core::ui_drive::{UiCondition, UiRequest};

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

    fn queued(epoch: u64, call: u64, request: UiCall) -> Queued {
        Queued {
            epoch,
            call,
            request,
            arrived: Instant::now(),
        }
    }

    fn wait_forever() -> UiCall {
        UiCall {
            project: None,
            request: UiRequest::WaitFor {
                condition: UiCondition::TextVisible("never shown".into()),
                timeout_s: 30,
            },
        }
    }

    struct Rig {
        ctx: Context,
        epoch: Arc<AtomicU64>,
        calls: std_mpsc::SyncSender<Queued>,
        answers: mpsc::UnboundedReceiver<Tagged>,
        pump: UiPump,
        pass: u32,
    }

    impl Rig {
        fn new() -> Self {
            let (calls, call_rx) = queue();
            let (answer_tx, answers) = mpsc::unbounded_channel();
            let epoch = Arc::new(AtomicU64::new(1));
            let pump = UiPump::new(UiDriver::new, Arc::clone(&epoch), call_rx, answer_tx);
            Rig {
                ctx: Context::default(),
                epoch,
                calls,
                answers,
                pump,
                pass: 0,
            }
        }

        fn frame(&mut self) {
            let mut raw = RawInput {
                time: Some(f64::from(self.pass) / 60.0),
                ..Default::default()
            };
            self.pass += 1;
            self.pump.before_pass(&self.ctx, &mut raw);
            let mut out = self.ctx.run_ui(raw, |ui| {
                let _ = ui.button("Go");
            });
            out.textures_delta.clear();
            self.pump
                .after_pass(&self.ctx, &mut out, &DriveContext::default());
        }
    }

    #[test]
    fn inbox_hands_calls_to_driver_and_answers_back() {
        let mut rig = Rig::new();
        rig.calls.send(queued(1, 7, snapshot())).unwrap();
        let mut answer = None;
        for _ in 0..20 {
            rig.frame();
            if let Ok(found) = rig.answers.try_recv() {
                answer = Some(found);
                break;
            }
        }
        let (tag, (call, result)) = answer.expect("the driver answered");
        assert_eq!((tag, call), (1, 7));
        match result {
            Ok(UiReply::Snapshot { text, .. }) => assert!(text.contains("Go"), "{text}"),
            other => panic!("unexpected answer {other:?}"),
        }
    }

    #[test]
    fn bad_calls_are_answered_at_once() {
        let mut rig = Rig::new();
        let bad = UiCall {
            project: None,
            request: UiRequest::Key {
                key: "Nope".into(),
                mods: Default::default(),
            },
        };
        rig.calls.send(queued(1, 1, bad)).unwrap();
        let mut raw = RawInput::default();
        rig.pump.before_pass(&rig.ctx, &mut raw);
        let (_, (call, result)) = rig.answers.try_recv().expect("refused at once");
        assert_eq!(call, 1);
        assert!(matches!(result, Err(UiError::Bad(_))), "{result:?}");
    }

    #[test]
    fn expired_call_is_refused_not_run() {
        let mut rig = Rig::new();
        let click = UiCall {
            project: None,
            request: UiRequest::Click {
                target: "title_bar".parse().unwrap(),
                double: false,
                secondary: false,
            },
        };
        let mut stale = queued(1, 3, click);
        stale.arrived = Instant::now()
            .checked_sub(deadline_for(&stale.request.request))
            .expect("the clock reaches back one deadline");
        rig.calls.send(stale).unwrap();
        let mut raw = RawInput::default();
        rig.pump.before_pass(&rig.ctx, &mut raw);
        assert!(!rig.pump.driver.busy(), "an expired call must never start");
        assert!(raw.events.is_empty());
        let (_, (call, result)) = rig.answers.try_recv().expect("refused at once");
        assert_eq!((call, result), (3, Err(UiError::NotVisible)));
    }

    #[test]
    fn queue_is_bounded() {
        let (calls, receiver) = queue();
        for call in 0..QUEUE_CAP as u64 {
            assert!(matches!(
                enqueue(&calls, queued(1, call, snapshot())),
                Enqueued::Queued
            ));
        }
        assert!(matches!(
            enqueue(&calls, queued(1, 99, snapshot())),
            Enqueued::Refused(UiError::Busy)
        ));
        drop(receiver);
        assert!(matches!(
            enqueue(&calls, queued(1, 100, snapshot())),
            Enqueued::Closed
        ));
    }

    #[test]
    fn reconnect_clears_queue_and_job() {
        let mut rig = Rig::new();
        rig.calls.send(queued(1, 1, wait_forever())).unwrap();
        rig.calls.send(queued(1, 2, snapshot())).unwrap();
        rig.frame();
        assert!(rig.pump.driver.busy());

        rig.epoch.store(2, Ordering::Release);
        rig.calls.send(queued(2, 3, snapshot())).unwrap();
        let mut answered = Vec::new();
        for _ in 0..20 {
            rig.frame();
            while let Ok(answer) = rig.answers.try_recv() {
                answered.push((answer.0, answer.1.0));
            }
        }
        assert_eq!(answered, [(2, 3)]);
        assert!(!rig.pump.driver.busy());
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
