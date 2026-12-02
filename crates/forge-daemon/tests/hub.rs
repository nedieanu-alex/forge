#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use common::{MemStore, new_event};
use forge_core::{EventSeq, ProjectId, Topic};
use forge_daemon::hub::EventHub;

fn hub(capacity: usize) -> EventHub {
    EventHub::new(Arc::new(MemStore::default()), capacity)
}

#[tokio::test]
async fn publish_assigns_increasing_seq() {
    let hub = hub(16);
    let a = hub.publish(new_event("a", 1)).await.unwrap();
    let b = hub.publish(new_event("b", 2)).await.unwrap();
    assert_eq!(a.seq, EventSeq(1));
    assert_eq!(b.seq, EventSeq(2));
}

#[tokio::test]
async fn replay_after_seq_skips_older_events() {
    let hub = hub(16);
    for n in 1..=5 {
        hub.publish(new_event("e", n)).await.unwrap();
    }
    let mut sub = hub.subscribe(Some(EventSeq(3)), None).await.unwrap();
    assert_eq!(sub.next().await.unwrap().unwrap().seq, EventSeq(4));
    assert_eq!(sub.next().await.unwrap().unwrap().seq, EventSeq(5));
}

#[tokio::test]
async fn replay_then_live_in_order() {
    let hub = hub(16);
    hub.publish(new_event("old", 1)).await.unwrap();
    hub.publish(new_event("old", 2)).await.unwrap();
    let mut sub = hub.subscribe(None, None).await.unwrap();
    hub.publish(new_event("live", 3)).await.unwrap();
    let seqs: Vec<u64> = vec![
        sub.next().await.unwrap().unwrap().seq.0,
        sub.next().await.unwrap().unwrap().seq.0,
        sub.next().await.unwrap().unwrap().seq.0,
    ];
    assert_eq!(seqs, vec![1, 2, 3]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replay_then_live_has_no_gap_or_duplicate() {
    const PUBLISHERS: u64 = 4;
    const EACH: u64 = 100;
    let hub = Arc::new(hub(4096));
    let mut tasks = Vec::new();
    for p in 0..PUBLISHERS {
        let hub = Arc::clone(&hub);
        tasks.push(tokio::spawn(async move {
            for n in 0..EACH {
                hub.publish(new_event("load", p * EACH + n)).await.unwrap();
                if n % 10 == 0 {
                    tokio::task::yield_now().await;
                }
            }
        }));
    }
    // Subscribe while publishers are running, so some events are replayed and some are live.
    tokio::task::yield_now().await;
    let mut sub = hub.subscribe(None, None).await.unwrap();
    let mut seen = Vec::new();
    while seen.len() < (PUBLISHERS * EACH) as usize {
        seen.push(sub.next().await.unwrap().unwrap().seq.0);
    }
    for task in tasks {
        task.await.unwrap();
    }
    let expected: Vec<u64> = (1..=PUBLISHERS * EACH).collect();
    assert_eq!(seen, expected);
}

#[tokio::test]
async fn topic_filter_only_delivers_that_topic() {
    let hub = hub(16);
    let wanted = Topic::project(ProjectId(1));
    let mut other = new_event("x", 1);
    other.topic = Topic::project(ProjectId(2));
    let mut mine = new_event("y", 2);
    mine.topic = wanted.clone();
    hub.publish(other.clone()).await.unwrap();
    hub.publish(mine.clone()).await.unwrap();
    let mut sub = hub.subscribe(None, Some(wanted)).await.unwrap();
    hub.publish(other).await.unwrap();
    hub.publish(mine).await.unwrap();
    assert_eq!(sub.next().await.unwrap().unwrap().seq, EventSeq(2));
    assert_eq!(sub.next().await.unwrap().unwrap().seq, EventSeq(4));
}

#[tokio::test]
async fn lagging_subscriber_recovers_from_the_store() {
    let hub = hub(4);
    let mut sub = hub.subscribe(None, None).await.unwrap();
    // 20 events overflow the capacity-4 broadcast buffer while nobody reads.
    for n in 1..=20 {
        hub.publish(new_event("burst", n)).await.unwrap();
    }
    let mut seen = Vec::new();
    for _ in 0..20 {
        seen.push(sub.next().await.unwrap().unwrap().seq.0);
    }
    assert_eq!(seen, (1..=20).collect::<Vec<u64>>());
}
