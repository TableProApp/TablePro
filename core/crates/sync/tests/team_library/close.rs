// A close waits for a Team Library store write that a dropped call left running, so a quit right after it cuts none.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::Poll;

use serde_json::json;
use tablepro_storage::{ChangeJournal, JournalEntry, TeamLibraryKind};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{TeamConnection, TeamLibraryControl, TeamSecrets};

use crate::support::{Mac, team, team_server, uuid};

// Holds the first store write that tells it, inside that write's blocking call, until the test lets it go.
struct Holding {
    entered: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl ChangeJournal for Holding {
    fn changed(&self, _entries: &[JournalEntry]) {
        let Some(entered) = self.entered.lock().unwrap().take() else {
            return;
        };
        let _ = entered.send(());
        if let Some(release) = self.release.lock().unwrap().take() {
            let _ = release.recv();
        }
    }
}

#[tokio::test]
async fn idle_waits_for_a_store_write_a_dropped_publish_left_running() {
    let server = team_server(Role::Editor);
    let dir = tempfile::tempdir().unwrap();
    let mac = Mac::new(&server, "dev_mac", dir.path()).await;
    let (entered, in_write) = tokio::sync::oneshot::channel();
    let (release, released) = std::sync::mpsc::channel();
    mac.store.set_journal(Some(Arc::new(Holding {
        entered: Mutex::new(Some(entered)),
        release: Mutex::new(Some(released)),
    })));

    let sync = Arc::clone(&mac.device.sync);
    let publishing = tokio::spawn(async move {
        sync.publish_team_connections(
            team(),
            vec![TeamConnection {
                id: uuid(7),
                settings: json!({"name": "Prod", "host": "db"}),
                secrets: TeamSecrets::Keep,
            }],
        )
        .await
    });
    in_write.await.unwrap();
    publishing.abort();
    let _ = publishing.await;
    let mut idle = Box::pin(mac.device.sync.idle());
    let while_writing = std::future::poll_fn(|cx| Poll::Ready(Pin::new(&mut idle).poll(cx))).await;
    release.send(()).unwrap();
    if while_writing.is_pending() {
        idle.await;
    }

    assert!(while_writing.is_pending(), "idle returned while the store was writing");
    assert_eq!(mac.items(TeamLibraryKind::Connection).len(), 1);
}
