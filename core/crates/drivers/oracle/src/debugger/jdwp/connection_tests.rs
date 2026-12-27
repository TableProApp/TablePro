use tokio::io::AsyncWriteExt;

use super::super::events::{Event, read_events};
use super::super::packet::IdSizes;
use super::super::recording;
use super::super::requests;
use super::super::responding_peer::{Answer, RespondingPeer, Sent};
use super::*;

async fn connected(
    respond: impl FnMut(&Sent) -> Option<Answer> + Send + 'static,
) -> (Connection, RawEvents, RespondingPeer) {
    let (peer, stream) = RespondingPeer::start(respond);
    let (connection, events) = Connection::open(stream, REPLY_TIMEOUT).await.unwrap();
    (connection, events, peer)
}

#[tokio::test(start_paused = true)]
async fn replies_and_events_reach_who_waits_for_them() {
    let (connection, mut events, peer) = connected(|sent| {
        Some(match sent.command {
            requests::ID_SIZES => Answer {
                before: vec![recording::body(recording::VM_START_EVENT)],
                ..Answer::reply(recording::body(recording::ID_SIZES_REPLY))
            },
            _ => Answer::refused(35),
        })
    })
    .await;

    let sizes = connection.send(requests::ID_SIZES, &[]).await.unwrap();
    assert_eq!(IdSizes::read(&sizes), Ok(IdSizes::ORACLE));
    let event = events.recv().await.unwrap();
    assert_eq!(
        read_events(&event, IdSizes::ORACLE),
        Ok(vec![Event::VmStart { thread: 1 }])
    );
    assert_eq!(
        connection.send(requests::FRAME_VALUES, &[]).await,
        Err(JdwpError::Reply(35))
    );

    connection.close();
    assert_eq!(connection.send(requests::RESUME, &[]).await, Err(JdwpError::Closed));
    peer.closed.cancelled().await;
    assert_eq!(events.recv().await, None);
}

#[tokio::test(start_paused = true)]
async fn a_peer_that_says_something_else_fails_the_handshake() {
    let (near, mut far) = tokio::io::duplex(256);
    far.write_all(b"HTTP/1.1 400 Bad Request").await.unwrap();

    let opened = Connection::open(near, REPLY_TIMEOUT).await;

    assert_eq!(opened.err(), Some(JdwpError::HandshakeFailed));
}

#[tokio::test(start_paused = true)]
async fn a_peer_that_closes_ends_every_reply_still_awaited() {
    let (connection, mut events, peer) = connected(|_| None).await;
    let waiting = connection.send(requests::RESUME, &[]);
    let closing = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        peer.close();
    };

    let (reply, ()) = tokio::join!(waiting, closing);

    assert_eq!(reply, Err(JdwpError::Closed));
    assert_eq!(events.recv().await, None);
    assert_eq!(connection.send(requests::RESUME, &[]).await, Err(JdwpError::Closed));
}

#[tokio::test(start_paused = true)]
async fn a_reply_that_never_comes_closes_the_connection() {
    let (connection, _events, peer) = connected(|_| None).await;

    assert_eq!(connection.send(requests::RESUME, &[]).await, Err(JdwpError::TimedOut));

    peer.closed.cancelled().await;
    assert_eq!(connection.send(requests::RESUME, &[]).await, Err(JdwpError::Closed));
}

// Closing is what ends the target. Left open, it would stay suspended.
#[tokio::test(start_paused = true)]
async fn a_packet_that_does_not_read_closes_the_connection() {
    let (near, mut far) = tokio::io::duplex(256);
    far.write_all(HANDSHAKE).await.unwrap();
    far.write_all(&[0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 1, 0, 64, 100])
        .await
        .unwrap();
    let (connection, mut events) = Connection::open(near, REPLY_TIMEOUT).await.unwrap();

    assert_eq!(events.recv().await, None);
    assert_eq!(connection.send(requests::RESUME, &[]).await, Err(JdwpError::Closed));
    let mut rest = Vec::new();
    far.read_to_end(&mut rest).await.unwrap();
    assert_eq!(rest, HANDSHAKE);
}

#[tokio::test(start_paused = true)]
async fn a_peer_that_floods_events_is_closed() {
    let (connection, mut events, peer) = connected(|_| {
        Some(Answer {
            before: vec![Vec::new(); EVENTS_UNREAD * 4],
            ..Answer::reply(Vec::new())
        })
    })
    .await;

    assert_eq!(connection.send(requests::RESUME, &[]).await, Err(JdwpError::Closed));

    peer.closed.cancelled().await;
    let mut kept = 0;
    while events.recv().await.is_some() {
        kept += 1;
    }
    assert_eq!(kept, EVENTS_UNREAD);
}

// Refused by its length, so none of it is kept.
#[tokio::test(start_paused = true)]
async fn an_event_longer_than_any_is_closes_the_connection() {
    for (length, is_kept) in [(LONGEST_EVENT, true), (LONGEST_EVENT + 1, false)] {
        let (connection, mut events, peer) = connected(move |_| {
            Some(Answer {
                before: vec![vec![0; length]],
                ..Answer::reply(Vec::new())
            })
        })
        .await;

        assert_eq!(connection.send(requests::RESUME, &[]).await.is_ok(), is_kept);

        if is_kept {
            connection.close();
        }
        peer.closed.cancelled().await;
        assert_eq!(events.recv().await.is_some(), is_kept);
    }
}
