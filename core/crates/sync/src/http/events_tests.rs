use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};

use super::super::tests::Account;
use super::super::{SignIn, SignedIn, SignedInAs};
use super::*;
use crate::api::transport::ServiceTransport as _;

const HEAD: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-store, no-transform\r\nconnection: close\r\n\r\n";
const TEAM: &str = "team_01k8d6wk00f8xsr79e7x052aaa";
const SOON: Duration = Duration::from_secs(5);

// Hands each connection to `serve` with its index once the request is read, and gives back the requests' heads.
fn server(serve: impl Fn(usize, TcpStream) + Send + 'static) -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let base = format!("http://{}/v2", listener.local_addr().expect("its address"));
    let (sent, heads) = channel();
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().flatten().enumerate() {
            let mut reader = BufReader::new(stream.try_clone().expect("a second handle"));
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                if reader.read_line(&mut head).expect("a header") == 0 {
                    break;
                }
            }
            let _ = sent.send(head.to_lowercase());
            serve(index, stream);
        }
    });
    (base, heads)
}

fn problem(status: u16, code: &str) -> String {
    let body = format!(r#"{{"type":"about:blank","title":"Refused","status":{status},"code":"{code}"}}"#);
    format!(
        "HTTP/1.1 {status} Refused\r\ncontent-type: application/problem+json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

async fn transport(api: &str, http: reqwest::Client) -> (HttpTransport, Arc<Account>) {
    let account = Account::at(api);
    let transport = HttpTransport::open(account.clone(), http).await.expect("a transport");
    (transport, account)
}

async fn refused(answer: String) -> (Option<NoStream>, Arc<Account>) {
    let (api, _heads) = server(move |_, mut stream| drop(stream.write_all(answer.as_bytes())));
    let (transport, account) = transport(&api, reqwest::Client::new()).await;
    (transport.events(SOON).await.err(), account)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_reads_its_events_however_the_network_cuts_them_and_skips_what_it_does_not_know() {
    let (api, heads) = server(|_, mut stream| {
        for part in [
            HEAD,
            ": ok\n\nevent: chan",
            "ged\r\ndata: {\"scope\":\"team_01k8d6wk00f8xsr7",
            "9e7x052aaa\",\"later\":1}\r\n\r\n:\n\n",
            "event: presence\ndata: {}\n\nevent: changed\ndata: {\"scope\":\"vault_1\"}\n\n",
            "event: changed\ndata: {\"scope\":\"personal\"}\n\nevent: closed\ndata: {\"reason\":\"token_expired\"}\n\n",
        ] {
            stream.write_all(part.as_bytes()).expect("a part");
            stream.flush().expect("a flush");
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let (transport, _) = transport(&api, reqwest::Client::new()).await;

    let mut stream = transport.events(SOON).await.expect("a stream");
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event);
    }

    assert_eq!(
        events,
        [
            ServerEvent::Changed(ScopeName::parse(TEAM).expect("a team")),
            ServerEvent::Comment,
            ServerEvent::Changed(ScopeName::Personal),
            ServerEvent::Closed(CloseReason::TokenExpired),
        ]
    );
    let head = heads.recv().expect("the request");
    assert!(head.starts_with("get /v2/sync/events http/1.1\r\n"), "{head}");
    for line in [
        "authorization: bearer access-1",
        "accept: text/event-stream",
        "tablepro-sealed-library: 1",
        "tablepro-sealed-records: 1",
    ] {
        assert!(head.contains(line), "{line} in {head}");
    }
    assert!(!head.contains("dpop:"), "{head}");
}

// A proxy that keeps the whole answer, and one that passes the headers on and keeps the body.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_with_no_first_comment_in_time_is_held_back() {
    for sent in ["", HEAD] {
        let (hold, held) = channel::<()>();
        let held = std::sync::Mutex::new(held);
        let (api, _heads) = server(move |_, mut stream| {
            stream.write_all(sent.as_bytes()).expect("the headers");
            let _ = held.lock().expect("the hold").recv();
        });
        let (transport, _) = transport(&api, reqwest::Client::new()).await;

        let none = transport.events(Duration::from_millis(200)).await.err();
        drop(hold);

        assert_eq!(none, Some(NoStream::HeldBack), "{sent:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_keeps_its_code_and_ends_no_sign_in() {
    let html = "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 6\r\nconnection: close\r\n\r\n<html>";
    let cases = [
        (problem(404, "not_found"), "sync.not_found"),
        (problem(403, "feature_required"), "sync.feature_required"),
        (problem(503, "events_unavailable"), "sync.server"),
        (problem(403, "device_removed"), "sync.device_removed"),
        (html.to_owned(), "sync.server"),
        (format!("{HEAD}event: x\n\n"), "sync.network"),
    ];
    for (answer, code) in cases {
        let (none, account) = refused(answer).await;

        let Some(NoStream::Refused(error)) = none else {
            panic!("{code}: {none:?}");
        };
        assert_eq!(error.code(), code);
        assert!(account.removed.lock().expect("the removals").is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_token_is_refreshed_once_for_a_stream() {
    let (api, heads) = server(|index, mut stream| {
        let answer = if index == 0 {
            problem(401, "unauthorized")
        } else {
            format!("{HEAD}: ok\n\n")
        };
        drop(stream.write_all(answer.as_bytes()));
    });
    let (transport, account) = transport(&api, reqwest::Client::new()).await;

    let opened = transport.events(SOON).await.is_ok();

    assert!(opened);
    assert_eq!(account.rejected.load(Ordering::SeqCst), 1);
    assert!(heads.recv().expect("the first").contains("bearer access-1"));
    assert!(heads.recv().expect("the second").contains("bearer access-2"));
    let (none, account) = refused(problem(401, "unauthorized")).await;
    assert_eq!(none, Some(NoStream::Refused(TransportError::SignedOut)));
    assert_eq!(account.rejected.load(Ordering::SeqCst), 1);
}

// The app's client ends every call after 30 seconds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_outlives_the_client_s_timeout() {
    let (api, _heads) = server(|_, mut stream| {
        stream
            .write_all(format!("{HEAD}: ok\n\n").as_bytes())
            .expect("the comment");
        std::thread::sleep(Duration::from_millis(600));
        drop(stream.write_all(b"event: changed\ndata: {\"scope\":\"personal\"}\n\n"));
    });
    let http = reqwest::Client::builder()
        .timeout(Duration::from_millis(200))
        .build()
        .expect("a client");
    let (transport, _) = transport(&api, http).await;

    let mut stream = transport.events(SOON).await.expect("a stream");

    assert_eq!(stream.next().await, Some(ServerEvent::Changed(ScopeName::Personal)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_stream_ends_its_connection() {
    let (gone, ended) = channel();
    let (api, _heads) = server(move |_, mut stream| {
        stream
            .write_all(format!("{HEAD}: ok\n\n").as_bytes())
            .expect("the comment");
        stream.set_read_timeout(Some(SOON)).expect("a timeout");
        let _ = gone.send(matches!(stream.read(&mut [0; 1]), Ok(0)));
    });
    let (transport, _) = transport(&api, reqwest::Client::new()).await;

    drop(transport.events(SOON).await.expect("a stream"));

    assert!(ended.recv_timeout(SOON).expect("the connection's end"));
}

struct Refreshing {
    account: Arc<Account>,
    finish: tokio::sync::Notify,
    kept: tokio::sync::Notify,
}

#[async_trait]
impl SignIn for Refreshing {
    async fn signed_in_as(&self) -> Result<SignedInAs, TransportError> {
        self.account.signed_in_as().await
    }

    async fn signed_in(&self) -> Result<SignedIn, TransportError> {
        self.finish.notified().await;
        self.kept.notify_one();
        self.account.signed_in().await
    }

    async fn rejected(&self, token: &SecretString) {
        self.account.rejected(token).await;
    }

    async fn device_removed(&self, token: &SecretString) {
        self.account.device_removed(token).await;
    }
}

// A refresh token that rotated and was not kept ends the sign-in at its next use.
#[tokio::test]
async fn a_stream_dropped_while_its_token_refreshes_leaves_the_refresh_running() {
    let sign_in = Arc::new(Refreshing {
        account: Account::at("http://127.0.0.1:9/v2"),
        finish: tokio::sync::Notify::new(),
        kept: tokio::sync::Notify::new(),
    });
    let transport = HttpTransport::open(sign_in.clone(), reqwest::Client::new())
        .await
        .expect("a transport");

    let dropped = tokio::time::timeout(Duration::from_millis(50), transport.events(SOON)).await;
    sign_in.finish.notify_one();

    assert!(dropped.is_err());
    tokio::time::timeout(SOON, sign_in.kept.notified())
        .await
        .expect("the refresh ran to its end");
}

#[test]
fn a_line_or_an_event_without_an_end_is_not_kept() {
    let mut ready = VecDeque::new();

    let mut endless = Lines::default();
    let line = (0..5).find(|_| endless.take(&[b'a'; 1024], &mut ready).is_err());
    let mut repeated = Lines::default();
    let data = (0..5).find(|_| {
        repeated
            .take(format!("data: {}\n", "a".repeat(1024)).as_bytes(), &mut ready)
            .is_err()
    });

    assert_eq!((line, data), (Some(4), Some(3)));
    assert!(ready.is_empty());
}
