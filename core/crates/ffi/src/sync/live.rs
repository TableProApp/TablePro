// Live editing for the apps (core ADR 0164): a vault's query someone edits together with others. Places are UTF-16
// units and inserted text is UTF-16 itself, since an editor may hand over half of a surrogate pair.

use std::fmt;
use std::ops::RangeInclusive;
use std::sync::Arc;

use tablepro_session::runtime::Tasks;
use tablepro_sync::live::{
    Edit, LiveError, LiveListener, LivePerson, LivePhase, LiveState, LiveTaken, QueryPlace, Selection, UndoStep,
};
use tablepro_sync_host::live::LiveTextBlock;

use super::key_records::{team_arg, team_text};
use super::service::{SyncFailureInfo, SyncService};
use crate::error::CoreError;
use crate::runtime::on_runtime;

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct LiveEditInfo {
    pub at: u32,
    pub delete: u32,
    pub insert: Vec<u16>,
}

// None of these write what someone typed in a log.
impl fmt::Debug for LiveEditInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveEditInfo")
            .field("at", &self.at)
            .field("delete", &self.delete)
            .field("inserted", &self.insert.len())
            .finish()
    }
}

// The places of the edits in one step are all in the text before it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LiveStepInfo {
    pub edits: Vec<LiveEditInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct LiveSelectionInfo {
    pub anchor: u32,
    pub head: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct LiveRangeInfo {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LiveUndoStepTag {
    New,
    // Goes on with the step before, as one run of typing.
    Joined,
    // No step to undo: a word still open in an input method, which `accepted` makes one later.
    Unrecorded,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LivePhaseInfo {
    Together,
    CatchingUp,
    Offline,
    // This device has no key yet for what the others typed.
    WaitingForKey,
    // With `can_join_again`, `join_again` goes on from the text as it is. Without it the query has to be opened again.
    Stopped { code: String, can_join_again: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LivePersonInfo {
    pub account: String,
    // One person may have the query open twice.
    pub session: String,
    // 0 to 7, the same on every device in the vault.
    pub color: u8,
    // Empty until their place is known.
    pub selections: Vec<LiveSelectionInfo>,
    // For minutes nothing has shown that they see the same text.
    pub uncompared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LiveStateInfo {
    pub phase: LivePhaseInfo,
    // Something typed here is only on this device.
    pub unsent: bool,
    pub too_long: bool,
    // `resume` tries again.
    pub sending_stopped: bool,
    // The text came under an older key than the vault has now. `decided` goes on with it.
    pub undecided: bool,
    // Nobody is here who has the same text, so it is the server's word alone.
    pub unconfirmed: bool,
    // `conflict` has the other text, and `settle_conflict` takes the answer.
    pub conflict: bool,
    // Why what was typed could not be kept on this device.
    pub not_stored: Option<String>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub people: Vec<LivePersonInfo>,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct LiveTakenInfo {
    // For the editor, one after the other.
    pub steps: Vec<LiveStepInfo>,
    // What the person had, where the others have another text. It goes in a tab of its own, and then `kept` is called:
    // nothing goes out before that.
    pub mine: Option<String>,
    pub changed_while_away: bool,
    pub under_older_key: bool,
    pub state: LiveStateInfo,
}

impl fmt::Debug for LiveTakenInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveTakenInfo")
            .field("steps", &self.steps)
            .field("has_mine", &self.mine.is_some())
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct UnsentLiveTextInfo {
    pub vault: String,
    pub query_id: String,
    // None when a later version of the app wrote it.
    pub text: Option<String>,
    // None when it goes out once the query is open again.
    pub blocked: Option<LiveTextBlockInfo>,
}

impl fmt::Debug for UnsentLiveTextInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnsentLiveTextInfo")
            .field("vault", &self.vault)
            .field("query_id", &self.query_id)
            .field("has_text", &self.text.is_some())
            .field("blocked", &self.blocked)
            .finish()
    }
}

// Why it can't go out from here, so the app offers the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LiveTextBlockInfo {
    // This account is in the vault no more.
    VaultLost,
    // The role in the vault only reads.
    ReadOnly,
    // The vault takes no writes, or has no live editing any more.
    TurnedOff,
    QueryDeleted,
}

// Told that `take` has something, on a runtime thread. It only schedules a call on the app's own thread.
#[uniffi::export(callback_interface)]
pub trait LiveQueryListener: Send + Sync {
    fn live_query_changed(&self);
}

fn block_info(block: LiveTextBlock) -> LiveTextBlockInfo {
    match block {
        LiveTextBlock::VaultLost => LiveTextBlockInfo::VaultLost,
        LiveTextBlock::ReadOnly => LiveTextBlockInfo::ReadOnly,
        LiveTextBlock::TurnedOff => LiveTextBlockInfo::TurnedOff,
        LiveTextBlock::QueryDeleted => LiveTextBlockInfo::QueryDeleted,
    }
}

struct Listener(Box<dyn LiveQueryListener>);

impl LiveListener for Listener {
    fn changed(&self) {
        self.0.live_query_changed();
    }
}

fn edit_info(edit: Edit) -> LiveEditInfo {
    LiveEditInfo {
        at: edit.at,
        delete: edit.delete,
        insert: edit.insert,
    }
}

fn edits_info(edits: Vec<Edit>) -> Vec<LiveEditInfo> {
    edits.into_iter().map(edit_info).collect()
}

fn person_info(person: LivePerson) -> LivePersonInfo {
    let selection = |selection: Selection| LiveSelectionInfo {
        anchor: selection.anchor,
        head: selection.head,
    };
    LivePersonInfo {
        account: person.account.to_wire(),
        session: person.session.to_wire(),
        color: person.color,
        selections: person.selections.into_iter().map(selection).collect(),
        uncompared: person.uncompared,
    }
}

fn state_info(state: LiveState) -> LiveStateInfo {
    LiveStateInfo {
        phase: match state.phase {
            LivePhase::Together => LivePhaseInfo::Together,
            LivePhase::CatchingUp => LivePhaseInfo::CatchingUp,
            LivePhase::Offline => LivePhaseInfo::Offline,
            LivePhase::WaitingForKey => LivePhaseInfo::WaitingForKey,
            LivePhase::Stopped { code, again } => LivePhaseInfo::Stopped {
                code: code.to_owned(),
                can_join_again: again,
            },
        },
        unsent: state.unsent,
        too_long: state.too_long,
        sending_stopped: state.sending_stopped,
        undecided: state.undecided,
        unconfirmed: state.unconfirmed,
        conflict: state.conflict,
        not_stored: state.not_stored.map(str::to_owned),
        can_undo: state.can_undo,
        can_redo: state.can_redo,
        people: state.people.into_iter().map(person_info).collect(),
    }
}

fn taken_info(taken: LiveTaken) -> LiveTakenInfo {
    let step = |edits| LiveStepInfo {
        edits: edits_info(edits),
    };
    LiveTakenInfo {
        steps: taken.steps.into_iter().map(step).collect(),
        mine: taken.mine,
        changed_while_away: taken.changed_while_away,
        under_older_key: taken.under_older_key,
        state: state_info(taken.state),
    }
}

impl From<LiveUndoStepTag> for UndoStep {
    fn from(step: LiveUndoStepTag) -> Self {
        match step {
            LiveUndoStepTag::New => Self::New,
            LiveUndoStepTag::Joined => Self::Joined,
            LiveUndoStepTag::Unrecorded => Self::None,
        }
    }
}

impl From<LiveError> for CoreError {
    fn from(error: LiveError) -> Self {
        let wait = match error {
            LiveError::Sync(error) => return error.into(),
            LiveError::NotJoined { wait, .. } => wait,
            _ => None,
        };
        match Self::failed(error.code(), error.to_string()) {
            Self::Failed { mut info } => {
                info.sync = wait.map(|ms| SyncFailureInfo::RetryAfter { ms });
                Self::Failed { info }
            }
            cancelled @ Self::Cancelled => cancelled,
        }
    }
}

// The app calls it from its own thread, and no call but the `async` ones waits for anything. Dropping it ends it.
#[derive(uniffi::Object)]
pub struct VaultLiveQuery {
    tasks: Tasks,
    query: Arc<tablepro_sync_host::live::VaultLiveQuery>,
}

impl fmt::Debug for VaultLiveQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultLiveQuery").finish_non_exhaustive()
    }
}

#[uniffi::export]
impl VaultLiveQuery {
    // The text for the editor. From this call on the app has to `take` what comes.
    pub fn attach(&self) -> String {
        self.query.live.attach()
    }

    pub fn state(&self) -> LiveStateInfo {
        state_info(self.query.live.state())
    }

    // What the person changed, before the editor takes anything else. True when `take` has a correction for it at once.
    // `selected` comes after each one.
    pub fn edited(&self, edits: Vec<LiveEditInfo>, step: LiveUndoStepTag) -> bool {
        let edits: Vec<Edit> = edits
            .into_iter()
            .map(|edit| Edit {
                at: edit.at,
                delete: edit.delete,
                insert: edit.insert,
            })
            .collect();
        self.query.live.edited(&edits, step.into())
    }

    // A word that came in as `Unrecorded` stays. `ranges` is where it is, once for each caret.
    pub fn accepted(&self, ranges: Vec<LiveRangeInfo>, joined: bool) {
        // The core takes a place and a length.
        let ranges: Vec<(u32, u32)> = ranges
            .iter()
            .map(|range| (range.start, range.end.saturating_sub(range.start)))
            .collect();
        self.query.live.accepted(&ranges, joined);
    }

    pub fn selected(&self, selections: Vec<LiveSelectionInfo>) {
        let selections: Vec<Selection> = selections
            .iter()
            .map(|selection| Selection {
                anchor: selection.anchor,
                head: selection.head,
            })
            .collect();
        self.query.live.selected(&selections);
    }

    // What the editor has to change, None when there is nothing to undo.
    pub fn undo(&self) -> Option<Vec<LiveEditInfo>> {
        self.query.live.undo().map(edits_info)
    }

    pub fn redo(&self) -> Option<Vec<LiveEditInfo>> {
        self.query.live.redo().map(edits_info)
    }

    // What came since the last call. `word` is the place of a word still open in an input method: what would change it
    // waits until the app calls again without one.
    pub fn take(&self, word: Option<LiveRangeInfo>) -> LiveTakenInfo {
        let word = word.map(|word| RangeInclusive::new(word.start, word.end));
        taken_info(self.query.live.take(word))
    }

    // The text of `mine` is in a tab of its own.
    pub fn kept(&self) {
        self.query.live.kept();
    }

    pub fn decided(&self) {
        self.query.live.decided();
    }

    pub fn resume(&self) {
        self.query.live.resume();
    }

    // Right before the app saves `text`.
    pub fn saves(&self, text: String) {
        self.query.live.saves(&text);
    }

    // After the vault's queries changed on this device.
    pub async fn saved_changed(&self) -> Result<(), CoreError> {
        let query = Arc::clone(&self.query);
        on_runtime(&self.tasks, async move {
            query.saved_changed().await.map_err(CoreError::from)
        })
        .await
    }

    // The saved text that changed the same lines as this one.
    pub fn conflict(&self) -> Option<String> {
        self.query.live.conflict()
    }

    // `shown` is what `conflict` said, as the person saw it. What the editor has to change, or None when another text
    // was saved meanwhile: nothing is settled, and `conflict` has the one to ask about, or none.
    pub fn settle_conflict(&self, shown: String, take_the_saved: bool) -> Option<Vec<LiveEditInfo>> {
        self.query.live.settle_conflict(&shown, take_the_saved).map(edits_info)
    }

    pub fn join_again(&self) {
        self.query.live.join_again();
    }

    // The editor keeps its text. Returns once the last typing went out, or after a few seconds without an answer.
    pub async fn leave(&self) -> Result<(), CoreError> {
        let query = Arc::clone(&self.query);
        on_runtime(&self.tasks, async move {
            query.live.leave().await;
            Ok(())
        })
        .await
    }
}

#[uniffi::export]
impl SyncService {
    // From what the last pass read, so it answers at once. `status_changed` says when to ask again.
    pub fn can_edit_together(&self, vault: String) -> Result<bool, CoreError> {
        let vault = team_arg(&vault)?;
        Ok(self
            .host
            .slot()
            .now()
            .is_ok_and(|engine| engine.can_edit_together(vault)))
    }

    // `saved` is the query as the app's library has it, and `text` what the person has in the tab. When others have it
    // open already, `attach` gives another text than `text`. While a session of the query that left still sends, this
    // waits for it, and `sync.live.open_here` says that one runs.
    pub async fn open_live_query(
        &self,
        vault: String,
        query_id: String,
        saved: String,
        text: String,
        listener: Box<dyn LiveQueryListener>,
    ) -> Result<Arc<VaultLiveQuery>, CoreError> {
        let vault = team_arg(&vault)?;
        let slot = Arc::clone(self.host.slot());
        let tasks = self.tasks.clone();
        on_runtime(&self.tasks, async move {
            let engine = slot.engine().await?;
            let listener = Arc::new(Listener(listener));
            let query = engine
                .open_live_query(vault, &query_id, &saved, &text, listener)
                .await?;
            Ok(Arc::new(VaultLiveQuery {
                tasks,
                query: Arc::new(query),
            }))
        })
        .await
    }

    // What Sign Out asks about. Those that are `blocked` are offered before that.
    pub async fn unsent_live_texts(&self) -> Result<Vec<UnsentLiveTextInfo>, CoreError> {
        self.on_engine(move |engine| async move {
            let unsent = engine.unsent_live_texts().await?;
            Ok(unsent
                .into_iter()
                .map(|unsent| UnsentLiveTextInfo {
                    vault: team_text(unsent.place.vault),
                    query_id: unsent.place.record_id,
                    text: unsent.text,
                    blocked: unsent.blocked.map(block_info),
                })
                .collect())
        })
        .await
    }

    // `query_id` as `unsent_live_texts` gave it.
    pub async fn discard_live_text(&self, vault: String, query_id: String) -> Result<(), CoreError> {
        let place = QueryPlace {
            vault: team_arg(&vault)?,
            record_id: query_id,
        };
        self.on_engine(move |engine| async move { engine.discard_live_text(&place).await })
            .await
    }

    // For the vault's Owner and Admins, after `sync.live.snapshot`. Everyone who has the query open goes on in a new log
    // by themselves, from the text in their editor. If nobody has, the next `open_live_query` starts from the saved
    // text, and what was typed since the last save is lost.
    pub async fn start_live_query_over(&self, vault: String, query_id: String) -> Result<(), CoreError> {
        let vault = team_arg(&vault)?;
        let slot = Arc::clone(self.host.slot());
        on_runtime(&self.tasks, async move {
            let engine = slot.engine().await?;
            engine.start_live_over(vault, &query_id).await.map_err(CoreError::from)
        })
        .await
    }
}

// Its vault key exists only with debug assertions.
#[cfg(test)]
#[cfg(debug_assertions)]
#[path = "live_tests.rs"]
mod tests;
