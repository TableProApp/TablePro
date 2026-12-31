// A wake runs a pass soon, one for many, never beside another, never inside a delay the network did not cause.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_sync::api::cloudkit::CloudKitFailure;
use tablepro_sync::api::control::PassReason;
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::transport::TransportError;
use tablepro_sync::engine::{Backoff, Pass, StopSignal, Wake, offline, spawn};
use tokio::sync::Notify;
use tokio::time::Instant;

// Records each pass; the first fail with the errors given, and a gate holds each open until the test lets it go.
struct Recorder {
    passes: Mutex<Vec<(PassReason, Instant)>>,
    failures: Mutex<VecDeque<SyncError>>,
    poll: Duration,
    takes: Duration,
    gate: Option<Arc<Notify>>,
    // How many more passes have a key flow ask for the next one, and the wake it asks. An approval poll resumes none.
    asks: Mutex<Option<(usize, Wake)>>,
    running: AtomicUsize,
    overlapped: AtomicBool,
    done: Notify,
}

impl Recorder {
    fn new(failures: Vec<SyncError>, poll: Duration, gate: Option<Arc<Notify>>) -> Arc<Self> {
        Arc::new(Self {
            passes: Mutex::default(),
            failures: Mutex::new(failures.into()),
            poll,
            takes: Duration::ZERO,
            gate,
            asks: Mutex::default(),
            running: AtomicUsize::new(0),
            overlapped: AtomicBool::new(false),
            done: Notify::new(),
        })
    }

    fn passes(&self) -> Vec<(PassReason, Instant)> {
        self.passes.lock().unwrap().clone()
    }

    fn reasons(&self) -> Vec<PassReason> {
        self.passes().into_iter().map(|(why, _)| why).collect()
    }
}

#[async_trait]
impl Pass for Recorder {
    async fn pass(&self, why: PassReason) -> Result<(), SyncError> {
        if self.running.fetch_add(1, Ordering::SeqCst) > 0 {
            self.overlapped.store(true, Ordering::SeqCst);
        }
        self.passes.lock().unwrap().push((why, Instant::now()));
        if let Some(gate) = &self.gate {
            gate.notified().await;
        }
        tokio::time::sleep(self.takes).await;
        if why != PassReason::ApprovalPoll
            && let Some((left @ 1.., wake)) = self.asks.lock().unwrap().as_mut()
        {
            *left -= 1;
            wake.pass_soon(PassReason::KeyFlow);
        }
        let failure = self.failures.lock().unwrap().pop_front();
        self.running.fetch_sub(1, Ordering::SeqCst);
        self.done.notify_one();
        failure.map_or(Ok(()), Err)
    }

    fn poll_interval(&self) -> Duration {
        self.poll
    }

    fn waiting(&self, _: Option<u64>) {}
}

const DAY: Duration = Duration::from_secs(24 * 3600);

fn rate_limited(ms: u64) -> SyncError {
    SyncError::Transport(TransportError::RateLimited {
        retry_after_ms: Some(ms),
    })
}

fn network() -> SyncError {
    SyncError::Transport(TransportError::Network {
        detail: "connection timed out".to_owned(),
    })
}

fn unavailable() -> SyncError {
    SyncError::Transport(TransportError::Server {
        status: 503,
        code: "unavailable".to_owned(),
        retry_after_ms: None,
    })
}

#[test]
fn only_a_request_that_failed_in_the_network_is_offline() {
    assert!(offline(&network()));
    assert!(offline(&SyncError::CloudKit(CloudKitFailure::Network)));
    assert!(!offline(&rate_limited(1_000)));
    assert!(!offline(&unavailable()));
    assert!(!offline(&SyncError::CloudKit(CloudKitFailure::Throttled {
        retry_after_ms: Some(1_000)
    })));
}

#[tokio::test(start_paused = true)]
async fn a_wake_runs_the_next_pass_at_once_with_its_reason() {
    let pass = Recorder::new(Vec::new(), DAY, None);
    let wake = Wake::new();
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);

    let woken = Instant::now();
    wake.pass_soon(PassReason::Foreground);
    pass.done.notified().await;

    let passes = pass.passes();
    assert_eq!(pass.reasons(), [PassReason::Foreground]);
    assert!(passes[0].1 - woken < Duration::from_millis(100));
}

#[tokio::test(start_paused = true)]
async fn many_wakes_at_once_run_one_pass() {
    let pass = Recorder::new(Vec::new(), DAY, None);
    let wake = Wake::new();
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);

    wake.pass_soon(PassReason::Journal);
    for _ in 0..5 {
        wake.pass_soon(PassReason::Foreground);
    }
    wake.pass_soon(PassReason::NetworkBack);
    pass.done.notified().await;
    tokio::time::sleep(Duration::from_secs(60)).await;

    assert_eq!(pass.reasons(), [PassReason::Foreground]);
}

#[tokio::test(start_paused = true)]
async fn a_wake_while_a_pass_runs_starts_no_second_and_runs_one_more_after_it() {
    let gate = Arc::new(Notify::new());
    let pass = Recorder::new(Vec::new(), DAY, Some(Arc::clone(&gate)));
    let wake = Wake::new();
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);

    wake.pass_soon(PassReason::Launch);
    tokio::time::sleep(Duration::from_secs(1)).await;
    for _ in 0..3 {
        wake.pass_soon(PassReason::Foreground);
    }
    tokio::time::sleep(Duration::from_secs(5)).await;
    let while_running = pass.reasons();
    gate.notify_one();
    pass.done.notified().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    gate.notify_one();
    pass.done.notified().await;
    tokio::time::sleep(Duration::from_secs(60)).await;

    assert_eq!(while_running, [PassReason::Launch]);
    assert_eq!(pass.reasons(), [PassReason::Launch, PassReason::Foreground]);
    assert!(!pass.overlapped.load(Ordering::SeqCst));
}

// The poll falls due inside the delay too, and the retry covers it with the wakes.
#[tokio::test(start_paused = true)]
async fn a_wake_inside_a_retry_delay_waits_it_out_and_the_retry_covers_it() {
    let pass = Recorder::new(vec![rate_limited(30_000)], Duration::from_secs(10), None);
    let wake = Wake::new();
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);

    wake.pass_soon(PassReason::Launch);
    pass.done.notified().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    wake.pass_soon(PassReason::Foreground);
    wake.pass_soon(PassReason::CloudKitPush);
    wake.pass_soon(PassReason::CloudKitPush);
    wake.pass_soon(PassReason::NetworkBack);
    tokio::time::sleep(Duration::from_secs(20)).await;
    let inside = pass.passes().len();
    pass.done.notified().await;
    tokio::time::sleep(Duration::from_secs(5)).await;

    let passes = pass.passes();
    assert_eq!(inside, 1);
    assert_eq!(passes.len(), 2, "{passes:?}");
    assert_ne!(passes[1].0, PassReason::Journal);
    assert!(passes[1].1 - passes[0].1 >= Duration::from_secs(30));
}

#[tokio::test(start_paused = true)]
async fn the_network_coming_back_ends_a_wait_only_when_the_network_failed() {
    let backoff = Backoff::new(60_000, 15 * 60 * 1_000);
    let unreached = Recorder::new(vec![network()], DAY, None);
    let refused = Recorder::new(vec![unavailable()], DAY, None);
    let (unreached_wake, refused_wake) = (Wake::new(), Wake::new());
    let _unreached = spawn(unreached.clone(), unreached_wake.clone(), StopSignal::new(), backoff);
    let _refused = spawn(refused.clone(), refused_wake.clone(), StopSignal::new(), backoff);

    unreached_wake.pass_soon(PassReason::Launch);
    refused_wake.pass_soon(PassReason::Launch);
    unreached.done.notified().await;
    refused.done.notified().await;
    let failed = Instant::now();
    tokio::time::sleep(Duration::from_secs(1)).await;
    unreached_wake.pass_soon(PassReason::Foreground);
    tokio::time::sleep(Duration::from_secs(5)).await;
    let after_foreground = unreached.passes().len();
    unreached_wake.pass_soon(PassReason::NetworkBack);
    refused_wake.pass_soon(PassReason::NetworkBack);
    unreached.done.notified().await;
    let network_back = Instant::now();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let refused_meanwhile = refused.passes().len();
    refused.done.notified().await;

    assert_eq!(after_foreground, 1);
    assert_eq!(unreached.reasons(), [PassReason::Launch, PassReason::Foreground]);
    assert!(network_back - failed < Duration::from_secs(10));
    assert_eq!(refused_meanwhile, 1);
    assert!(refused.passes()[1].1 - refused.passes()[0].1 >= Duration::from_secs(30));
}

// A store that writes through every pass keeps a journal wake waiting, and the poll still runs when it falls due.
#[tokio::test(start_paused = true)]
async fn journal_wakes_that_never_stop_do_not_hold_off_the_poll() {
    let mut recorder = Recorder::new(Vec::new(), Duration::from_secs(10), None);
    Arc::get_mut(&mut recorder).unwrap().takes = Duration::from_secs(2);
    let pass = recorder;
    let wake = Wake::new();
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);

    for _ in 0..60 {
        wake.pass_soon(PassReason::Journal);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    let polls: Vec<_> = pass
        .passes()
        .into_iter()
        .filter(|(why, _)| *why == PassReason::Poll)
        .collect();
    assert!(polls.len() >= 2, "{:?}", pass.reasons());
}

// A pass over everything covers a journal wake and an approval poll asked with it, and a journal pass, which pulls
// every scope, covers an approval poll.
#[tokio::test(start_paused = true)]
async fn an_approval_poll_runs_only_when_nothing_wider_asked() {
    let pass = Recorder::new(Vec::new(), DAY, None);
    let wake = Wake::new();
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);

    for asked in [
        vec![PassReason::ApprovalPoll, PassReason::Journal, PassReason::KeyFlow],
        vec![PassReason::ApprovalPoll, PassReason::Journal],
        vec![PassReason::ApprovalPoll],
    ] {
        for why in asked {
            wake.pass_soon(why);
        }
        pass.done.notified().await;
    }

    assert_eq!(
        pass.reasons(),
        [PassReason::KeyFlow, PassReason::Journal, PassReason::ApprovalPoll]
    );
}

// An approval sheet polls every 1.5 s while it is open, and the poll still reads every scope when it falls due.
#[tokio::test(start_paused = true)]
async fn approval_polls_that_never_stop_do_not_hold_off_the_poll() {
    let pass = Recorder::new(Vec::new(), Duration::from_secs(10), None);
    let wake = Wake::new();
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);

    for _ in 0..30 {
        wake.pass_soon(PassReason::ApprovalPoll);
        tokio::time::sleep(Duration::from_millis(1_500)).await;
    }

    let polls = pass
        .reasons()
        .into_iter()
        .filter(|why| *why == PassReason::Poll)
        .count();
    assert!(polls >= 4, "{:?}", pass.reasons());
}

fn asking(times: usize, wake: &Wake) -> Arc<Recorder> {
    let pass = Recorder::new(Vec::new(), DAY, None);
    *pass.asks.lock().unwrap() = Some((times, wake.clone()));
    pass
}

// Runs until a pass just ended at the longest wait, so the next rest is 30 seconds at least.
async fn rests_longest(pass: &Recorder) {
    tokio::time::sleep(Duration::from_secs(600)).await;
    let ran = pass.passes().len();
    while pass.passes().len() == ran {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn key_flows_that_settle_run_their_passes_at_once() {
    let wake = Wake::new();
    let pass = asking(4, &wake);
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);

    let asked = Instant::now();
    wake.pass_soon(PassReason::KeyFlow);
    tokio::time::sleep(Duration::from_secs(600)).await;

    let passes = pass.passes();
    assert_eq!(passes.len(), 5);
    assert!(passes[4].1 - asked < Duration::from_millis(100));
}

// Whatever keeps a key flow asking, the server gets about a pass a minute from it, as from the poll.
#[tokio::test(start_paused = true)]
async fn key_flows_that_never_settle_slow_down_to_the_poll() {
    let wake = Wake::new();
    let pass = asking(usize::MAX, &wake);
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);

    wake.pass_soon(PassReason::KeyFlow);
    tokio::time::sleep(Duration::from_secs(600)).await;
    let settled = pass.passes().len();
    tokio::time::sleep(Duration::from_secs(600)).await;

    assert!(settled < 40, "{settled}");
    let later = pass.passes().len() - settled;
    assert!((9..=21).contains(&later), "{later}");
}

#[tokio::test(start_paused = true)]
async fn anything_asked_while_key_flows_wait_runs_at_once() {
    let wake = Wake::new();
    let pass = asking(usize::MAX, &wake);
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);
    wake.pass_soon(PassReason::KeyFlow);
    rests_longest(&pass).await;

    for why in [PassReason::Person, PassReason::KeyFlow, PassReason::Journal] {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let before = pass.passes().len();
        let asked = Instant::now();
        wake.pass_soon(why);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let passes = pass.passes();
        assert_eq!(passes.len(), before + 1, "{why:?}");
        assert!(passes[before].1 - asked < Duration::from_millis(100), "{why:?}");
    }
}

// An open approval sheet asks every second or two. Its polls run as polls and leave the key flow waiting, during its
// first passes and while it rests.
#[tokio::test(start_paused = true)]
async fn an_open_approval_sheet_does_not_speed_up_a_key_flow_that_never_settles() {
    let wake = Wake::new();
    let mut pass = asking(usize::MAX, &wake);
    Arc::get_mut(&mut pass).unwrap().takes = Duration::from_millis(200);
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);
    let poll_for_ten_minutes = async || {
        let before = pass.passes().len();
        for _ in 0..300 {
            wake.pass_soon(PassReason::ApprovalPoll);
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let ran = pass.reasons().split_off(before);
        let of = |reason| ran.iter().filter(|why| **why == reason).count();
        (of(PassReason::KeyFlow), of(PassReason::ApprovalPoll))
    };

    wake.pass_soon(PassReason::KeyFlow);
    let (key_flows, _) = poll_for_ten_minutes().await;
    let (later_key_flows, polls) = poll_for_ten_minutes().await;

    assert!(key_flows < 40, "{key_flows}");
    assert!((9..=21).contains(&later_key_flows), "{later_key_flows}");
    assert!(polls >= 270, "{polls}");
}

#[tokio::test(start_paused = true)]
async fn a_key_flow_an_approval_poll_brings_runs_at_once_while_others_wait() {
    let wake = Wake::new();
    let pass = asking(usize::MAX, &wake);
    let _scheduler = spawn(pass.clone(), wake.clone(), StopSignal::new(), Backoff::STANDARD);
    wake.pass_soon(PassReason::KeyFlow);
    rests_longest(&pass).await;
    let before = pass.passes().len();

    wake.pass_soon(PassReason::ApprovalPoll);
    tokio::time::sleep(Duration::from_millis(100)).await;
    wake.pass_soon(PassReason::KeyFlow);
    tokio::time::sleep(Duration::from_millis(100)).await;

    assert_eq!(
        pass.reasons().split_off(before),
        [PassReason::ApprovalPoll, PassReason::KeyFlow]
    );
}
