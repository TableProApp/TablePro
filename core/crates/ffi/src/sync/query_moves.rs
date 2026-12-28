// Moving saved queries and folders between My Queries and the teams, and editing or copying a team's own (core ADR
// 0157). An id can be in several places at once, so every call names the place with it.

use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::team_library::{
    LibraryPlace, MyQueriesCarrier, QueryCopy, QueryMove, QueryMoveAnswer, QueryMoveKeep, QueryMoveSeen,
    QueryMoveState, QueryMoveStatus, QueryMoved, TeamEdit,
};

use super::service::SyncService;
use super::team_library::{
    TeamFolderArg, TeamLibraryItemInfo, TeamLibraryItemRef, TeamLibraryOwnerArg, TeamPublishInfo, TeamQueryArg, folder,
    item_info, item_ref, item_ref_info, publish_info, query, team,
};
use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum QueryPlaceTag {
    MyQueries,
    Team { team_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RefusedQueryMoveInfo {
    pub item: TeamLibraryItemRef,
    // The server's code, or `sync.team_library.item_gone`, `.item_differs`, `.still_moving`, `.in_conflict` or
    // `.id_case_collision`.
    pub code: String,
}

// Counts the items a folder brought with it. `moved` ones are gone from `from`; `waiting` ones are in both places and
// `query_moves` lists them; `refused` ones are only where they were; `kept_both` ones stay in both, and the move is over.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QueryMoveInfo {
    pub moved: u32,
    pub waiting: u32,
    pub refused: Vec<RefusedQueryMoveInfo>,
    pub kept_both: Vec<TeamLibraryItemRef>,
    // Why items wait: a sync error, or the code of the first blocked one.
    pub problem: Option<String>,
}

// One copy of an item whose move asks. The answer names it by `digest`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QueryCopyInfo {
    pub digest: String,
    pub name: String,
    pub query: String,
    pub keyword: Option<String>,
    pub connection_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum QueryMoveStateTag {
    // The app hides the copy in `from`, and leaves the item out of a publish of everything.
    Waiting,
    // Goes on by itself once `code` no longer holds, which may take the person or the team's owner; both copies show.
    // `sync.team_library.only_on_this_computer` is a copy in My Queries that does not sync, as when its connection is not
    // on this person's list. `sync.team_library.not_in_icloud` waits for `my_queries_carried_by`, and
    // `sync.account_choice` for the person's Move my data or Start empty. The rest are the team's own problem code,
    // `sync.locked`, or a `sync.` code of the account.
    // One taken back can be blocked with no copy in `to`: this device cannot read whether `to` has one.
    Blocked {
        code: String,
    },
    // Both copies show until `answer_query_move`. `fields` names what they disagree on: `name`, `query`, `keyword`,
    // `connection_client_id`, or a field of a newer app. My Queries renames a second query of one name and drops a
    // keyword in use.
    Differs {
        source: QueryCopyInfo,
        target: QueryCopyInfo,
        fields: Vec<String>,
        source_changed: bool,
        // Someone edited the copy in `to` since the move.
        target_changed: bool,
        // Keeping the source leaves the copy in `to` too.
        keeps_both: bool,
        // A newer app wrote fields that My Queries has no place for.
        newer_fields: bool,
    },
    // Over, also after a restart, until `dismiss_query_move` or the next move of it. The item is in `from`, and in `to` as
    // well when `kept_both`.
    Refused {
        code: String,
        kept_both: bool,
    },
    // A notice until `dismiss_query_move` or the next move of it. The item was moved, or its move taken back, and then
    // its other copy was deleted on another device, so the core put it back in `from`, or in My Queries when `from`
    // takes no writes.
    CameBack,
}

// What My Queries sync with while TablePro Sync does not carry them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MyQueriesCarrierArg {
    // Nothing: personal sync is off, and this computer is where they are kept.
    ThisComputer,
    // `held` is every query and folder iCloud has with the content this computer has.
    Icloud { fetch: u64, held: Vec<TeamLibraryItemRef> },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QueryMoveStatusInfo {
    pub item: TeamLibraryItemRef,
    pub name: Option<String>,
    pub from: QueryPlaceTag,
    pub to: QueryPlaceTag,
    // False once `from` no longer has the item. Offer `dismiss_query_move` then: there is nothing to take back.
    pub has_source: bool,
    pub state: QueryMoveStateTag,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum QueryMoveKeepTag {
    // Also takes back a move that waits or is blocked.
    Source,
    // Only for a move that asks.
    Target,
}

// The two copies `Differs` showed, by their digests.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QueryMoveSeenArg {
    pub source: String,
    pub target: String,
}

// `opened` is the item as the editor showed it before the change, none for a new one.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TeamFolderEditArg {
    pub opened: Option<TeamFolderArg>,
    pub edited: TeamFolderArg,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TeamQueryEditArg {
    pub opened: Option<TeamQueryArg>,
    pub edited: TeamQueryArg,
}

fn place(tag: QueryPlaceTag) -> Result<LibraryPlace, CoreError> {
    Ok(match tag {
        QueryPlaceTag::MyQueries => LibraryPlace::Personal,
        QueryPlaceTag::Team { team_id } => LibraryPlace::Team(team(&team_id)?),
    })
}

fn place_tag(place: LibraryPlace) -> QueryPlaceTag {
    match place {
        LibraryPlace::Personal => QueryPlaceTag::MyQueries,
        LibraryPlace::Team(team) => QueryPlaceTag::Team {
            team_id: ScopeName::Team(team).wire(),
        },
    }
}

fn move_info(moved: QueryMoved) -> QueryMoveInfo {
    QueryMoveInfo {
        moved: moved.moved,
        waiting: moved.waiting,
        refused: moved
            .refused
            .into_iter()
            .map(|(item, code)| RefusedQueryMoveInfo {
                item: item_ref_info(item),
                code,
            })
            .collect(),
        kept_both: moved.kept_both.into_iter().map(item_ref_info).collect(),
        problem: moved.problem,
    }
}

fn copy_info(copy: QueryCopy) -> QueryCopyInfo {
    QueryCopyInfo {
        digest: copy.digest,
        name: copy.name,
        query: copy.query,
        keyword: copy.keyword,
        connection_id: copy.connection,
    }
}

fn status_info(status: QueryMoveStatus) -> QueryMoveStatusInfo {
    QueryMoveStatusInfo {
        item: item_ref_info(status.item),
        name: status.name,
        from: place_tag(status.from),
        to: place_tag(status.to),
        has_source: status.has_source,
        state: match status.state {
            QueryMoveState::Waiting => QueryMoveStateTag::Waiting,
            QueryMoveState::Blocked { code } => QueryMoveStateTag::Blocked { code },
            QueryMoveState::Differs {
                source,
                target,
                fields,
                source_changed,
                target_changed,
                keeps_both,
                newer_fields,
            } => QueryMoveStateTag::Differs {
                source: copy_info(*source),
                target: copy_info(*target),
                fields,
                source_changed,
                target_changed,
                keeps_both,
                newer_fields,
            },
            QueryMoveState::Refused { code, kept_both } => QueryMoveStateTag::Refused { code, kept_both },
            QueryMoveState::CameBack => QueryMoveStateTag::CameBack,
        },
    }
}

fn keep(tag: QueryMoveKeepTag) -> QueryMoveKeep {
    match tag {
        QueryMoveKeepTag::Source => QueryMoveKeep::Source,
        QueryMoveKeepTag::Target => QueryMoveKeep::Target,
    }
}

#[uniffi::export]
impl SyncService {
    // Queries and folders by their ids in `from`, each folder with everything in it, into `to_folder` or the top level
    // of `to`. Undo is a move back.
    //
    // The core reads and writes its own saved queries, so an app that keeps a store of its own hands its edits over first
    // and reads the core's again after. That app's own publish of everything, as the Mac's, leaves out every item
    // `query_moves` lists as `Waiting`, `Blocked` or `Differs`: its list still has the source copy, and sending that would
    // write over the team's or put the query in another team.
    pub async fn move_saved_queries(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        from: QueryPlaceTag,
        to: QueryPlaceTag,
        to_folder: Option<String>,
        items: Vec<TeamLibraryItemRef>,
    ) -> Result<QueryMoveInfo, CoreError> {
        let request = QueryMove {
            from: place(from)?,
            to: place(to)?,
            folder: to_folder.filter(|folder| !folder.is_empty()),
            items: items.into_iter().map(item_ref).collect(),
        };
        let moved = self
            .on_team_library(expected_owner, move |control| async move {
                control.move_queries(request).await
            })
            .await?;
        Ok(move_info(moved))
    }

    // Read again after every pass, as the teams are.
    pub async fn query_moves(
        &self,
        expected_owner: TeamLibraryOwnerArg,
    ) -> Result<Vec<QueryMoveStatusInfo>, CoreError> {
        let moves = self
            .on_team_library(
                expected_owner,
                move |control| async move { control.query_moves().await },
            )
            .await?;
        Ok(moves.into_iter().map(status_info).collect())
    }

    // `seen` is what `Differs` showed, none for a move that did not ask. `sync.changed` when either copy is another one by
    // now: read the moves again. True when both copies stay.
    pub async fn answer_query_move(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        item: TeamLibraryItemRef,
        from: QueryPlaceTag,
        to: QueryPlaceTag,
        seen: Option<QueryMoveSeenArg>,
        keep_copy: QueryMoveKeepTag,
    ) -> Result<bool, CoreError> {
        let answer = QueryMoveAnswer {
            item: item_ref(item),
            from: place(from)?,
            to: place(to)?,
            seen: seen.map(|seen| QueryMoveSeen {
                source: seen.source,
                target: seen.target,
            }),
            keep: keep(keep_copy),
        };
        self.on_team_library(expected_owner, move |control| async move {
            control.answer_query_move(answer).await
        })
        .await
    }

    // Ends a `Refused` one, a `CameBack` notice, any whose `has_source` is false, and one that is `Blocked` after it was
    // taken back. No copy is deleted. Any other move goes on.
    pub async fn dismiss_query_move(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        item: TeamLibraryItemRef,
        from: QueryPlaceTag,
        to: QueryPlaceTag,
    ) -> Result<(), CoreError> {
        let (item, from, to) = (item_ref(item), place(from)?, place(to)?);
        self.on_team_library(expected_owner, move |control| async move {
            control.dismiss_query_move(item, from, to).await
        })
        .await
    }

    // For an app whose My Queries sync with iCloud, or with nothing. The core does not see iCloud, so a query that goes
    // from a team to My Queries keeps its team copy, `Blocked` with `sync.team_library.not_in_icloud`, until
    // `my_queries_carried_by` names it. Nothing of this is kept: say it again after a start, after each change of what
    // carries My Queries, and after each CloudKit pass.
    //
    // Call this first, then fetch from iCloud, and pass the number with what the fetch found.
    pub async fn icloud_fetch_starts(&self, expected_owner: TeamLibraryOwnerArg) -> Result<u64, CoreError> {
        self.on_team_library(expected_owner, move |control| async move {
            control.icloud_fetch_starts().await
        })
        .await
    }

    // Leave out of `held` what iCloud has not confirmed, and what differs from this computer's copy. False: another fetch
    // began since, or one ended with this number, so fetch again.
    pub async fn my_queries_carried_by(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        carrier: MyQueriesCarrierArg,
    ) -> Result<bool, CoreError> {
        let carrier = match carrier {
            MyQueriesCarrierArg::ThisComputer => MyQueriesCarrier::ThisComputer,
            MyQueriesCarrierArg::Icloud { fetch, held } => MyQueriesCarrier::Icloud {
                fetch,
                held: held.into_iter().map(item_ref).collect(),
            },
        };
        self.on_team_library(expected_owner, move |control| async move {
            control.my_queries_carried_by(carrier).await
        })
        .await
    }

    // An editor's save of a team's own query, or a folder's rename: only the named items go up. A field this edit left
    // alone keeps what a teammate made of it since; one both changed is a conflict, as `conflicts` counts.
    // A field an open conflict asks about fails the save with `sync.team_library.in_conflict`, and nothing is saved.
    pub async fn save_team_queries(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        folders: Vec<TeamFolderEditArg>,
        queries: Vec<TeamQueryEditArg>,
    ) -> Result<TeamPublishInfo, CoreError> {
        let team = team(&team_id)?;
        let folders = folders
            .into_iter()
            .map(|edit| {
                Ok(TeamEdit {
                    opened: edit.opened.map(folder).transpose()?,
                    edited: folder(edit.edited)?,
                })
            })
            .collect::<Result<Vec<_>, CoreError>>()?;
        let queries = queries
            .into_iter()
            .map(|edit| {
                Ok(TeamEdit {
                    opened: edit.opened.map(query).transpose()?,
                    edited: query(edit.edited)?,
                })
            })
            .collect::<Result<Vec<_>, CoreError>>()?;
        let publish = self
            .on_team_library(expected_owner, move |control| async move {
                control.save_team_queries(team, folders, queries).await
            })
            .await?;
        Ok(publish_info(publish))
    }

    // None once the team no longer has it, or while this device cannot open the team.
    pub async fn team_library_item(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        item: TeamLibraryItemRef,
    ) -> Result<Option<TeamLibraryItemInfo>, CoreError> {
        let names = self.host.driver_names();
        let team = team(&team_id)?;
        let item = item_ref(item);
        let found = self
            .on_team_library(expected_owner, move |control| async move {
                control.team_library_item(team, item).await
            })
            .await?;
        Ok(found.map(|item| item_info(item, names)))
    }

    // For a viewer, and before leaving a team. Of a team this account no longer reaches or opens, only its own edits
    // that never went up are there to copy. Answers the copies, whose ids are new.
    pub async fn copy_team_items_to_my_queries(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        items: Vec<TeamLibraryItemRef>,
    ) -> Result<Vec<TeamLibraryItemRef>, CoreError> {
        let team = team(&team_id)?;
        let items = items.into_iter().map(item_ref).collect();
        let copied = self
            .on_team_library(expected_owner, move |control| async move {
                control.copy_team_items(team, items).await
            })
            .await?;
        Ok(copied.into_iter().map(item_ref_info).collect())
    }
}

#[cfg(test)]
mod tests {
    use tablepro_keys::encoding::TeamId;
    use uuid::Uuid;

    use super::super::team_library::TeamLibraryKindTag;
    use super::*;

    const TEAM: LibraryPlace = LibraryPlace::Team(TeamId(Uuid::from_u128(0x0191_0000_0000_7000_8000_0000_0000_00AA)));

    #[test]
    fn a_place_crosses_as_my_queries_or_a_team_and_any_other_scope_is_refused() {
        let personal_scope = QueryPlaceTag::Team {
            team_id: "personal".to_owned(),
        };

        assert_eq!(place_tag(LibraryPlace::Personal), QueryPlaceTag::MyQueries);
        for kept in [LibraryPlace::Personal, TEAM] {
            assert_eq!(place(place_tag(kept)).unwrap(), kept);
        }
        assert_eq!(place(personal_scope).unwrap_err().code(), "sync.team_library.malformed");
    }

    #[test]
    fn copies_that_differ_reach_the_app_with_what_the_answer_names() {
        let item = TeamLibraryItemRef {
            kind: TeamLibraryKindTag::Query,
            id: "q".to_owned(),
        };
        let copy = |digest: &str, name: &str| QueryCopy {
            digest: digest.to_owned(),
            name: name.to_owned(),
            query: "SELECT 1".to_owned(),
            keyword: None,
            connection: Some("c".to_owned()),
        };
        let shown = status_info(QueryMoveStatus {
            item: item_ref(item.clone()),
            name: Some("Revenue".to_owned()),
            from: LibraryPlace::Personal,
            to: TEAM,
            has_source: true,
            state: QueryMoveState::Differs {
                source: Box::new(copy("s", "Revenue")),
                target: Box::new(copy("t", "Revenue 2")),
                fields: vec!["name".to_owned()],
                source_changed: true,
                target_changed: false,
                keeps_both: false,
                newer_fields: false,
            },
        });

        assert_eq!((shown.item, shown.from), (item, QueryPlaceTag::MyQueries));
        assert!(shown.has_source);
        let QueryMoveStateTag::Differs {
            source,
            target,
            fields,
            source_changed: true,
            target_changed: false,
            keeps_both: false,
            newer_fields: false,
        } = shown.state
        else {
            panic!("{:?}", shown.state);
        };
        assert_eq!(fields, ["name"]);
        assert_eq!(
            (source.query.as_str(), source.connection_id.as_deref()),
            ("SELECT 1", Some("c"))
        );
        assert_eq!((source.digest.as_str(), source.name.as_str()), ("s", "Revenue"));
        assert_eq!((target.digest.as_str(), target.name.as_str()), ("t", "Revenue 2"));
    }
}
