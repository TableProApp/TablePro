// Moving saved queries and folders between My Queries and the teams, and editing or copying a team's own (core ADR
// 0157). An id can be in several places at once, so every call names the place with it.

use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::team_library::{
    LibraryPlace, QueryMove, QueryMoveAnswer, QueryMoveKeep, QueryMoveState, QueryMoveStatus, QueryMoved,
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

// Counts the items a folder brought with it. `waiting` ones are in both places until the target has them, and
// `query_moves` lists them; `refused` ones are where they were.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QueryMoveInfo {
    pub moved: u32,
    pub waiting: u32,
    pub refused: Vec<RefusedQueryMoveInfo>,
    // The sync error while items wait.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum QueryMoveStateTag {
    // The app hides the copy in `from`.
    Waiting,
    // Both copies show until `answer_query_move`, which takes `source` back.
    SourceChanged { source: String },
    // Refused since the app started, and back in `from`.
    Refused { code: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QueryMoveStatusInfo {
    pub item: TeamLibraryItemRef,
    pub name: Option<String>,
    pub from: QueryPlaceTag,
    pub to: QueryPlaceTag,
    pub state: QueryMoveStateTag,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum QueryMoveKeepTag {
    // Also takes back a move that still waits.
    Source,
    // `shown` is the source as the person saw it, and `sync.changed` says it is another by now. Not `source`: C# takes a
    // field and a variant of one name for the same thing.
    Target { shown: String },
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
        problem: moved.problem,
    }
}

fn status_info(status: QueryMoveStatus) -> QueryMoveStatusInfo {
    QueryMoveStatusInfo {
        item: item_ref_info(status.item),
        name: status.name,
        from: place_tag(status.from),
        to: place_tag(status.to),
        state: match status.state {
            QueryMoveState::Waiting => QueryMoveStateTag::Waiting,
            QueryMoveState::SourceChanged { source } => QueryMoveStateTag::SourceChanged { source },
            QueryMoveState::Refused { code } => QueryMoveStateTag::Refused { code },
        },
    }
}

fn keep(tag: QueryMoveKeepTag) -> QueryMoveKeep {
    match tag {
        QueryMoveKeepTag::Source => QueryMoveKeep::Source,
        QueryMoveKeepTag::Target { shown } => QueryMoveKeep::Target { source: shown },
    }
}

#[uniffi::export]
impl SyncService {
    // Queries and folders by their ids in `from`, each folder with everything in it, into `to_folder` or the top level
    // of `to`. The core reads and writes its own saved queries, so an app that keeps a store of its own hands its edits
    // over first and reads the core's again after. Undo is a move back.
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

    pub async fn answer_query_move(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        item: TeamLibraryItemRef,
        from: QueryPlaceTag,
        to: QueryPlaceTag,
        keep_copy: QueryMoveKeepTag,
    ) -> Result<(), CoreError> {
        let answer = QueryMoveAnswer {
            item: item_ref(item),
            from: place(from)?,
            to: place(to)?,
            keep: keep(keep_copy),
        };
        self.on_team_library(expected_owner, move |control| async move {
            control.answer_query_move(answer).await
        })
        .await
    }

    // An editor's save of a team's own query, or a folder's rename: only the named items go up. A query keeps the folder
    // it names here.
    pub async fn save_team_queries(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        folders: Vec<TeamFolderArg>,
        queries: Vec<TeamQueryArg>,
    ) -> Result<TeamPublishInfo, CoreError> {
        let team = team(&team_id)?;
        let folders = folders.into_iter().map(folder).collect::<Result<Vec<_>, _>>()?;
        let queries = queries.into_iter().map(query).collect::<Result<Vec<_>, _>>()?;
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
    fn a_changed_source_reaches_the_app_with_the_copy_its_answer_names() {
        let item = TeamLibraryItemRef {
            kind: TeamLibraryKindTag::Query,
            id: "q".to_owned(),
        };
        let shown = status_info(QueryMoveStatus {
            item: item_ref(item.clone()),
            name: Some("Revenue".to_owned()),
            from: LibraryPlace::Personal,
            to: TEAM,
            state: QueryMoveState::SourceChanged {
                source: "seen".to_owned(),
            },
        });

        assert_eq!((shown.item, shown.from), (item, QueryPlaceTag::MyQueries));
        let QueryMoveStateTag::SourceChanged { source } = shown.state else {
            panic!("{:?}", shown.state);
        };
        assert_eq!(
            keep(QueryMoveKeepTag::Target { shown: source }),
            QueryMoveKeep::Target {
                source: "seen".to_owned()
            }
        );
    }
}
