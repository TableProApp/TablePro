use async_trait::async_trait;
use tablepro_keys::encoding::{KeyDeviceId, LiveLogId, TeamId, Version};
use tablepro_keys::keys::Ed25519Seed;
use tokio::sync::mpsc;
use uuid::Uuid;

use super::super::SystemClock;
use super::*;
use crate::api::ids::DeviceRowId;
use crate::api::key_flows::{
    AccountFlows, ApprovalFlows, DeviceFlows, KeyFlows, ResetFlows, RestoreFlows, StopFlows, TeamFlows,
};
use crate::api::scopes::ScopesAnswer;
use crate::api::transport::{
    ClearedKeyDevice, DpopKey, Proof, PullRequest, PulledPage, PushAnswer, PushBatch, RowKeyDevice, Transport,
};
use crate::live::{Follow, LiveEvent, LiveNews};

type Asked = (Vec<String>, Option<mpsc::UnboundedSender<ServerEvent>>);

// A server that refuses a stream for one query, as for someone who was taken out of its vault.
#[derive(Default)]
struct Server(Mutex<Vec<Asked>>);

struct Open(mpsc::UnboundedReceiver<ServerEvent>);

#[async_trait]
impl EventStream for Open {
    async fn next(&mut self) -> Option<ServerEvent> {
        self.0.recv().await
    }
}

#[async_trait]
impl Transport for Server {
    async fn pull(&self, _: PullRequest) -> Result<PulledPage, TransportError> {
        Err(TransportError::NotFound)
    }

    async fn push(&self, _: PushBatch) -> Result<PushAnswer, TransportError> {
        Err(TransportError::NotFound)
    }
}

#[async_trait]
impl ServiceTransport for Server {
    async fn scopes(&self, _: Option<String>, _: Proof) -> Result<ScopesAnswer, TransportError> {
        Err(TransportError::NotFound)
    }

    async fn revoke_key_device(&self, _: DpopKey) -> Result<(), TransportError> {
        Err(TransportError::NotFound)
    }

    async fn report_stopped(&self, _: TeamId, _: Version, _: DpopKey) -> Result<(), TransportError> {
        Err(TransportError::NotFound)
    }

    async fn withdraw_stopped(&self, _: TeamId, _: DpopKey) -> Result<(), TransportError> {
        Err(TransportError::NotFound)
    }

    async fn remove_device_row(
        &self,
        _: DeviceRowId,
        _: Option<KeyDeviceId>,
        _: DpopKey,
    ) -> Result<ClearedKeyDevice, TransportError> {
        Err(TransportError::NotFound)
    }

    async fn rows_with_key_devices(&self) -> Result<Vec<RowKeyDevice>, TransportError> {
        Err(TransportError::NotFound)
    }

    async fn events(&self, _: Duration, follow: Option<Follow>) -> Result<Box<dyn EventStream>, NoStream> {
        let queries: Vec<String> = follow.map_or_else(Vec::new, |follow| {
            follow.queries.into_iter().map(|query| query.record_id).collect()
        });
        let (to, from) = mpsc::unbounded_channel();
        let refused = queries.iter().any(|query| query == "lost");
        lock(&self.0).push((queries, (!refused).then_some(to)));
        if refused {
            return Err(NoStream::Refused(TransportError::NotFound));
        }
        Ok(Box::new(Open(from)))
    }
}

struct Keys;

#[async_trait]
impl AccountFlows for Keys {
    async fn dpop_key(&self) -> Result<Option<DpopKey>, SyncError> {
        Ok(Some(DpopKey(Arc::new(Ed25519Seed::from_bytes([7; 32])))))
    }
}

impl ApprovalFlows for Keys {}
impl DeviceFlows for Keys {}
impl ResetFlows for Keys {}
impl RestoreFlows for Keys {}
impl StopFlows for Keys {}
impl TeamFlows for Keys {}

fn query(name: &str) -> QueryPlace {
    QueryPlace {
        vault: TeamId(Uuid::from_u128(1)),
        record_id: name.to_owned(),
    }
}

fn asked(server: &Server) -> Vec<Vec<String>> {
    lock(&server.0).iter().map(|(queries, _)| queries.clone()).collect()
}

// Without this, sync and every other live query lose the stream for as long as the refused one is open.
#[tokio::test(start_paused = true)]
async fn a_query_the_server_refuses_takes_the_stream_from_nobody_else() {
    let server = Arc::new(Server::default());
    let keys: Arc<dyn KeyFlows> = Arc::new(Keys);
    let feed = LiveFeed::new(Arc::downgrade(&keys));
    let (_kept, mut heard) = feed.follow(&query("kept"));
    let (lost, _) = feed.follow(&query("lost"));
    let signal = ChangeSignal::new(Wake::new());
    signal.set_in_front(true);
    signal.offer(true, false);
    let _task = listen(
        Arc::clone(&server) as Arc<dyn ServiceTransport>,
        signal.clone(),
        Some(feed),
        StopSignal::new(),
        Arc::new(SystemClock),
    );

    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(asked(&server), [vec!["kept".to_owned(), "lost".to_owned()], Vec::new()]);
    assert!(signal.is_open(), "the rest of the app has its stream");

    // Its session found out meanwhile and stopped.
    lost.follow(false);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(asked(&server).last().unwrap(), &["kept".to_owned()]);
    let news = LiveNews::Moved { number: Some(1) };
    let event = LiveEvent {
        query: query("kept"),
        epoch: None,
        log: Some(LiveLogId(Uuid::from_u128(3))),
        news,
    };
    let stream = lock(&server.0).last().unwrap().1.clone().unwrap();
    stream.send(ServerEvent::Live(Box::new(event))).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let mut got = Vec::new();
    while let Ok(one) = heard.try_recv() {
        got.push(format!("{one:?}"));
    }
    assert!(
        got.iter().any(|one| one.contains("Opened")) && got.iter().any(|one| one.contains("Event")),
        "{got:?}"
    );

    // The person may be back in the vault.
    let before = asked(&server).len();
    lost.follow(true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(asked(&server)[before], ["kept".to_owned(), "lost".to_owned()]);
}

// Only the query someone works on with others holds the stream while the app is behind.
#[tokio::test(start_paused = true)]
async fn in_the_background_the_stream_is_open_while_a_query_is_followed_and_no_longer() {
    let server = Arc::new(Server::default());
    let keys: Arc<dyn KeyFlows> = Arc::new(Keys);
    let feed = LiveFeed::new(Arc::downgrade(&keys));
    let signal = ChangeSignal::new(Wake::new());
    signal.offer(true, false);
    let _task = listen(
        Arc::clone(&server) as Arc<dyn ServiceTransport>,
        signal.clone(),
        Some(feed.clone()),
        StopSignal::new(),
        Arc::new(SystemClock),
    );
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(asked(&server).is_empty());

    let (following, _heard) = feed.follow(&query("kept"));
    // Shorter than the silence after which a stream counts as lost.
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(asked(&server), [["kept".to_owned()]]);
    assert!(signal.is_open());

    drop(following);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(!signal.is_open());
    assert_eq!(asked(&server).len(), 1);
}

// Each new stream reads every log again, so a busy vault must not make one at every change.
#[tokio::test(start_paused = true)]
async fn a_query_left_out_is_asked_for_again_once_its_vault_takes_live_editing() {
    let server = Arc::new(Server::default());
    let keys: Arc<dyn KeyFlows> = Arc::new(Keys);
    let feed = LiveFeed::new(Arc::downgrade(&keys));
    let (_following, _heard) = feed.follow(&query("kept"));
    let signal = ChangeSignal::new(Wake::new());
    signal.set_in_front(true);
    signal.offer(true, false);
    let _task = listen(
        Arc::clone(&server) as Arc<dyn ServiceTransport>,
        signal.clone(),
        Some(feed),
        StopSignal::new(),
        Arc::new(SystemClock),
    );
    let vault = query("kept").vault;
    let second = || tokio::time::sleep(Duration::from_secs(1));
    let refuse = async || {
        let stream = lock(&server.0).last().unwrap().1.clone().unwrap();
        let event = LiveEvent {
            query: query("kept"),
            epoch: None,
            log: None,
            news: LiveNews::Refused,
        };
        stream.send(ServerEvent::Live(Box::new(event))).unwrap();
        stream
    };
    // The last poll is from before the person lost the vault.
    signal.live_in(&[vault]);
    second().await;
    let stream = refuse().await;
    second().await;
    assert_eq!(asked(&server).len(), 1);

    for _ in 0..3 {
        stream.send(ServerEvent::Changed(ScopeName::Team(vault))).unwrap();
        signal.live_in(&[]);
        second().await;
    }
    assert_eq!(asked(&server).len(), 1, "without live editing in the vault");

    signal.live_in(&[vault]);
    second().await;
    assert_eq!(asked(&server).len(), 2);

    // Left out all the same: not again at each poll.
    refuse().await;
    for _ in 0..3 {
        signal.live_in(&[vault]);
        second().await;
    }
    assert_eq!(asked(&server).len(), 2);

    signal.live_in(&[]);
    signal.live_in(&[vault]);
    second().await;
    assert_eq!(asked(&server).len(), 3);
    // Nobody left it out this time.
    signal.live_in(&[]);
    signal.live_in(&[vault]);
    second().await;
    assert_eq!(asked(&server).len(), 3);
}
