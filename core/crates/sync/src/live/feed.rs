// Which queries the sign-in's one event stream follows, and who hears of them (0164). It is empty while nobody edits
// together, and then nothing keeps the stream open.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use tokio::sync::{mpsc, watch};

use super::calls::{Follow, LiveEvent, MOST_FOLLOWED};
use super::store::QueryPlace;
use crate::api::key_flows::KeyFlows;

#[derive(Debug)]
pub(crate) enum Heard {
    // From here on. What came before is in the log.
    Opened,
    Event(Box<LiveEvent>),
    Lost,
}

struct Ear {
    id: u64,
    query: QueryPlace,
    to: mpsc::UnboundedSender<Heard>,
    // The stream needn't follow it. What still comes is heard.
    rests: bool,
}

#[derive(Default)]
struct Ears {
    last: u64,
    all: Vec<Ear>,
}

struct Inner {
    keys: Weak<dyn KeyFlows>,
    ears: Mutex<Ears>,
    followed: watch::Sender<Vec<QueryPlace>>,
}

#[derive(Clone)]
pub struct LiveFeed(Arc<Inner>);

impl LiveFeed {
    pub fn new(keys: Weak<dyn KeyFlows>) -> Self {
        Self(Arc::new(Inner {
            keys,
            ears: Mutex::default(),
            followed: watch::Sender::new(Vec::new()),
        }))
    }

    pub(crate) fn follow(&self, query: &QueryPlace) -> (Following, mpsc::UnboundedReceiver<Heard>) {
        let (to, heard) = mpsc::unbounded_channel();
        let mut ears = self.ears();
        ears.last += 1;
        let id = ears.last;
        ears.all.push(Ear {
            id,
            query: query.clone(),
            to,
            rests: false,
        });
        self.tell(&ears);
        drop(ears);
        (Following { feed: self.clone(), id }, heard)
    }

    pub(crate) fn followed(&self) -> watch::Receiver<Vec<QueryPlace>> {
        self.0.followed.subscribe()
    }

    // For the next stream. None without a query, and on a device that holds no keys.
    pub(crate) async fn asks(&self, queries: &[QueryPlace]) -> Option<Follow> {
        if queries.is_empty() {
            return None;
        }
        let proof = self.0.keys.upgrade()?.dpop_key().await.ok().flatten()?;
        Some(Follow {
            queries: queries.to_vec(),
            proof,
        })
    }

    pub(crate) fn opened(&self, queries: &[QueryPlace]) {
        for ear in self.ears().all.iter().filter(|ear| queries.contains(&ear.query)) {
            let _ = ear.to.send(Heard::Opened);
        }
    }

    pub(crate) fn heard(&self, event: &LiveEvent) {
        for ear in self.ears().all.iter().filter(|ear| ear.query == event.query) {
            let _ = ear.to.send(Heard::Event(Box::new(event.clone())));
        }
    }

    pub(crate) fn lost(&self) {
        for ear in &self.ears().all {
            let _ = ear.to.send(Heard::Lost);
        }
    }

    fn ears(&self) -> MutexGuard<'_, Ears> {
        self.0.ears.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // The ones past the most a stream takes read their log every few seconds instead.
    fn tell(&self, ears: &Ears) {
        let mut queries: Vec<QueryPlace> = Vec::new();
        for ear in ears.all.iter().filter(|ear| !ear.rests) {
            if queries.len() < MOST_FOLLOWED && !queries.contains(&ear.query) {
                queries.push(ear.query.clone());
            }
        }
        self.0.followed.send_if_modified(|followed| {
            let changed = *followed != queries;
            *followed = queries;
            changed
        });
    }
}

pub(crate) struct Following {
    feed: LiveFeed,
    id: u64,
}

impl Following {
    pub(crate) fn follow(&self, follows: bool) {
        let mut ears = self.feed.ears();
        for ear in ears.all.iter_mut().filter(|ear| ear.id == self.id) {
            ear.rests = !follows;
        }
        self.feed.tell(&ears);
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        let mut ears = self.feed.ears();
        ears.all.retain(|ear| ear.id != self.id);
        self.feed.tell(&ears);
    }
}
