// What an app asks of Team Library (0044, The library moves in; 0051, Teams; 0054, The offline queue is on disk): the
// open account's teams and items, publishing through the plan the Swift app had, the edits still on this device, their
// discard, the verified delete a sign-out or a switch of account needs, and the import of what 0.88 left unsent. What
// only this device knows of a team, which items it put there, which copies Keep Theirs turned down and the moves it
// still has to push, lives in the core so every platform shares it. Every method answers `sync.unimplemented` until
// the engine's lane overrides it.

use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use tablepro_records::envelope::SecretKind;
// The FFI names teams by this type without depending on the keys crate.
pub use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_storage::{TeamLibraryItem, TeamLibraryKind};
use uuid::Uuid;

use super::error::SyncError;
use super::scopes::Role;
use super::team_encryption::{
    TeamAccess, TeamConversion, TeamEncryption, TeamEncryptionReadiness, TeamItemDecision, TeamNamedItem,
    TeamRestartPreview,
};

fn unimplemented<T>(what: &'static str) -> Result<T, SyncError> {
    Err(SyncError::unimplemented(what))
}

#[async_trait]
pub trait TeamLibraryControl: Send + Sync {
    // Every team scope the account reaches, with what this device holds of each.
    async fn team_library(&self) -> Result<Vec<TeamLibraryTeam>, SyncError> {
        unimplemented("sync.team_library")
    }

    // The teams whose name the profile should give: one with none yet, or every team once the names this run read are
    // older than the profile's poll. The app's read of the teams never waits on the profile.
    async fn teams_to_name(&self) -> Result<Vec<TeamId>, SyncError> {
        unimplemented("sync.teams_to_name")
    }

    // Names the scopes body does not carry, from the account's profile, kept for the next launch offline.
    async fn name_teams(&self, names: Vec<(TeamId, String)>) -> Result<(), SyncError> {
        let _ = names;
        unimplemented("sync.name_teams")
    }

    async fn publish_team_connections(
        &self,
        team: TeamId,
        connections: Vec<TeamConnection>,
    ) -> Result<TeamPublish, SyncError> {
        let _ = (team, connections);
        unimplemented("sync.publish_team_connections")
    }

    // Also removes the folders and queries this device published that `folders` and `queries` no longer hold.
    async fn publish_team_saved_queries(
        &self,
        team: TeamId,
        folders: Vec<TeamFolder>,
        queries: Vec<TeamQuery>,
    ) -> Result<TeamPublish, SyncError> {
        let _ = (team, folders, queries);
        unimplemented("sync.publish_team_saved_queries")
    }

    // An edit of the team's own copies: only the named folders and queries go up, and nothing is removed. A field a
    // teammate changed since the copy was opened stays theirs unless this edit changed it too, which asks.
    async fn save_team_queries(
        &self,
        team: TeamId,
        folders: Vec<TeamEdit<TeamFolder>>,
        queries: Vec<TeamEdit<TeamQuery>>,
    ) -> Result<TeamPublish, SyncError> {
        let _ = (team, folders, queries);
        unimplemented("sync.save_team_queries")
    }

    // One id can be in several teams, so an item is always looked up in one of them.
    async fn team_library_item(&self, team: TeamId, item: TeamItemRef) -> Result<Option<TeamItem>, SyncError> {
        let _ = (team, item);
        unimplemented("sync.team_library_item")
    }

    async fn move_queries(&self, request: QueryMove) -> Result<QueryMoved, SyncError> {
        let _ = request;
        unimplemented("sync.move_queries")
    }

    // The moves not finished yet, and those that ended with the source kept, until they are dismissed.
    async fn query_moves(&self) -> Result<Vec<QueryMoveStatus>, SyncError> {
        unimplemented("sync.query_moves")
    }

    // Which copy stays, for a move that asks. Keeping the source also takes back a move that waits or is blocked. True
    // when both copies stay: the target's was there before the move, someone changed it, or this account cannot remove it.
    async fn answer_query_move(&self, answer: QueryMoveAnswer) -> Result<bool, SyncError> {
        let _ = answer;
        unimplemented("sync.answer_query_move")
    }

    // The person read why the move ended.
    async fn dismiss_query_move(
        &self,
        item: TeamItemRef,
        from: LibraryPlace,
        to: LibraryPlace,
    ) -> Result<(), SyncError> {
        let _ = (item, from, to);
        unimplemented("sync.dismiss_query_move")
    }

    // Copies under new ids, for a role that only reads and for a team this account leaves: of a team it no longer
    // reaches or opens, only its own edits that never went up. Answers the ids of the copies.
    async fn copy_team_items(&self, team: TeamId, items: Vec<TeamItemRef>) -> Result<Vec<TeamItemRef>, SyncError> {
        let _ = (team, items);
        unimplemented("sync.copy_team_items")
    }

    async fn remove_team_items(&self, team: TeamId, items: Vec<TeamItemRef>) -> Result<TeamPublish, SyncError> {
        let _ = (team, items);
        unimplemented("sync.remove_team_items")
    }

    async fn unsent_team_edits(&self) -> Result<Vec<UnsentTeamEdit>, SyncError> {
        unimplemented("sync.unsent_team_edits")
    }

    // None discards every team's.
    async fn discard_team_edits(&self, team: Option<TeamId>) -> Result<(), SyncError> {
        let _ = team;
        unimplemented("sync.discard_team_edits")
    }

    // The owner's store file and the team scopes of this state file, verified gone. Until it succeeds, Team Library
    // stays off for the owner, after a restart too.
    async fn delete_team_library_data(&self) -> Result<(), SyncError> {
        unimplemented("sync.delete_team_library_data")
    }

    async fn team_scope_status(&self) -> Result<Vec<TeamScopeStatus>, SyncError> {
        unimplemented("sync.team_scope_status")
    }

    // Kept on disk at once and applied once each team is pulled, so nothing is lost offline.
    async fn import_team_library(&self, teams: Vec<TeamLibraryImport>) -> Result<(), SyncError> {
        let _ = teams;
        unimplemented("sync.import_team_library")
    }

    // The secrets the team keeps for one of its connections, each opened and sealed for the destination the store's
    // copy names now. A secret sealed for another destination, one this device cannot open, and a kind with no
    // envelope are left out.
    async fn team_connection_secrets(&self, team: TeamId, connection: String) -> Result<Vec<TeamSecret>, SyncError> {
        let _ = (team, connection);
        unimplemented("sync.team_connection_secrets")
    }

    // Owner only, as every call down to `decide_team_items` is. What the server and this device see in the way now.
    async fn team_encryption_readiness(&self, team: TeamId) -> Result<TeamEncryptionReadiness, SyncError> {
        let _ = team;
        unimplemented("sync.team_encryption_readiness")
    }

    // Answers once the server took the start, needs a fresh step-up, and then converts in the passes. `acknowledged` is
    // everyone the readiness listed.
    async fn turn_on_team_encryption(
        &self,
        team: TeamId,
        acknowledged: Vec<AccountId>,
    ) -> Result<TeamConversion, SyncError> {
        let _ = (team, acknowledged);
        unimplemented("sync.turn_on_team_encryption")
    }

    async fn resume_team_conversion(&self, team: TeamId) -> Result<TeamConversion, SyncError> {
        let _ = team;
        unimplemented("sync.resume_team_conversion")
    }

    // At once: what is already on its way is finished, and nothing more goes up.
    async fn pause_team_conversion(&self, team: TeamId) -> Result<(), SyncError> {
        let _ = team;
        unimplemented("sync.pause_team_conversion")
    }

    // None unless the team is being converted, or this run finished converting it.
    async fn team_conversion(&self, team: TeamId) -> Result<Option<TeamConversion>, SyncError> {
        let _ = team;
        unimplemented("sync.team_conversion")
    }

    // Each on the copy its digest names; one the server changed since is asked about again.
    async fn decide_team_items(
        &self,
        team: TeamId,
        decisions: Vec<TeamItemDecision>,
    ) -> Result<TeamConversion, SyncError> {
        let _ = (team, decisions);
        unimplemented("sync.decide_team_items")
    }

    // Owners and admins: the items this device holds that the server lost or serves older, and that it does not send
    // on its own.
    async fn team_items_to_send_again(&self, team: TeamId) -> Result<Vec<TeamNamedItem>, SyncError> {
        let _ = team;
        unimplemented("sync.team_items_to_send_again")
    }

    async fn send_team_items_again(&self, team: TeamId, items: Vec<TeamItemRef>) -> Result<TeamPublish, SyncError> {
        let _ = (team, items);
        unimplemented("sync.send_team_items_again")
    }

    // Owner only, before `restart_team` is confirmed.
    async fn team_restart_preview(&self, team: TeamId) -> Result<TeamRestartPreview, SyncError> {
        let _ = team;
        unimplemented("sync.team_restart_preview")
    }

    // Owner only: the items no key opens after a restart, deleted for the whole team. Answers how many went.
    async fn remove_unreadable_team_items(&self, team: TeamId) -> Result<u32, SyncError> {
        let _ = team;
        unimplemented("sync.remove_unreadable_team_items")
    }
}

// The managed policy's word on the server this sign-in reaches (0055), read under the account's gate from a publish's
// check until its commit lands, as a move's commits are, so a value change lands wholly before the commit or after.
#[derive(Clone)]
pub struct TeamLibraryPolicy {
    pub gate: std::sync::Arc<tablepro_account::PolicyGate>,
    pub allowed: std::sync::Arc<dyn Fn() -> bool + Send + Sync>,
}

impl TeamLibraryPolicy {
    // With no account there is no policy, and no change to wait for.
    pub fn none() -> Self {
        Self {
            gate: std::sync::Arc::default(),
            allowed: std::sync::Arc::new(|| true),
        }
    }
}

// Whether the sign-in the service was opened with is still the account's. Reading the teams, a publish, an import and
// the push of a team's edits check it after every await, so nothing of one sign-in shows or goes out under another.
// The unsent edits, their discard, the status and the delete touch only this device's files and are kept with the
// owner, so a sign-out asks about them and deletes them after it signed out.
pub trait SignInGuard: Send + Sync {
    fn holds(&self) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamLibraryTeam {
    pub team: TeamId,
    pub name: Option<String>,
    // The team this is a vault of, besides its first one, and the vault's own name, first one included. Both as the last
    // scopes body said, also after an offline start.
    pub vault_of: Option<TeamId>,
    pub vault_name: Option<String>,
    // None until the first scopes body this run.
    pub role: Option<Role>,
    pub writable: bool,
    // False only while the team's `password_sync` is off (0051, Policies).
    pub syncs_passwords: bool,
    // None before the first scopes body, but for a team this device knows as encrypted.
    pub encryption: Option<TeamEncryption>,
    // None before the first scopes body, but for a team known as encrypted that this device cannot open.
    pub access: Option<TeamAccess>,
    // Rows a team key restart left that no key opens, for the owner to remove.
    pub unreadable_items: u32,
    // While the team is being encrypted or is encrypted: items this device was served in the clear and does not take, so
    // it lacks them or shows an older copy until the owner's device seals them.
    pub waiting_items: u32,
    pub items: Vec<TeamItem>,
}

// An item with who last changed it and when, as the last pull of it said; None before a pull named anyone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamItem {
    pub item: TeamLibraryItem,
    pub updated_by: Option<String>,
    pub updated_at_ms: Option<i64>,
}

// The id the team stores, compared without case as shipped Macs match them (0052, Team scope).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TeamItemRef {
    pub kind: TeamLibraryKind,
    pub id: String,
}

// `settings` is the connection's bundle (`ExportableConnection`); its secret keys never leave the device. Its secrets
// go up as team envelopes instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamConnection {
    pub id: Uuid,
    pub settings: Value,
    pub secrets: TeamSecrets,
}

// One secret of a team connection, by the name 0056's envelope table gives it.
#[derive(Debug, Clone)]
pub struct TeamSecret {
    pub kind: SecretKind,
    pub value: SecretString,
}

impl PartialEq for TeamSecret {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.value.expose_secret() == other.value.expose_secret()
    }
}

impl Eq for TeamSecret {}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TeamSecrets {
    // The team's envelopes of the connection stay as they are.
    #[default]
    Keep,
    // The secrets a saved connection signs in with that this device holds a value for. A kind with no value here keeps
    // the team's envelope, sealed again for a moved copy as an edit's are; one the copy no longer uses loses it.
    Set(Vec<TeamSecret>),
    // An edit of the team's copy names only what the person changed. Every other secret keeps the team's envelope, sealed
    // again for a moved copy when this device opens it for the destination the team's copy names now, else left as it
    // is; one the edited copy no longer uses loses it.
    Edit {
        set: Vec<TeamSecret>,
        cleared: Vec<SecretKind>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamFolder {
    pub id: Uuid,
    pub name: String,
    pub parent: Option<Uuid>,
    pub sort_order: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamQuery {
    pub id: Uuid,
    pub name: String,
    pub query: String,
    pub keyword: Option<String>,
    pub folder: Option<Uuid>,
    pub connection: Option<Uuid>,
    pub sort_order: i64,
}

// `opened` is the item as the editor showed it before the change, None for a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamEdit<T> {
    pub opened: Option<T>,
    pub edited: T,
}

// A publish ends after the pass it starts. With `edits` 0 the team already holds everything as it would be sent, but for
// what is in `left_out`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TeamPublish {
    pub edits: u32,
    pub conflicts: u32,
    pub unsent: u32,
    // The pass's error code while edits wait.
    pub problem: Option<String>,
    // Why the connections went without their secrets, when they did.
    pub secrets_left_out: Option<SecretsLeftOut>,
    // The items of a publish of everything that are on their way somewhere, or that a move put in this team (0157).
    // Nothing of them was sent.
    pub left_out: Vec<TeamItemRef>,
}

// Why a publish wrote no team envelope: the connection still goes up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretsLeftOut {
    // The team's `password_sync`, or this device's password sync, is off.
    PasswordsOff,
    // This device holds no current team key to seal with: its account is not confirmed yet, the key stopped or a
    // restart waits for the person's words.
    NotConfirmed,
    RotationDue,
    // The account's role writes no team envelope.
    Role,
    // The sign-in came from a license key, which writes no envelope: the account's own sign-in is needed (0112).
    InteractiveSignInRequired,
}

impl SecretsLeftOut {
    pub const fn code(self) -> &'static str {
        match self {
            Self::PasswordsOff => "sync.team_library.passwords_off",
            Self::NotConfirmed => "sync.team_library.not_confirmed",
            Self::RotationDue => "sync.team_library.rotation_due",
            Self::Role => "sync.team_library.passwords_role",
            Self::InteractiveSignInRequired => "sync.team_library.interactive_sign_in_required",
        }
    }
}

// Where a saved query lives (0157).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LibraryPlace {
    Personal,
    Team(TeamId),
}

// Folders and queries, by their ids in `from`. A folder brings everything in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryMove {
    pub from: LibraryPlace,
    pub to: LibraryPlace,
    // The folder of `to` that takes them, or its top level.
    pub folder: Option<String>,
    pub items: Vec<TeamItemRef>,
}

// Counts every item, those inside a folder too.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueryMoved {
    // In the target, and gone from the source.
    pub moved: u32,
    // In both places until the move ends, or until the person answers.
    pub waiting: u32,
    // Each still where it was, and only there.
    pub refused: Vec<(TeamItemRef, String)>,
    // The move is over and each place has a copy: neither could be taken away without losing what someone wrote.
    pub kept_both: Vec<TeamItemRef>,
    // Why items wait.
    pub problem: Option<String>,
}

// One side of a move that asks. `digest` names it in the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryCopy {
    pub digest: String,
    pub name: String,
    pub query: String,
    pub keyword: Option<String>,
    pub connection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryMoveState {
    // The target does not have it yet, or its folder still holds something: the app hides the source copy.
    Waiting,
    // It goes on by itself once `code` no longer holds. The target's copy may be hidden, so the source shows.
    Blocked {
        code: String,
    },
    // The copies say different things, and both show until the person picks one.
    Differs {
        source: Box<QueryCopy>,
        target: Box<QueryCopy>,
        // Each member the copies disagree on, by its name in a team's record: `name`, `query`, `keyword`,
        // `connection_client_id`, or one from a newer app.
        fields: Vec<String>,
        source_changed: bool,
        // Someone edited the target's copy since the move wrote it.
        target_changed: bool,
        // Keeping the source leaves the target's copy too: the move did not write it as it is now.
        keeps_both: bool,
        // The source has fields from a newer app that the target has no place for.
        newer_fields: bool,
    },
    // Over, with the source kept, until it is dismissed. `kept_both` when the target has a copy too.
    Refused {
        code: String,
        kept_both: bool,
    },
    // This device had deleted the item from `from`, and then found it nowhere else, so it is in `from` again.
    CameBack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryMoveStatus {
    pub item: TeamItemRef,
    pub name: Option<String>,
    pub from: LibraryPlace,
    pub to: LibraryPlace,
    // Without a source there is nothing to take back, and a dismissal ends the move with the target's copy kept.
    pub has_source: bool,
    pub state: QueryMoveState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryMoveKeep {
    Source,
    Target,
}

// The copies the person saw, as `Differs` named them. None for a move that did not ask, which only `Source` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryMoveSeen {
    pub source: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryMoveAnswer {
    pub item: TeamItemRef,
    pub from: LibraryPlace,
    pub to: LibraryPlace,
    pub seen: Option<QueryMoveSeen>,
    pub keep: QueryMoveKeep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsentState {
    Pending,
    Conflict,
    // The server's code, or the device's when it can see the refusal coming; listed until discarded.
    Refused { code: String },
    // An imported edit waiting for the team's first pull.
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsentTeamEdit {
    pub team: TeamId,
    pub item: TeamItemRef,
    pub name: Option<String>,
    pub deletion: bool,
    pub state: UnsentState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamScopeStatus {
    pub team: TeamId,
    pub last_synced_ms: Option<i64>,
    // Past grace or after a lapse: pulls go on and edits wait (0051, Gates).
    pub pull_only: bool,
    // A member's role, or a seat that reads only.
    pub write_forbidden: bool,
    pub problem: Option<String>,
}

// What 0.88 kept for one team: its unsent edits against the facade's versions, and the items it published or turned
// down, which only this device knew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamLibraryImport {
    pub team: TeamId,
    pub edits: Vec<ImportedEdit>,
    pub published: Vec<TeamItemRef>,
    pub declined: Vec<(TeamItemRef, Value)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedEdit {
    pub item: TeamItemRef,
    // None for a create, or an edit 0.88 sent without a base so the team would ask before bringing it back.
    pub base: Option<FacadeBase>,
    // None deletes.
    pub fields: Option<Value>,
    // It only moves someone else's item out of a folder this device deleted, so it never becomes this device's.
    pub moved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacadeBase {
    pub version: u64,
    // The item at that version, when 0.88 still held it.
    pub fields: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TeamLibraryError {
    #[error("the sign-in this sync service was opened with has ended")]
    SignedInChanged,
    // The app named another owner than the one this service's Team Library belongs to, as after a switch of account.
    #[error("this sync service's Team Library belongs to another account")]
    OtherOwner,
    #[error("this account reaches no such team")]
    UnknownTeam,
    #[error("this account's role does not write the team's library")]
    NotWritable,
    // A publish needs the team's copy to plan against.
    #[error("the team's library has not been pulled yet")]
    NotPulled,
    // Past grace or after a lapse: the edits wait on the device, as a publish's problem says.
    #[error("the team takes no edits for now")]
    PullOnly,
    #[error("{what} is not well formed")]
    Malformed { what: &'static str },
    #[error("the item is no longer there")]
    ItemGone,
    #[error("the target holds another version of this item")]
    ItemDiffers,
    #[error("the item is still on its way from another move")]
    StillMoving,
    #[error("the item waits for a choice between two versions")]
    InConflict,
    // None of it is here while it waits for the person, so a restore waits too: its address was never accepted here.
    #[error("the connection waits for approval on this device")]
    NeedsApproval,
    // Its connection is not on this person's list, or stays on this computer, so personal sync does not carry the query.
    #[error("the item would stay on this computer only")]
    OnlyOnThisComputer,
    // iCloud carries My Queries, and its last pass did not leave the copy there as it is here.
    #[error("iCloud is not known to have the item yet")]
    NotInIcloud,
    // The provider the person chose for their own data does not run, as while a policy forbids it.
    #[error("My Queries does not sync now")]
    MyQueriesNotSynced,
    // The notice of a query put back: the copy its move or undo counted on went from the other place too.
    #[error("the item came back, since its other copy was deleted")]
    CameBack,
    // An earlier delete did not finish: nothing of the owner's Team Library is read until one does.
    #[error("the Team Library data waits for its delete")]
    DeletePending,
    #[error("the Team Library data could not be deleted: {detail}")]
    DeleteFailed { detail: String },
    // Two of the team's records share the id once lower-cased, so an edit of it could land on either (0052).
    #[error("two of the team's items share this id")]
    IdCaseCollision,
    // 0152, Errors. The team's first items wait for the choice to encrypt them.
    #[error("the team's library is empty and not encrypted")]
    EncryptionOff,
    #[error("the team has no team key yet, and only its owner makes one")]
    NoTeamKey,
    #[error("this account does not hold the team's key yet")]
    NotConfirmed,
    #[error("the team's key stopped on this device")]
    KeyStopped,
    #[error("the team's key ended on this device")]
    KeyEnded,
    // The server says the library is not encrypted, or nothing at all, and this device holds the team's marker.
    #[error("the server took the team's encryption back")]
    SealingUndone,
    #[error("the team's key is of a kind only a newer app reads")]
    UpdateNeeded,
    #[error("the team's key has to change first")]
    RotationDue,
    // No sync ends the wait: this build cannot read the newest keys of someone who holds the team's, or the person has
    // to confirm someone again after a recovery (0108).
    #[error("the team's key has to change first, and that waits for the person")]
    RotationBlocked,
    // Something stands in the way of turning encryption on, or someone new would lose the library: read it again.
    #[error("the team is not ready to be encrypted")]
    NotReady,
    #[error("only the team's owner does this")]
    NotOwner,
    // The server has no encrypted libraries, or keeps turning them on closed.
    #[error("the server does not turn encryption on for this team")]
    EncryptionUnavailable,
    // The server asks for items this device already encrypted, again and again.
    #[error("the server keeps asking for items that were already encrypted")]
    ConversionStalled,
    // It calls the team encrypted and still holds items in the clear.
    #[error("the server says the team is encrypted, and holds items that are not")]
    LeftInTheClear,
    // The team's key works here, and the team's copy of the item is under a version of it this device can't open.
    #[error("this device can't open the team's copy of the item, so its edit waits")]
    ItemUnreadable,
}

impl TeamLibraryError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::SignedInChanged => "sync.team_library.signed_in_changed",
            Self::OtherOwner => "sync.team_library.other_owner",
            Self::UnknownTeam => "sync.team_library.unknown_team",
            Self::NotWritable => "sync.team_library.not_writable",
            Self::NotPulled => "sync.team_library.not_pulled",
            Self::PullOnly => "sync.team_library.pull_only",
            Self::Malformed { .. } => "sync.team_library.malformed",
            Self::ItemGone => "sync.team_library.item_gone",
            Self::ItemDiffers => "sync.team_library.item_differs",
            Self::StillMoving => "sync.team_library.still_moving",
            Self::InConflict => "sync.team_library.in_conflict",
            Self::NeedsApproval => "sync.team_library.needs_approval",
            Self::OnlyOnThisComputer => "sync.team_library.only_on_this_computer",
            Self::NotInIcloud => "sync.team_library.not_in_icloud",
            Self::MyQueriesNotSynced => "sync.team_library.my_queries_not_synced",
            Self::CameBack => "sync.team_library.came_back",
            Self::DeletePending => "sync.team_library.delete_pending",
            Self::DeleteFailed { .. } => "sync.team_library.delete_failed",
            Self::IdCaseCollision => "sync.team_library.id_case_collision",
            Self::EncryptionOff => "sync.team_library.encryption_off",
            Self::NoTeamKey => "sync.team_library.no_team_key",
            Self::NotConfirmed => "sync.team_library.not_confirmed",
            Self::SealingUndone => "sync.team_library.sealing_undone",
            Self::UpdateNeeded => "sync.team_library.update_needed",
            Self::RotationDue => "sync.team_library.rotation_due",
            Self::RotationBlocked => "sync.team_library.rotation_blocked",
            Self::NotReady => "sync.team_library.not_ready",
            Self::NotOwner => "sync.team_library.not_owner",
            Self::EncryptionUnavailable => "sync.team_library.encryption_unavailable",
            Self::ConversionStalled => "sync.team_library.conversion_stalled",
            Self::LeftInTheClear => "sync.team_library.left_in_the_clear",
            Self::ItemUnreadable => "sync.team_library.item_unreadable",
            Self::KeyStopped => "sync.team_library.key_stopped",
            Self::KeyEnded => "sync.team_library.key_ended",
        }
    }
}
