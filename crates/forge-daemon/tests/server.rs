#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{MemStore, config, data_dir, new_event, start};
use forge_core::EventSeq;
use forge_core::hydra::{HeadCall, McpCap};
use forge_core::ipc::{ClientMsg, IpcErrorCode, PROTOCOL_VERSION, Request, ServerMsg};
use forge_daemon::client::{Client, ClientError};
use forge_daemon::{BusyCounter, DaemonError, connect_raw, serve};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// Read one ServerMsg line; `None` on EOF.
async fn read_msg<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) -> Option<ServerMsg> {
    let mut line = String::new();
    let n = tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
        .await
        .expect("read timed out")
        .unwrap_or(0);
    if n == 0 {
        return None;
    }
    Some(serde_json::from_str(line.trim()).unwrap())
}

fn line(msg: &ClientMsg) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(msg).unwrap();
    bytes.push(b'\n');
    bytes
}

#[tokio::test]
async fn client_server_roundtrip_in_process() {
    let store = Arc::new(MemStore::default());
    let daemon = start(config(&data_dir("roundtrip")), store).await;

    let mut client = Client::connect(&daemon.data, "test").await.unwrap();
    assert_eq!(client.daemon_pid(), std::process::id());
    client.ping().await.unwrap();

    let seq = client.publish(new_event("hello", 1)).await.unwrap();
    assert_eq!(seq, EventSeq(1));

    let status = client.status().await.unwrap();
    assert_eq!(status.pid, std::process::id());
    assert_eq!(status.schema_version, 2);
    assert_eq!(status.last_seq, Some(EventSeq(1)));
    assert!(status.clients >= 1);

    let sub = client.subscribe(None, None).await.unwrap();
    let (got_sub, event) = client.next_event().await.unwrap();
    assert_eq!(
        (got_sub, event.seq, event.kind.as_str()),
        (sub, EventSeq(1), "hello")
    );

    client.unsubscribe(sub).await.unwrap();
    assert!(matches!(
        client.unsubscribe(sub).await,
        Err(ClientError::Rejected(_))
    ));
    drop(client);
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn subscribe_replays_history_then_streams_live_in_order() {
    let daemon = start(config(&data_dir("replay")), Arc::new(MemStore::default())).await;
    let publisher = Client::connect(&daemon.data, "pub").await.unwrap();
    for n in 1..=3 {
        publisher.publish(new_event("old", n)).await.unwrap();
    }
    let mut listener = Client::connect(&daemon.data, "sub").await.unwrap();
    listener.subscribe(Some(EventSeq(1)), None).await.unwrap();
    publisher.publish(new_event("live", 4)).await.unwrap();
    let mut seqs = Vec::new();
    for _ in 0..3 {
        seqs.push(listener.next_event().await.unwrap().1.seq.0);
    }
    assert_eq!(seqs, vec![2, 3, 4]);
    drop((publisher, listener));
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn bad_token_is_rejected() {
    let daemon = start(config(&data_dir("badtoken")), Arc::new(MemStore::default())).await;
    let wrong = "0".repeat(64);
    match Client::connect_with_token(&daemon.data, &wrong, "intruder").await {
        Err(ClientError::Rejected(err)) => assert_eq!(err.code, IpcErrorCode::BadToken),
        Err(other) => panic!("unexpected error {other}"),
        Ok(_) => panic!("wrong token was accepted"),
    }

    // Raw: the daemon answers Bye{BadToken} and closes.
    let io = connect_raw(&daemon.data).await.unwrap();
    let (rd, mut wr) = tokio::io::split(io);
    let mut rd = BufReader::new(rd);
    let hello = ClientMsg::Hello {
        token: wrong,
        protocol: PROTOCOL_VERSION,
        client: "raw".into(),
        build: None,
    };
    wr.write_all(&line(&hello)).await.unwrap();
    match read_msg(&mut rd).await {
        Some(ServerMsg::Bye { reason }) => assert_eq!(reason.code, IpcErrorCode::BadToken),
        other => panic!("unexpected {other:?}"),
    }
    assert!(read_msg(&mut rd).await.is_none());
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn request_before_hello_is_rejected() {
    let daemon = start(config(&data_dir("nohello")), Arc::new(MemStore::default())).await;
    let io = connect_raw(&daemon.data).await.unwrap();
    let (rd, mut wr) = tokio::io::split(io);
    let mut rd = BufReader::new(rd);
    let req = ClientMsg::Request {
        id: 1,
        req: Request::Ping,
    };
    wr.write_all(&line(&req)).await.unwrap();
    match read_msg(&mut rd).await {
        Some(ServerMsg::Bye { reason }) => assert_eq!(reason.code, IpcErrorCode::HelloRequired),
        other => panic!("unexpected {other:?}"),
    }
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn silent_connection_is_closed_after_hello_timeout() {
    let mut cfg = config(&data_dir("silent"));
    cfg.hello_timeout = Duration::from_millis(100);
    let daemon = start(cfg, Arc::new(MemStore::default())).await;
    let io = connect_raw(&daemon.data).await.unwrap();
    let mut rd = BufReader::new(io);
    // Send nothing: the daemon says Bye and closes.
    match read_msg(&mut rd).await {
        Some(ServerMsg::Bye { reason }) => assert_eq!(reason.code, IpcErrorCode::HelloRequired),
        other => panic!("unexpected {other:?}"),
    }
    assert!(read_msg(&mut rd).await.is_none());
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn oversize_frame_closes_the_connection() {
    let mut cfg = config(&data_dir("oversize"));
    cfg.max_frame_bytes = 1024;
    let daemon = start(cfg, Arc::new(MemStore::default())).await;
    let token = forge_daemon::Token::load(&daemon.data).unwrap();
    let io = connect_raw(&daemon.data).await.unwrap();
    let (rd, mut wr) = tokio::io::split(io);
    let mut rd = BufReader::new(rd);
    let hello = ClientMsg::Hello {
        token: token.expose().to_owned(),
        protocol: PROTOCOL_VERSION,
        client: "raw".into(),
        build: None,
    };
    wr.write_all(&line(&hello)).await.unwrap();
    assert!(matches!(
        read_msg(&mut rd).await,
        Some(ServerMsg::Welcome { .. })
    ));
    let mut huge = vec![b'x'; 4096];
    huge.push(b'\n');
    wr.write_all(&huge).await.unwrap();
    match read_msg(&mut rd).await {
        Some(ServerMsg::Bye { reason }) => assert_eq!(reason.code, IpcErrorCode::FrameTooLarge),
        other => panic!("unexpected {other:?}"),
    }
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn hello_over_4_kib_is_refused_before_authentication() {
    // The default frame limit is 16 MiB; the first frame is capped far lower.
    let daemon = start(config(&data_dir("bighello")), Arc::new(MemStore::default())).await;
    let io = connect_raw(&daemon.data).await.unwrap();
    let (rd, mut wr) = tokio::io::split(io);
    let mut rd = BufReader::new(rd);
    let mut big = vec![b'x'; 5 * 1024];
    big.push(b'\n');
    wr.write_all(&big).await.unwrap();
    match read_msg(&mut rd).await {
        Some(ServerMsg::Bye { reason }) => assert_eq!(reason.code, IpcErrorCode::FrameTooLarge),
        other => panic!("unexpected {other:?}"),
    }
    daemon.stop().await.unwrap();
}

#[test]
fn run_takes_the_lock_before_it_opens_the_store() {
    let data = data_dir("run-lock-first");
    let held = forge_daemon::InstanceLock::acquire(&data).unwrap();
    let opened = std::cell::Cell::new(false);
    let result = forge_daemon::run(config(&data), || {
        opened.set(true);
        Ok(Arc::new(MemStore::default()) as Arc<dyn forge_store::Store>)
    });
    assert!(matches!(result, Err(DaemonError::AlreadyRunning)));
    assert!(!opened.get(), "the store was opened without the lock");
    drop(held);
}

#[tokio::test]
async fn second_instance_on_same_data_dir_is_refused() {
    let daemon = start(config(&data_dir("second")), Arc::new(MemStore::default())).await;
    let second = serve(
        config(&daemon.data),
        Arc::new(MemStore::default()),
        std::future::pending::<()>(),
    )
    .await;
    assert!(matches!(second, Err(DaemonError::AlreadyRunning)));
    // The first one is unharmed.
    Client::connect(&daemon.data, "still-ok")
        .await
        .unwrap()
        .ping()
        .await
        .unwrap();
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn connect_without_daemon_is_not_running() {
    let data = data_dir("none");
    assert!(matches!(
        Client::connect(&data, "t").await,
        Err(ClientError::NotRunning)
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn stale_socket_file_is_replaced() {
    let data = data_dir("stale");
    let sock = match data.ipc_endpoint().unwrap() {
        forge_paths::IpcEndpoint::Socket(p) => p,
        other => panic!("unexpected {other:?}"),
    };
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    std::fs::write(&sock, b"stale").unwrap();
    let daemon = start(config(&data), Arc::new(MemStore::default())).await;
    Client::connect(&daemon.data, "t")
        .await
        .unwrap()
        .ping()
        .await
        .unwrap();
    daemon.stop().await.unwrap();
}

#[tokio::test]
async fn shutdown_request_stops_serve() {
    let daemon = start(config(&data_dir("shutdown")), Arc::new(MemStore::default())).await;
    let client = Client::connect(&daemon.data, "t").await.unwrap();
    client.shutdown().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), daemon.task)
        .await
        .expect("serve did not stop")
        .unwrap();
    assert!(result.is_ok());
}

#[tokio::test]
async fn token_is_stable_across_daemon_restarts() {
    let data = data_dir("restart");
    let first = start(config(&data), Arc::new(MemStore::default())).await;
    let token_a = std::fs::read_to_string(data.token_path()).unwrap();
    first.stop().await.unwrap();
    let second = start(config(&data), Arc::new(MemStore::default())).await;
    let token_b = std::fs::read_to_string(data.token_path()).unwrap();
    assert_eq!(token_a, token_b);
    assert_eq!(token_a.trim().len(), 64);
    second.stop().await.unwrap();
}

#[tokio::test]
async fn idle_exit_after_last_client_disconnects() {
    let mut cfg = config(&data_dir("idle"));
    cfg.idle_exit = Some(Duration::from_millis(400));
    let data = cfg.data.clone();
    let task = tokio::spawn(serve(
        cfg,
        Arc::new(MemStore::default()),
        std::future::pending::<()>(),
    ));
    common::wait_ready(&data).await;
    // wait_ready's probe client is already gone; keep one connected.
    let client = Client::connect(&data, "t").await.unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        !task.is_finished(),
        "must not exit while a client is connected"
    );
    client.ping().await.unwrap();
    drop(client);
    let result = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("did not exit after idle")
        .unwrap();
    assert!(result.is_ok());
}

#[tokio::test]
async fn running_work_blocks_idle_exit() {
    let mut cfg = config(&data_dir("busy"));
    cfg.idle_exit = Some(Duration::from_millis(300));
    let busy: BusyCounter = cfg.busy.clone();
    let guard = busy.guard();
    let task = tokio::spawn(serve(
        cfg,
        Arc::new(MemStore::default()),
        std::future::pending::<()>(),
    ));
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!task.is_finished(), "must not exit while work is running");
    drop(guard);
    let result = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("did not exit once idle")
        .unwrap();
    assert!(result.is_ok());
}

#[tokio::test]
async fn heads_request_reaches_daemon_and_maps_rejection() {
    let daemon = start(
        config(&data_dir("heads-wire")),
        Arc::new(MemStore::default()),
    )
    .await;
    let client = Client::connect(&daemon.data, "heads-test").await.unwrap();
    let cap = McpCap::try_from("0123456789abcdef0123456789abcdef").unwrap();
    let result = client.heads(Some(cap), None, HeadCall::List).await;
    match result {
        Err(ClientError::Rejected(err)) => assert_eq!(err.code, IpcErrorCode::HeadRefused),
        other => panic!("unexpected heads result {other:?}"),
    }
    drop(client);
    daemon.stop().await.unwrap();
}
