// Who carries My Queries while TablePro Sync does not, and what it has of them (0157). A move into My Queries ends,
// and a deletion is forgotten, only on its word. The iCloud engine takes the word back before a pass writes a store and
// gives a new one once a pass ended well, so a query the pass removed never reads as one this device removed.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tablepro_records::Kind;

use super::Journal;
use crate::api::control::PassReason;
use crate::api::ids::RecordKey;
use crate::api::state::BaseRow;
use crate::api::team_library::TeamLibraryError;

pub(crate) const MY_QUERIES: [Kind; 2] = [Kind::SavedQueryFolder, Kind::SavedQuery];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    // Personal sync is off, and My Queries are kept here.
    ThisComputer,
    Icloud,
    // The provider the person chose does not run.
    Nobody,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Word {
    // The pass that said it, by how many had begun.
    pub(crate) pass: u64,
    // The kinds iCloud syncs from here. The others are on this computer alone.
    pub(crate) kinds: Vec<Kind>,
    // What the carrier has, as this device last agreed on it.
    pub(crate) bases: Vec<BaseRow>,
    // What it deleted, as its zone said.
    pub(crate) deleted: BTreeSet<RecordKey>,
    // What it may have, and this device could not settle.
    pub(crate) unsure: BTreeSet<RecordKey>,
    // What this device deleted and iCloud then let go of, for as long as the app runs.
    pub(crate) deleted_here: BTreeSet<RecordKey>,
    // The last iCloud file may still hold copies, and was not read.
    pub(crate) unread: bool,
}

#[derive(Default)]
struct Held {
    passes: u64,
    word: Option<Arc<Word>>,
    deleted_here: BTreeSet<RecordKey>,
    // Something waits for a word.
    wanted: bool,
    icloud: Option<Journal>,
    service: Option<Journal>,
}

struct Inner {
    by: By,
    held: Mutex<Held>,
}

// One for each open of sync, shared by the iCloud engine and the service, which may start after it or again.
#[derive(Clone)]
pub struct QueryCarrier(Arc<Inner>);

impl QueryCarrier {
    fn new(by: By, word: Option<Word>) -> Self {
        Self(Arc::new(Inner {
            by,
            held: Mutex::new(Held {
                word: word.map(Arc::new),
                ..Held::default()
            }),
        }))
    }

    pub fn icloud() -> Self {
        Self::new(By::Icloud, None)
    }

    pub fn nobody() -> Self {
        Self::new(By::Nobody, None)
    }

    // `unread` until `last_file` says what an iCloud file from before sync was turned off still holds.
    pub fn this_computer(unread: bool) -> Self {
        let word = Word {
            unread,
            ..Word::default()
        };
        Self::new(By::ThisComputer, Some(word))
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, word: Word) {
        let service = {
            let mut held = self.held();
            let pass = held.passes;
            held.word = Some(Arc::new(Word { pass, ..word }));
            if std::mem::take(&mut held.wanted) {
                held.service.clone()
            } else {
                None
            }
        };
        if let Some(journal) = service {
            journal.pass_soon(PassReason::Person);
        }
    }

    // iCloud would still apply its deletions to what its last file agreed on, once it is turned on again.
    pub fn last_file(&self, bases: Vec<BaseRow>, deleted: BTreeSet<RecordKey>) {
        if self.0.by == By::ThisComputer {
            self.put(Word {
                bases: of_my_queries(bases),
                deleted,
                ..Word::default()
            });
        }
    }

    pub(crate) fn begins(&self) {
        if self.0.by == By::Icloud {
            let mut held = self.held();
            held.passes += 1;
            held.word = None;
        }
    }

    // Something other than a pass writes My Queries.
    pub(crate) fn unsay(&self) {
        if self.0.by == By::Icloud {
            self.held().word = None;
        }
    }

    // `gone` is each record whose deletion the pass sent.
    pub(crate) fn says(&self, word: Word, gone: &[RecordKey]) {
        if self.0.by == By::Icloud {
            let bases = of_my_queries(word.bases);
            let deleted_here = {
                let mut held = self.held();
                held.deleted_here.extend(gone.iter().cloned());
                held.deleted_here
                    .retain(|key| of_mine(key) && !bases.iter().any(|base| base.key == *key));
                held.deleted_here.clone()
            };
            self.put(Word {
                bases,
                deleted_here,
                ..word
            });
        }
    }

    pub(crate) fn icloud_wakes(&self, journal: &Journal) {
        self.held().icloud = Some(journal.clone());
    }

    pub(crate) fn service_wakes(&self, journal: &Journal) {
        self.held().service = Some(journal.clone());
    }

    pub(crate) fn word(&self) -> Option<Arc<Word>> {
        self.held().word.clone()
    }

    // Whether `word` still holds after a store was read beside it.
    pub(crate) fn still_says(&self, word: &Arc<Word>) -> bool {
        self.held().word.as_ref().is_some_and(|now| Arc::ptr_eq(now, word))
    }

    // The service runs again once the next word is in.
    pub(crate) fn wait_for_word(&self) {
        if self.0.by != By::Nobody {
            self.held().wanted = true;
        }
    }

    // How many passes had begun, which `is_after` compares a word with.
    pub(crate) fn passes(&self) -> u64 {
        self.held().passes
    }

    // Asks for a pass that begins after the first `passes`, unless one did.
    pub(crate) fn pass_after(&self, passes: u64) {
        let icloud = {
            let held = self.held();
            held.icloud.clone().filter(|_| held.passes <= passes)
        };
        if let Some(journal) = icloud {
            journal.pass_soon(PassReason::Person);
        }
    }

    // Whether the word was asked for after the first `passes`. This computer's own is never out of date.
    pub(crate) fn is_after(&self, word: &Word, passes: u64) -> bool {
        self.0.by == By::ThisComputer || word.pass > passes
    }

    // Why a move into My Queries waits with no word.
    pub(crate) fn missing(&self) -> TeamLibraryError {
        match self.0.by {
            By::Nobody => TeamLibraryError::MyQueriesNotSynced,
            By::ThisComputer | By::Icloud => TeamLibraryError::NotInIcloud,
        }
    }
}

pub(crate) fn of_mine(key: &RecordKey) -> bool {
    key.kind.known().is_some_and(|kind| MY_QUERIES.contains(&kind))
}

fn of_my_queries(bases: Vec<BaseRow>) -> Vec<BaseRow> {
    bases
        .into_iter()
        .filter(|base| base.deleted.is_none())
        .filter(|base| of_mine(&base.key))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Wake;

    fn heard() -> (QueryCarrier, Wake, Wake) {
        let carrier = QueryCarrier::icloud();
        let (icloud, service) = (Wake::new(), Wake::new());
        carrier.icloud_wakes(&Journal::new(icloud.clone()));
        carrier.service_wakes(&Journal::new(service.clone()));
        (carrier, icloud, service)
    }

    fn pass(carrier: &QueryCarrier) {
        carrier.begins();
        let kinds = MY_QUERIES.to_vec();
        carrier.says(
            Word {
                kinds,
                ..Word::default()
            },
            &[],
        );
    }

    // Each engine wakes the other, so a wake nobody waits for would run them in turns for as long as the app is open.
    #[test]
    fn a_word_wakes_the_service_only_for_what_waits_and_once() {
        let (carrier, _, service) = heard();

        pass(&carrier);
        let unasked = service.take();
        carrier.wait_for_word();
        pass(&carrier);
        let asked = service.take();
        pass(&carrier);

        assert_eq!((unasked, asked), (None, Some(PassReason::Person)));
        assert_eq!(service.take(), None);
    }

    #[test]
    fn a_later_word_is_asked_for_until_a_pass_began() {
        let (carrier, icloud, _) = heard();
        pass(&carrier);
        let taken = carrier.passes();

        carrier.pass_after(taken);
        let asked = icloud.take();
        carrier.begins();
        carrier.pass_after(taken);

        assert_eq!((asked, icloud.take()), (Some(PassReason::Person), None));
    }

    #[test]
    fn a_pass_takes_the_word_back_until_it_ends() {
        let (carrier, ..) = heard();
        pass(&carrier);
        let before = carrier.word().unwrap();

        carrier.begins();
        let meanwhile = carrier.word();
        pass(&carrier);

        assert!(meanwhile.is_none());
        assert!(!carrier.still_says(&before));
        assert!(carrier.is_after(&carrier.word().unwrap(), before.pass));
    }
}
