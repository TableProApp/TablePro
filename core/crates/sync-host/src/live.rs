// Live editing for one app (core ADR 0164): the sign-in's hub over the engine, and a query someone edits together with
// the saved copy its session knows.

use std::sync::{Arc, Weak};

use async_trait::async_trait;
use tablepro_keys::encoding::{Origin, TeamId};
use tablepro_sync::SyncError;
use tablepro_sync::api::key_flows::{AccountFlows, KeyFlows, SignOutOutcome};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::{HostDeviceStore, ServiceTransport, TransportError};
use tablepro_sync::engine::{Journal, SystemClock};
use tablepro_sync::keys::KeyService;
use tablepro_sync::live::{
    LiveDrafts, LiveEditing, LiveError, LiveFeed, LiveListener, LiveParts, LiveQuery, OpenTexts, QueryPlace,
};
use tablepro_sync::service::{SavedVaultQuery, VaultEditing};
use tokio::sync::Mutex;

use crate::engines::ServiceEngine;
use crate::team_library::TeamLibraryHost;

const NOT_HERE: SyncError = SyncError::NotAllowed {
    what: "edit a query together in this vault",
};

pub(crate) struct LiveHost {
    pub(crate) hub: LiveEditing,
    pub(crate) feed: LiveFeed,
}

impl LiveHost {
    // Makes no file, no key and no call. None for an app without Team Library.
    pub(crate) fn new(
        host: Option<&TeamLibraryHost>,
        origin: &Origin,
        keys: &Arc<KeyService>,
        transport: &Arc<dyn ServiceTransport>,
        device_store: &Arc<dyn HostDeviceStore>,
        journal: &Journal,
    ) -> Option<Self> {
        let (host, transport) = (host?, Arc::clone(transport).live()?);
        let weak = Arc::downgrade(keys) as Weak<dyn KeyFlows>;
        let (feed, account) = (LiveFeed::new(weak.clone()), keys.account());
        let hub = LiveEditing::new(LiveParts {
            origin: origin.clone(),
            account,
            transport,
            keys: weak,
            drafts: LiveDrafts::new(&host.paths, origin.clone(), account, Arc::clone(device_store)),
            feed: feed.clone(),
            journal: journal.clone(),
            clock: Arc::new(SystemClock),
        });
        Some(Self { hub, feed })
    }
}

// The vaults' queries as this device has them from the server.
#[async_trait]
trait SavedCopies: Send + Sync {
    async fn saved_copy(&self, place: &QueryPlace) -> Result<Option<SavedVaultQuery>, SyncError>;
}

#[async_trait]
impl SavedCopies for ServiceEngine {
    async fn saved_copy(&self, place: &QueryPlace) -> Result<Option<SavedVaultQuery>, SyncError> {
        self.sync.saved_vault_query(place.vault, &place.record_id).await
    }
}

pub struct VaultLiveQuery {
    pub live: LiveQuery,
    // Not held: the app's query outlives a service it closed.
    copies: Weak<dyn SavedCopies>,
    place: QueryPlace,
    // The change tag of the saved copy the session had last.
    saved: Mutex<String>,
}

impl VaultLiveQuery {
    // For the FFI's tests, which have no vault to open one in.
    #[cfg(any(test, feature = "fakes"))]
    pub fn without_engine(live: LiveQuery, place: QueryPlace) -> Self {
        Self {
            live,
            copies: Weak::<ServiceEngine>::new(),
            place,
            saved: Mutex::default(),
        }
    }

    // A save that came while it joined was heard by no one, since the app had no query yet to tell.
    async fn following(live: LiveQuery, copies: Weak<dyn SavedCopies>, place: QueryPlace, change_tag: String) -> Self {
        let query = Self {
            live,
            copies,
            place,
            saved: Mutex::new(change_tag),
        };
        if let Err(error) = query.saved_changed().await {
            tracing::warn!(code = error.code(), "the saved copy was not read again");
        }
        query
    }

    // After the vault's queries changed here. The session looks whether the log has this copy.
    pub async fn saved_changed(&self) -> Result<(), SyncError> {
        let copies = self.copies.upgrade().ok_or(SyncError::Cancelled)?;
        let mut known = self.saved.lock().await;
        let copy = copies.saved_copy(&self.place).await?;
        if let Some(copy) = copy.filter(|copy| copy.change_tag != *known) {
            self.live.saved_copy(copy.change_tag.clone(), &copy.text);
            *known = copy.change_tag;
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct UnsentLiveText {
    pub place: QueryPlace,
    // None for a draft of a later version of the app.
    pub text: Option<String>,
    // None when it can go out from here once the query is opened.
    pub blocked: Option<LiveTextBlock>,
}

// Why a text that never went out can't go on. The app offers it to the person then, since opening the query won't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveTextBlock {
    // This account is in the vault no more.
    VaultLost,
    // The role in the vault only reads.
    ReadOnly,
    // The vault takes no writes, or has no live editing any more.
    TurnedOff,
    QueryDeleted,
}

impl ServiceEngine {
    fn live(&self) -> Result<&LiveHost, SyncError> {
        self.live.as_ref().ok_or(NOT_HERE)
    }

    pub fn can_edit_together(&self, vault: TeamId) -> bool {
        self.live.is_some() && self.sync.vault_editing(vault).is_some_and(|editing| editing.together)
    }

    // `saved` is the query as the app's own store has it, and `tab` what the person has in the tab.
    pub async fn open_live_query(
        self: Arc<Self>,
        vault: TeamId,
        id: &str,
        saved: &str,
        tab: &str,
        listener: Arc<dyn LiveListener>,
    ) -> Result<VaultLiveQuery, LiveError> {
        if !self.can_edit_together(vault) {
            return Err(NOT_HERE.into());
        }
        let copy = self.sync.saved_vault_query(vault, id).await?;
        let copy = copy.ok_or(TransportError::NotFound).map_err(SyncError::from)?;
        let place = QueryPlace {
            vault,
            record_id: copy.record_id,
        };
        let texts = OpenTexts {
            saved: &copy.text,
            change_tag: &copy.change_tag,
            waiting: (saved != copy.text).then_some(saved),
            tab,
        };
        let live = self.live()?.hub.open(place.clone(), texts, listener).await?;
        let copies = Arc::downgrade(&self) as Weak<dyn SavedCopies>;
        Ok(VaultLiveQuery::following(live, copies, place, copy.change_tag).await)
    }

    // Drafts of a lost vault that hold nothing unsent go here, since nobody has to be asked.
    pub async fn unsent_live_texts(&self) -> Result<Vec<UnsentLiveText>, SyncError> {
        let Some(live) = &self.live else {
            return Ok(Vec::new());
        };
        // Before the first poll nobody knows which vaults are left.
        let listed = !self.sync.scopes_seen().is_empty();
        let lost = |vault| listed && self.sync.vault_editing(vault).is_none();
        live.hub.forget_sent(lost).await?;
        let mut texts = Vec::new();
        for unsent in live.hub.unsent().await? {
            let blocked = if listed {
                let QueryPlace { vault, record_id } = &unsent.place;
                let saved = self.sync.saved_vault_query(*vault, record_id).await?;
                blocks(self.sync.vault_editing(*vault), saved.is_some())
            } else {
                None
            };
            texts.push(UnsentLiveText {
                place: unsent.place,
                text: unsent.text,
                blocked,
            });
        }
        Ok(texts)
    }

    pub async fn discard_live_text(&self, place: &QueryPlace) -> Result<(), SyncError> {
        match &self.live {
            Some(live) => live.hub.discard(place).await,
            None => Ok(()),
        }
    }

    pub async fn start_live_over(&self, vault: TeamId, id: &str) -> Result<(), LiveError> {
        let editing = self.sync.vault_editing(vault);
        if !editing.is_some_and(|editing| editing.together && editing.role.manages_keys()) {
            return Err(NOT_HERE.into());
        }
        let saved = self.sync.saved_vault_query(vault, id).await?;
        let saved = saved.ok_or(TransportError::NotFound).map_err(SyncError::from)?;
        let record_id = saved.record_id;
        self.live()?.hub.start_over(&QueryPlace { vault, record_id }).await
    }

    // The app asked about `unsent_live_texts` before. Open queries stop first, so none writes a draft again.
    pub async fn sign_out_keys(&self) -> Result<SignOutOutcome, SyncError> {
        let Some(live) = &self.live else {
            return self.keys.sign_out().await;
        };
        live.hub.close().await;
        let outcome = match self.keys.sign_out().await {
            Ok(outcome) => outcome,
            Err(error) => {
                live.hub.open_again().await;
                return Err(error);
            }
        };
        // Its key is gone with the others, so what stays opens for nobody.
        if let Err(error) = live.hub.erase().await {
            tracing::warn!(code = error.code(), "the live drafts were not deleted");
        }
        Ok(outcome)
    }
}

fn blocks(editing: Option<VaultEditing>, has_query: bool) -> Option<LiveTextBlock> {
    match editing {
        None => Some(LiveTextBlock::VaultLost),
        Some(editing) if editing.role == Role::Member => Some(LiveTextBlock::ReadOnly),
        Some(editing) if !editing.together => Some(LiveTextBlock::TurnedOff),
        Some(_) => (!has_query).then_some(LiveTextBlock::QueryDeleted),
    }
}

// `AloneOnAQuery` has a key nobody verified, which no release profile builds.
#[cfg(test)]
#[cfg(debug_assertions)]
mod tests {
    use tablepro_sync_testing::live_alone::AloneOnAQuery;
    use uuid::Uuid;

    use super::*;

    struct SavedMeanwhile;

    #[async_trait]
    impl SavedCopies for SavedMeanwhile {
        async fn saved_copy(&self, place: &QueryPlace) -> Result<Option<SavedVaultQuery>, SyncError> {
            Ok(Some(SavedVaultQuery {
                record_id: place.record_id.clone(),
                change_tag: "second".to_owned(),
                text: "select 2".to_owned(),
            }))
        }
    }

    struct Silent;

    impl LiveListener for Silent {
        fn changed(&self) {}
    }

    #[tokio::test]
    async fn a_save_that_came_while_the_query_opened_reaches_its_session() {
        let folder = tempfile::tempdir().unwrap();
        let alone = AloneOnAQuery::at(folder.path());
        let place = QueryPlace {
            vault: TeamId(Uuid::from_u128(3)),
            record_id: "a query".to_owned(),
        };
        let texts = OpenTexts {
            saved: "select 1",
            change_tag: "first",
            waiting: None,
            tab: "select 1",
        };
        let live = alone
            .editing
            .open(place.clone(), texts, Arc::new(Silent))
            .await
            .unwrap();
        let copies: Arc<dyn SavedCopies> = Arc::new(SavedMeanwhile);

        let query = VaultLiveQuery::following(live, Arc::downgrade(&copies), place, "first".to_owned()).await;

        assert_eq!(*query.saved.lock().await, "second");
    }

    #[test]
    fn a_text_that_can_t_go_out_says_why() {
        let editing = |role, together| Some(VaultEditing { role, together });
        for (editing, has_query, expected) in [
            (None, false, Some(LiveTextBlock::VaultLost)),
            (editing(Role::Member, false), true, Some(LiveTextBlock::ReadOnly)),
            (editing(Role::Editor, false), true, Some(LiveTextBlock::TurnedOff)),
            (editing(Role::Editor, true), false, Some(LiveTextBlock::QueryDeleted)),
            (editing(Role::Editor, true), true, None),
        ] {
            assert_eq!(blocks(editing, has_query), expected, "{editing:?} {has_query}");
        }
    }
}
