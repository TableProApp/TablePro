// The change signal over the fake server's event stream (0159), on tokio's paused clock: a pass takes no time, and an
// hour of waiting is a loop of timers.

use std::sync::Arc;
use std::time::Duration;

use tablepro_keys::encoding::{TeamId, Version};
use tablepro_records::Kind;
use tablepro_sync::api::control::PassReason;
use tablepro_sync::api::events::CloseReason;
use tablepro_sync::api::key_flows::LockCause;
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::state::{KeyPendingRow, PendingFlow, Row, RowKey};
use tablepro_sync::api::transport::{ServiceTransport, TransportError};
use tablepro_sync::engine::{Backoff, Clock, EngineTask, JournalEntry, Pass, QueryCarrier, listen, spawn};
use tablepro_sync::service::ServiceMode;
use tablepro_sync_testing::FakeServer;
use tablepro_sync_testing::service::{ScopeOwner, Streams};
use tokio::time::Instant;
use uuid::Uuid;

use super::harness::{Device, DeviceBuilder, account, connection, id, personal};

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);

struct Running {
    device: Device,
    scheduler: EngineTask,
    listener: EngineTask,
}

impl Running {
    async fn start(device: Device) -> Self {
        device.sync.signal().set_in_front(true);
        let scheduler = spawn(
            Arc::clone(&device.sync) as Arc<dyn Pass>,
            device.wake.clone(),
            device.stop.clone(),
            Backoff::STANDARD,
        );
        let listener = listen(
            Arc::clone(&device.wire) as Arc<dyn ServiceTransport>,
            device.sync.signal().clone(),
            None,
            device.stop.clone(),
            Arc::clone(&device.clock) as Arc<dyn Clock>,
        );
        device.wake.pass_soon(PassReason::Launch);
        tokio::time::sleep(SECOND).await;
        Self {
            device,
            scheduler,
            listener,
        }
    }

    async fn on(server: &Arc<FakeServer>) -> Self {
        Self::start(Device::new(server, "dev_mac").await).await
    }

    fn polls_since(&self, from: Instant) -> Vec<Duration> {
        self.device
            .wire
            .polls
            .lock()
            .unwrap()
            .iter()
            .filter(|at| **at >= from)
            .map(|at| *at - from)
            .collect()
    }

    fn is_open(&self) -> bool {
        self.device.sync.signal().is_open()
    }

    fn save(&self, n: u8, name: &str) {
        self.device.connections.put(&id(n), connection(name));
        self.device.sync.journal().changed(&[JournalEntry {
            kind: Kind::Connection,
            written: vec![id(n)],
            deleted: Vec::new(),
        }]);
    }
}

fn server(streams: Streams) -> Arc<FakeServer> {
    let server = FakeServer::new();
    server.set_streams(streams);
    server
}

fn asked_since(server: &FakeServer, from: Instant) -> Vec<Duration> {
    server
        .streams_asked_at()
        .into_iter()
        .filter(|at| *at >= from)
        .map(|at| at - from)
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_change_elsewhere_is_read_at_once_and_the_poll_slows_down_meanwhile() {
    let server = server(Streams::On);
    let mini = Device::new(&server, "dev_mini").await;
    let mac = Running::on(&server).await;

    let quiet = Instant::now();
    tokio::time::sleep(MINUTE * 20).await;
    let polls = mac.polls_since(quiet).len();
    mini.connections.put(&id(1), connection("Prod"));
    mini.sync().await;
    tokio::time::sleep(SECOND).await;

    assert_eq!(server.streams_asked_at().len(), 1);
    assert_eq!(polls, 4);
    assert_eq!(mac.device.connections.get(&id(1)), Some(connection("Prod")));
}

#[tokio::test(start_paused = true)]
async fn a_server_that_lists_no_events_is_polled_as_before_and_asked_for_no_stream() {
    let server = server(Streams::Off);
    let mac = Running::on(&server).await;

    let from = Instant::now();
    tokio::time::sleep(MINUTE * 20).await;

    assert!(server.streams_asked_at().is_empty());
    assert_eq!(mac.polls_since(from).len(), 20);
}

#[tokio::test(start_paused = true)]
async fn a_stream_a_proxy_holds_back_falls_back_within_5_seconds_and_is_tried_again_after_10_minutes() {
    let server = server(Streams::HeldBack);
    let mac = Running::on(&server).await;

    let from = Instant::now();
    tokio::time::sleep(SECOND * 5).await;
    let open = mac.is_open();
    tokio::time::sleep(MINUTE * 10 - SECOND * 5).await;
    let polls = mac.polls_since(from).len();
    let asked = server.streams_asked_at().len();
    tokio::time::sleep(SECOND * 10).await;

    assert!(!open);
    assert_eq!((polls, asked), (10, 1));
    assert_eq!(server.streams_asked_at().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_change_the_stream_never_told_is_read_by_the_slow_poll() {
    let server = server(Streams::On);
    let mini = Device::new(&server, "dev_mini").await;
    let mac = Running::on(&server).await;
    server.lose_events(true);

    mini.connections.put(&id(1), connection("Prod"));
    mini.sync().await;
    tokio::time::sleep(MINUTE * 5).await;

    assert!(mac.is_open());
    assert_eq!(mac.device.connections.get(&id(1)), Some(connection("Prod")));
}

#[tokio::test(start_paused = true)]
async fn a_change_between_two_streams_is_read_when_the_next_one_opens() {
    let server = server(Streams::On);
    let mini = Device::new(&server, "dev_mini").await;
    let mac = Running::on(&server).await;
    tokio::time::sleep(MINUTE * 6).await;
    server.lose_events(true);

    server.end_streams(Some(CloseReason::Shutdown));
    mini.connections.put(&id(1), connection("Prod"));
    mini.sync().await;
    tokio::time::sleep(SECOND * 31).await;

    assert!(mac.is_open());
    assert_eq!(mac.device.connections.get(&id(1)), Some(connection("Prod")));
}

#[tokio::test(start_paused = true)]
async fn a_stream_that_opens_reads_what_moved_before_it() {
    let server = server(Streams::On);
    let mini = Device::new(&server, "dev_mini").await;
    let mac = Running::on(&server).await;
    mac.device.sync.signal().set_in_front(false);
    tokio::time::sleep(SECOND * 10).await;
    mini.connections.put(&id(1), connection("Prod"));
    mini.sync().await;
    let before = mac.device.connections.get(&id(1));

    mac.device.sync.signal().set_in_front(true);
    tokio::time::sleep(SECOND * 5).await;

    assert_eq!(before, None);
    assert_eq!(mac.device.connections.get(&id(1)), Some(connection("Prod")));
}

#[tokio::test(start_paused = true)]
async fn a_signal_another_pass_answered_starts_none() {
    let server = server(Streams::On);
    let mac = Running::on(&server).await;
    tokio::time::sleep(MINUTE * 7).await;

    let from = Instant::now();
    server.tell(personal());
    tokio::time::sleep(SECOND / 10).await;
    server.tell(personal());
    tokio::time::sleep(SECOND / 10).await;
    mac.device.wake.pass_soon(PassReason::Foreground);
    tokio::time::sleep(SECOND * 10).await;

    assert_eq!(mac.polls_since(from).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_half_open_connection_is_dropped_after_45_seconds_of_silence() {
    let server = server(Streams::HalfOpen);
    let mac = Running::on(&server).await;
    let opened = server.streams_asked_at()[0];
    tokio::time::sleep_until(opened + SECOND * 44).await;
    let still_open = mac.is_open();
    server.set_streams(Streams::On);

    tokio::time::sleep_until(opened + SECOND * 46).await;
    let dropped = !mac.is_open() || server.streams_asked_at().len() == 2;
    tokio::time::sleep_until(opened + SECOND * 76).await;

    assert!(still_open && dropped);
    assert_eq!(server.streams_asked_at().len(), 2);
    assert!(mac.is_open());
}

#[tokio::test(start_paused = true)]
async fn each_end_of_a_stream_is_followed_as_its_reason_asks() {
    let together = [
        Some(CloseReason::Shutdown),
        Some(CloseReason::Unavailable),
        Some(CloseReason::Other),
        None,
    ];
    let alone = [Some(CloseReason::TokenExpired), Some(CloseReason::AccessChanged)];
    for (reasons, poll_within, open_within) in [
        (together.as_slice(), SECOND * 30, SECOND * 30),
        (alone.as_slice(), Duration::ZERO, SECOND * 5),
    ] {
        for reason in reasons {
            let server = server(Streams::On);
            let mac = Running::on(&server).await;
            tokio::time::sleep(MINUTE * 7).await;

            let ended = Instant::now();
            server.end_streams(*reason);
            tokio::time::sleep(SECOND * 35).await;

            let (polls, asked) = (mac.polls_since(ended), asked_since(&server, ended));
            assert!(polls[0] <= poll_within + SECOND / 100, "{reason:?} {polls:?}");
            assert_eq!(asked.len(), 1, "{reason:?}");
            assert!(asked[0] <= open_within + SECOND / 100, "{reason:?} {asked:?}");
            assert!(mac.is_open());
        }
    }
}

// The first may come from this device's own earlier open, which reached the server late. The second is another client.
#[tokio::test(start_paused = true)]
async fn a_replaced_stream_opens_once_more_much_later_and_a_second_one_never_again() {
    let server = server(Streams::On);
    let mac = Running::on(&server).await;
    tokio::time::sleep(MINUTE * 7).await;

    let first = Instant::now();
    server.end_streams(Some(CloseReason::Replaced));
    tokio::time::sleep(MINUTE * 16).await;
    let (asked, polls) = (asked_since(&server, first), mac.polls_since(first));
    let open = mac.is_open();
    let second = Instant::now();
    server.end_streams(Some(CloseReason::Replaced));
    tokio::time::sleep(MINUTE * 60).await;

    assert_eq!(asked.len(), 1);
    assert!(asked[0] >= MINUTE * 5 && asked[0] <= MINUTE * 15, "{asked:?}");
    assert!(polls[0] <= MINUTE && polls.len() >= 4, "{polls:?}");
    assert!(open);
    assert!(asked_since(&server, second).is_empty());
    assert!((59..=61).contains(&mac.polls_since(second).len()));
}

// The server stays away, so each device goes back to its poll.
#[tokio::test(start_paused = true)]
async fn every_device_does_not_come_back_at_one_moment_after_a_shutdown() {
    let server = server(Streams::On);
    let mut devices = Vec::new();
    for n in 0..20 {
        devices.push(Running::start(Device::new(&server, &format!("dev_{n}")).await).await);
    }
    tokio::time::sleep(MINUTE * 7).await;

    let ended = Instant::now();
    server.set_streams(Streams::Refused(TransportError::NotFound));
    server.end_streams(Some(CloseReason::Shutdown));
    tokio::time::sleep(SECOND * 31).await;
    let asked = asked_since(&server, ended);
    tokio::time::sleep(MINUTE * 2).await;

    let (first, last) = (asked.iter().min().unwrap(), asked.iter().max().unwrap());
    assert!(asked.len() >= 20, "{asked:?}");
    assert!(*last - *first > SECOND * 10, "{asked:?}");
    let mut polls = [0; 152];
    for at in devices.iter().flat_map(|device| device.polls_since(ended)) {
        polls[usize::try_from(at.as_secs()).unwrap()] += 1;
    }
    assert!(polls.iter().sum::<u32>() >= 60, "{polls:?}");
    assert!(polls.iter().all(|in_one_second| *in_one_second <= 8), "{polls:?}");
}

// A server may ask for a poll slower than the one beside a stream, and then neither end nor opening changes the pace.
#[tokio::test(start_paused = true)]
async fn a_stream_that_leaves_the_pace_as_it_was_moves_no_poll() {
    let server = server(Streams::On);
    server.set_poll_secs(600);
    let from = Instant::now();
    let mac = Running::on(&server).await;
    tokio::time::sleep(SECOND * 10).await;
    server.end_streams(Some(CloseReason::AccessChanged));
    tokio::time::sleep(MINUTE * 11).await;

    let settled: Vec<_> = mac.polls_since(from).into_iter().filter(|at| *at > MINUTE).collect();
    assert_eq!(asked_since(&server, from).len(), 2);
    assert_eq!(settled.len(), 1, "{settled:?}");
    assert!(settled[0] >= SECOND * 600, "{settled:?}");
}

// The next poll is minutes away while the stream works, so a pass that failed for good may not be the signal's last.
#[tokio::test(start_paused = true)]
async fn a_signal_whose_pass_failed_is_asked_for_again_at_the_poll_s_pace() {
    let server = server(Streams::On);
    let mini = Device::new(&server, "dev_mini").await;
    let mac = Running::on(&server).await;
    tokio::time::sleep(MINUTE * 5 + SECOND * 10).await;
    server.lose_events(true);
    mini.connections.put(&id(1), connection("Prod"));
    mini.sync().await;
    server.lose_events(false);

    let from = Instant::now();
    server.fail_next(TransportError::ValidationFailed);
    server.tell(personal());
    tokio::time::sleep(SECOND).await;
    let failed = mac.device.connections.get(&id(1));
    tokio::time::sleep(SECOND * 60).await;
    let read = mac.device.connections.get(&id(1));
    tokio::time::sleep(SECOND * 120).await;

    assert_eq!(failed, None);
    assert_eq!(read, Some(connection("Prod")));
    assert_eq!(mac.polls_since(from).len(), 2);
}

// Every report tells the whole team, the device that sent it too.
#[tokio::test(start_paused = true)]
async fn stopped_devices_do_not_keep_their_team_syncing_with_their_reports() {
    let server = server(Streams::On);
    let team = TeamId(Uuid::from_u128(7));
    server.add_team(team, &[(account(), Role::Admin)]);
    let mac = Running::on(&server).await;
    let mini = Running::start(Device::new(&server, "dev_mini").await).await;
    let version = Version::new(1).unwrap();
    let reports = |running: &Running| running.device.wire.stop_reports.lock().unwrap().clone();

    mac.device.keys.stop_team(team, version);
    mini.device.keys.stop_team(team, version);
    server.tell(ScopeOwner::Team(team));
    tokio::time::sleep(SECOND * 30).await;
    let first = (reports(&mac), reports(&mini));
    tokio::time::sleep(MINUTE * 5).await;
    let from = Instant::now();
    tokio::time::sleep(MINUTE * 20).await;
    let (polls, sent) = (mac.polls_since(from).len(), reports(&mac).len());
    let newer = Version::new(2).unwrap();
    mac.device.keys.stop_team(team, newer);
    server.tell(ScopeOwner::Team(team));
    tokio::time::sleep(MINUTE).await;

    // One at once, then one with each full poll, five minutes apart: the server may have lost the row meanwhile.
    assert!((5..=7).contains(&sent), "{sent} reports");
    assert!(polls <= 4 * 3, "{polls} polls");
    assert_eq!(first, (vec![version], vec![version]));
    assert!(reports(&mac).contains(&newer));
}

// The withdrawal goes as its flow resumes, before the pass sends any report, and takes the server's row with it.
#[tokio::test]
async fn a_team_stopped_again_at_the_same_version_after_a_withdrawal_is_reported_by_the_next_signal() {
    let server = server(Streams::On);
    let team = TeamId(Uuid::from_u128(7));
    server.add_team(team, &[(account(), Role::Admin)]);
    let mac = Device::new(&server, "dev_mac").await;
    let version = Version::new(1).unwrap();
    let flow = PendingFlow::StopWithdrawal { team };
    let reports = || mac.wire.stop_reports.lock().unwrap().len();
    mac.keys.stop_team(team, version);
    mac.sync().await;
    mac.sync.run_pass(PassReason::Signal).await.unwrap();
    let before = reports();

    let mut txn = mac.state.begin().await.unwrap();
    txn.put(Row::KeyPending(KeyPendingRow {
        flow,
        state: Vec::new(),
    }))
    .await
    .unwrap();
    txn.commit().await.unwrap();
    mac.sync.run_pass(PassReason::Signal).await.unwrap();
    let again = reports();
    let mut txn = mac.state.begin().await.unwrap();
    txn.delete(&RowKey::KeyPending(flow)).await.unwrap();
    txn.commit().await.unwrap();
    mac.sync.run_pass(PassReason::Signal).await.unwrap();

    assert_eq!((before, again, reports()), (1, 2, 2));
}

#[tokio::test(start_paused = true)]
async fn a_burst_runs_a_few_passes_and_its_last_change_is_read() {
    let server = server(Streams::On);
    let mini = Device::new(&server, "dev_mini").await;
    let mac = Running::on(&server).await;
    tokio::time::sleep(MINUTE * 7).await;

    let from = Instant::now();
    for n in 0..60_u32 {
        mini.connections.put(&id(1), connection(&format!("Prod {n}")));
        mini.sync().await;
        tokio::time::sleep(SECOND * 2).await;
    }
    tokio::time::sleep(MINUTE).await;

    let polls = mac.polls_since(from).len();
    assert!(polls <= 9, "{polls}");
    assert_eq!(mac.device.connections.get(&id(1)), Some(connection("Prod 59")));
}

// The stream tells a device of its own pushes, so saving all day would double its passes.
#[tokio::test(start_paused = true)]
async fn the_echo_of_its_own_pushes_costs_no_more_than_polling() {
    let server = server(Streams::On);
    let mac = Running::on(&server).await;

    let from = Instant::now();
    let saves = 180_u32;
    for n in 0..saves {
        mac.save(1, &format!("Prod {n}"));
        tokio::time::sleep(SECOND * 10).await;
    }

    let polls = mac.polls_since(from).len();
    assert!(polls <= saves as usize + 30 + 7 + 6, "{polls}");
}

#[tokio::test(start_paused = true)]
async fn a_server_that_says_changed_every_second_gets_no_more_than_polling_and_a_few() {
    let server = server(Streams::On);
    let mac = Running::on(&server).await;

    let from = Instant::now();
    for _ in 0..3 * 60 * 60 {
        server.tell(personal());
        tokio::time::sleep(SECOND).await;
    }

    let polls = mac.polls_since(from).len();
    assert!(polls <= 180 + 7 + 36, "{polls}");
}

#[tokio::test(start_paused = true)]
async fn a_server_that_ends_every_stream_at_once_is_asked_less_and_less() {
    for reason in [None, Some(CloseReason::TokenExpired), Some(CloseReason::Shutdown)] {
        let server = server(Streams::EndAtOnce(reason));
        let mac = Running::on(&server).await;

        let from = Instant::now();
        tokio::time::sleep(MINUTE * 60 * 6).await;

        let asked = asked_since(&server, from).len();
        let polls = mac.polls_since(from).len();
        assert!((5..=30).contains(&asked), "{reason:?} {asked}");
        assert!((355..=360 + 2 * asked + 2).contains(&polls), "{reason:?} {polls}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_refused_stream_leaves_the_poll_at_its_pace_and_is_tried_less_and_less() {
    let server = server(Streams::Refused(TransportError::Server {
        status: 503,
        code: "events_unavailable".to_owned(),
        retry_after_ms: None,
    }));
    let mac = Running::on(&server).await;

    let from = Instant::now();
    tokio::time::sleep(MINUTE * 60 * 6).await;

    let asked = asked_since(&server, from).len();
    assert!((5..=30).contains(&asked), "{asked}");
    assert_eq!(mac.polls_since(from).len(), 360);
}

// Timers stand still while the device sleeps, so only the wall clock tells the stream is old.
#[tokio::test(start_paused = true)]
async fn a_stream_from_before_a_sleep_is_dropped_soon_after_the_wake() {
    let server = server(Streams::HalfOpen);
    let mac = Running::on(&server).await;
    server.set_streams(Streams::On);

    let woken = Instant::now();
    mac.device.clock.advance(60 * 60 * 1_000);
    tokio::time::sleep(SECOND * 16).await;
    let dropped = !mac.is_open() || server.streams_asked_at().len() == 2;
    tokio::time::sleep(MINUTE).await;

    assert!(dropped);
    assert!(mac.is_open());
    assert!(!mac.polls_since(woken).is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_network_coming_back_opens_a_new_stream_whatever_the_wait_was() {
    let server = server(Streams::HeldBack);
    let mac = Running::on(&server).await;
    tokio::time::sleep(SECOND * 10).await;
    server.set_streams(Streams::On);

    mac.device.wake.pass_soon(PassReason::NetworkBack);
    tokio::time::sleep(SECOND * 6).await;
    let after_wait = mac.is_open();
    mac.device.wake.pass_soon(PassReason::NetworkBack);
    tokio::time::sleep(SECOND * 6).await;

    assert!(after_wait);
    assert_eq!(server.streams_asked_at().len(), 3);
    assert_eq!(server.open_streams(), 1);
}

#[tokio::test(start_paused = true)]
async fn ending_the_engine_closes_its_stream_at_once() {
    let server = server(Streams::On);
    let mac = Running::on(&server).await;
    let open = server.open_streams();

    let closing = Instant::now();
    mac.scheduler.end().await;
    mac.listener.end().await;

    assert_eq!((open, server.open_streams()), (1, 0));
    assert_eq!(closing.elapsed(), Duration::ZERO);
    assert!(!mac.device.sync.signal().is_open());
}

#[tokio::test(start_paused = true)]
async fn a_device_removed_while_connected_locks_and_opens_no_stream_again() {
    let server = server(Streams::On);
    let mac = Running::on(&server).await;
    tokio::time::sleep(MINUTE * 7).await;

    let removed = Instant::now();
    server.remove_row(&mac.device.wire.client.device_row);
    server.end_streams(Some(CloseReason::AccessChanged));
    tokio::time::sleep(SECOND).await;
    let locked = mac.device.hooks.locked();
    tokio::time::sleep(MINUTE * 60).await;

    assert_eq!(locked, Some(LockCause::DeviceRemoved));
    assert!(asked_since(&server, removed).len() <= 1);
    assert_eq!(server.open_streams(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_signed_out_answer_opens_no_stream_until_a_poll_gets_through() {
    let server = server(Streams::Refused(TransportError::SignedOut));
    let mac = Running::on(&server).await;
    server.set_streams(Streams::On);

    tokio::time::sleep(SECOND * 50).await;
    let before = server.streams_asked_at().len();
    tokio::time::sleep(MINUTE).await;

    assert_eq!(before, 1);
    assert!(mac.is_open());
}

#[tokio::test(start_paused = true)]
async fn a_stopped_provider_and_an_app_out_of_sight_hold_no_stream_and_run_no_pass_for_one() {
    let server = server(Streams::On);
    let mac = Running::on(&server).await;

    mac.device.stop.stop();
    tokio::time::sleep(SECOND).await;
    let (stopped, from) = (server.open_streams(), Instant::now());
    server.tell(personal());
    tokio::time::sleep(MINUTE * 30).await;
    let polls = mac.polls_since(from).len();
    mac.device.stop.resume();
    tokio::time::sleep(SECOND).await;
    let resumed = server.open_streams();
    mac.device.sync.signal().set_in_front(false);
    tokio::time::sleep(SECOND).await;
    let hidden = server.open_streams();
    let from = Instant::now();
    tokio::time::sleep(MINUTE * 10).await;
    let hidden_polls = mac.polls_since(from).len();
    mac.device.sync.signal().set_in_front(true);
    tokio::time::sleep(SECOND).await;

    assert_eq!((stopped, polls, resumed, hidden), (0, 0, 1, 0));
    assert!((9..=11).contains(&hidden_polls), "{hidden_polls}");
    assert_eq!(server.open_streams(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_device_with_sync_off_opens_a_stream_only_for_a_team() {
    let server = server(Streams::On);
    let mac = Running::start(
        DeviceBuilder::new(&server, "dev_mac")
            .teams_only(QueryCarrier::nobody())
            .build()
            .await,
    )
    .await;
    tokio::time::sleep(MINUTE * 5).await;
    let alone = server.streams_asked_at().len();

    server.add_team(TeamId(Uuid::from_u128(7)), &[(account(), Role::Member)]);
    tokio::time::sleep(MINUTE * 2).await;

    assert_eq!(alone, 0);
    assert!(mac.is_open());
}

#[tokio::test(start_paused = true)]
async fn turning_sync_off_closes_the_stream_though_the_server_no_longer_answers() {
    let server = server(Streams::On);
    let mac = Running::on(&server).await;
    let open = mac.is_open();

    for _ in 0..10 {
        server.fail_next(TransportError::Network {
            detail: "unreachable".to_owned(),
        });
    }
    mac.device.sync.set_mode(ServiceMode::TeamsOnly).await;
    tokio::time::sleep(SECOND).await;

    assert!(open);
    assert_eq!(server.open_streams(), 0);
}

// What the stream says of the history scope, which moves with every query run elsewhere, is nothing to a device whose
// personal data rests.
#[tokio::test(start_paused = true)]
async fn a_history_change_asks_no_pass_of_a_device_that_syncs_none() {
    let server = server(Streams::On);
    server.add_team(TeamId(Uuid::from_u128(7)), &[(account(), Role::Member)]);
    let teams = Running::start(
        DeviceBuilder::new(&server, "dev_mac")
            .teams_only(QueryCarrier::nobody())
            .build()
            .await,
    )
    .await;
    let all = Running::start(Device::new(&server, "dev_mini").await).await;
    tokio::time::sleep(MINUTE * 6 + SECOND * 10).await;

    let from = Instant::now();
    server.tell(ScopeOwner::History(account()));
    tokio::time::sleep(SECOND * 5).await;

    assert!(teams.polls_since(from).is_empty());
    assert_eq!(all.polls_since(from).len(), 1);
}
