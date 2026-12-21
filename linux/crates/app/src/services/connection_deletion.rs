use std::sync::Arc;

use tablepro_core::credentials::SecretVault;
use tablepro_session::SessionKey;
use tablepro_session::connect::ConnectionWrites;
use tablepro_session::runtime::Tasks;
use tablepro_storage::{QueryHistory, SavedQueryDatabase};
use uuid::Uuid;

use super::deletion_error::DeletionError;
use super::deletion_report::{DeletionReport, PurgeFailure};
use crate::persistence::{ColumnLayoutStore, FilterSettingsStore, HighlightRulesStore};
use crate::workspace::{WorkspaceSaveError, WorkspaceStore};

/// What the user chose in the delete dialog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeletionOptions {
    pub delete_history: bool,
}

/// Deletes a saved connection, then everything stored for it.
///
/// The order is what keeps a failure recoverable: the secrets go first,
/// because a secret with no entry is orphaned in the keyring while an
/// entry with no secrets only asks for them again. What is kept for the
/// connection goes last, once nothing can reach it.
///
/// GTK-thread only, like the layout, filter and workspace stores.
pub struct ConnectionDeletion {
    pub secrets: Arc<dyn SecretVault>,
    pub connections: Arc<dyn ConnectionWrites>,
    pub column_layouts: ColumnLayoutStore,
    pub filters: FilterSettingsStore,
    pub highlight_rules: HighlightRulesStore,
    pub workspaces: WorkspaceStore,
    /// `None` when the history database did not open.
    pub history: Option<QueryHistory>,
    /// `None` when the saved queries' store did not open.
    pub saved: Option<SavedQueryDatabase>,
    pub spawner: Tasks,
}

impl ConnectionDeletion {
    pub async fn run(&self, id: Uuid, options: DeletionOptions) -> Result<DeletionReport, DeletionError> {
        // The Secret Service client runs on the runtime.
        let secrets = self.secrets.clone();
        self.spawner
            .spawn_task(async move { secrets.delete_connection(id).await })
            .await
            .map_err(DeletionError::Interrupted)?
            .map_err(DeletionError::Secrets)?;
        self.connections.remove(id).await.map_err(DeletionError::Entry)?;
        Ok(self.purge(id, options).await)
    }

    async fn purge(&self, id: Uuid, options: DeletionOptions) -> DeletionReport {
        let mut report = DeletionReport::default();
        self.column_layouts.forget_connection(id);
        self.filters.forget_connection(id);
        self.highlight_rules.forget_connection(id);
        // Awaited inside the delete's hold, so a quit right after it
        // cannot leave them on disk.
        for result in [
            self.column_layouts.flush().await,
            self.filters.flush().await,
            self.highlight_rules.flush().await,
        ] {
            if let Err(error) = result {
                report.purge_failures.push(PurgeFailure::Settings(error));
            }
        }
        // Copies kept before an upgrade hold the connection's tables and filter values, and are not
        // worth keeping without them.
        let files = [
            self.column_layouts.path().to_owned(),
            self.filters.path().to_owned(),
            self.highlight_rules.path().to_owned(),
        ];
        let copies = self
            .spawner
            .spawn_blocking_task(move || {
                files
                    .iter()
                    .try_for_each(|file| tablepro_storage::upgrade_copies::remove_all_blocking(file).map(drop))
            })
            .await;
        if let Some(error) = match copies {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.to_string()),
            Err(failure) => Some(failure.to_string()),
        } {
            report
                .purge_failures
                .push(PurgeFailure::Workspace(WorkspaceSaveError::Purge(error)));
        }
        if let Err(error) = self.workspaces.purge(&SessionKey::Saved(id)).await {
            report.purge_failures.push(PurgeFailure::Workspace(error));
        }
        if let Err(error) = self.workspaces.purge_databases_of(id).await {
            report.purge_failures.push(PurgeFailure::Workspace(error));
        }
        // The queries saved under the connection name tables only its
        // database has, so they go with it whatever the history switch
        // says.
        match self.saved.clone() {
            Some(saved) => {
                let saved_queries = saved.saved_queries();
                let removed = self
                    .spawner
                    .spawn_task(async move { saved_queries.delete_for_connection(id).await })
                    .await;
                if let Some(error) = failure_text(removed) {
                    report.purge_failures.push(PurgeFailure::SavedQueries(error));
                }
            }
            None => report
                .purge_failures
                .push(PurgeFailure::SavedQueries("the saved queries did not open".to_owned())),
        }
        if options.delete_history {
            match self.history.clone() {
                Some(history) => {
                    let removed = self
                        .spawner
                        .spawn_task(async move { history.delete_for_connection(id).await })
                        .await;
                    if let Some(error) = failure_text(removed) {
                        report.purge_failures.push(PurgeFailure::History(error));
                    }
                }
                None => report
                    .purge_failures
                    .push(PurgeFailure::History("the query history did not open".to_owned())),
            }
        }
        report
    }
}

fn failure_text<T, E: std::fmt::Display>(
    outcome: Result<Result<T, E>, tablepro_session::runtime::TaskFailure>,
) -> Option<String> {
    match outcome {
        Ok(Ok(_)) => None,
        Ok(Err(error)) => Some(error.to_string()),
        Err(failure) => Some(failure.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use futures::future::BoxFuture;
    use secrecy::SecretString;
    use tablepro_core::credentials::{SecretError, SecretKind};
    use tablepro_core::{AuthMode, Combinator, FilterOp, FilterRule, FilterSet, FilterValue, TlsConfig};
    use tablepro_session::connect::StoreConnectionWrites;
    use tablepro_storage::query_history::{HistoryPageRequest, HistoryQuery, NewEntry, Outcome};
    use tablepro_storage::saved_queries::NewSavedQuery;
    use tablepro_storage::{
        ConnectionStore, DraftId, DraftStore, FileEdit, SavedConnection, StorageError, StoragePaths,
    };
    use tablepro_test_support::{Call, FakeSecretVault};

    use super::*;
    use crate::services::grid::ColumnLayout;
    use crate::test_support::paused_tasks;
    use crate::workspace::{TabRecord, WorkspaceFileName, WorkspaceRecord};

    type Log = Arc<Mutex<Vec<String>>>;

    /// The list on disk, noting at each removal whether the secrets were
    /// already deleted and the saved tabs were still there.
    struct LoggedWrites {
        writes: StoreConnectionWrites,
        vault: Arc<FakeSecretVault>,
        log: Log,
        tabs: PathBuf,
    }

    impl ConnectionWrites for LoggedWrites {
        fn save(&self, connection: SavedConnection, file: Option<FileEdit>) -> BoxFuture<'_, Result<(), StorageError>> {
            self.writes.save(connection, file)
        }

        fn remove(&self, id: Uuid) -> BoxFuture<'_, Result<(), StorageError>> {
            let secrets_gone = self.vault.calls().contains(&Call::DeleteConnection(id));
            self.log.lock().unwrap().push(format!(
                "list, secrets deleted: {secrets_gone}, tabs still saved: {}",
                self.tabs.exists()
            ));
            self.writes.remove(id)
        }
    }

    struct Fixture {
        _root: tempfile::TempDir,
        paths: StoragePaths,
        store: ConnectionStore,
        vault: Arc<FakeSecretVault>,
        layouts: ColumnLayoutStore,
        filters: FilterSettingsStore,
        highlight_rules: HighlightRulesStore,
        workspaces: WorkspaceStore,
        drafts: DraftStore,
        history: QueryHistory,
        saved: SavedQueryDatabase,
        id: Uuid,
        other: Uuid,
        log: Log,
    }

    fn connection(id: Uuid) -> SavedConnection {
        SavedConnection {
            id,
            name: "Prod".to_owned(),
            driver_id: "postgres".to_owned(),
            host: "db.example.com".to_owned(),
            port: 5432,
            database: "shop".to_owned(),
            username: "app".to_owned(),
            tls: TlsConfig::verify_full(),
            safe_mode: tablepro_core::SafeModeLevel::Silent,
            external_access: tablepro_core::ExternalAccess::ReadOnly,
            ai_policy: tablepro_core::AiPolicy::Ask,
            query_timeout_secs: None,
            auth_mode: AuthMode::Password,
            ssh: None,
            last_opened_at: None,
            color: None,
            group_id: None,
            project_id: None,
            order: 0,
            tags: Vec::new(),
            icon: None,
            options: Default::default(),
            details: Default::default(),
            device: Default::default(),
            unknown: Default::default(),
        }
    }

    fn named_width() -> ColumnLayout {
        ColumnLayout::default().with_width("name", 120)
    }

    fn filter() -> FilterSet {
        FilterSet {
            combinator: Combinator::And,
            rules: vec![FilterRule {
                column: "name".into(),
                op: FilterOp::Eq,
                value: Some(FilterValue::Single("alice".into())),
            }],
            extra_sql: None,
        }
    }

    fn ran(query: &str, connection: Uuid) -> NewEntry {
        NewEntry {
            record_id: uuid::Uuid::new_v4(),
            query: query.to_owned(),
            driver_id: "postgres".to_owned(),
            connection_id: connection,
            connection_name: "Prod".to_owned(),
            executed_at: std::time::SystemTime::now(),
            duration_us: Some(1),
            rows_affected: Some(0),
            outcome: Outcome::Success,
            details: Default::default(),
        }
    }

    /// Two connections with something of every kind stored for each.
    async fn fixture() -> Fixture {
        let root = tempfile::tempdir().expect("tempdir");
        let paths = StoragePaths::under(root.path(), "tablepro-test", "app.tablepro.Test");
        let tasks = paused_tasks();
        let store = ConnectionStore::new(&paths);
        let vault = Arc::new(FakeSecretVault::new());
        let layouts = ColumnLayoutStore::load(paths.column_layouts_file(), &tasks);
        let filters = FilterSettingsStore::load(paths.filter_settings_file(), &tasks);
        let highlight_rules = HighlightRulesStore::load(paths.highlight_rules_file(), &tasks);
        let drafts = DraftStore::new(paths.drafts_dir());
        let workspaces = WorkspaceStore::start(paths.workspaces_dir(), drafts.clone(), &tasks);
        let history = QueryHistory::open(&paths).await.expect("the history");
        let saved = SavedQueryDatabase::open(&paths).await.expect("the saved queries");
        let (id, other) = (Uuid::new_v4(), Uuid::new_v4());
        for connection_id in [id, other] {
            store.upsert_blocking(connection(connection_id)).expect("the entry");
            vault
                .store(
                    connection_id,
                    SecretKind::DatabasePassword,
                    &SecretString::from("s3cret"),
                    "label",
                )
                .await
                .expect("the password");
            layouts.save(connection_id, Some("public"), "users", &named_width());
            filters.set_filters(connection_id, Some("public"), "users", filter());
            highlight_rules.set_rules(
                connection_id,
                Some("public"),
                "users",
                vec![crate::services::grid::HighlightRule::new("name")],
            );
            let key = SessionKey::Saved(connection_id);
            let draft = DraftId::new();
            drafts
                .write_blocking(&WorkspaceFileName::for_key(&key).draft_scope(), draft, "SELECT 1")
                .expect("a draft");
            workspaces
                .schedule(
                    &key,
                    WorkspaceRecord {
                        active_tab: Some(0),
                        tabs: vec![TabRecord::Editor {
                            draft,
                            file: None,
                            database: None,
                            name: None,
                            ordinal: None,
                            untitled: false,
                        }],
                    },
                )
                .expect("scheduled");
            workspaces.flush(&key).await.expect("the saved tabs");
            history
                .record(ran("SELECT * FROM users", connection_id))
                .await
                .expect("a history entry");
            saved
                .saved_queries()
                .save(NewSavedQuery {
                    name: "users".to_owned(),
                    query: "SELECT * FROM users".to_owned(),
                    connection_id: Some(connection_id),
                    connection_name: "Prod".to_owned(),
                })
                .await
                .expect("a saved query");
        }
        Fixture {
            _root: root,
            paths,
            store,
            vault,
            layouts,
            filters,
            highlight_rules,
            workspaces,
            drafts,
            history,
            saved,
            id,
            other,
            log: Log::default(),
        }
    }

    impl Fixture {
        fn deletion(&self) -> ConnectionDeletion {
            ConnectionDeletion {
                secrets: self.vault.clone(),
                connections: Arc::new(LoggedWrites {
                    writes: StoreConnectionWrites::new(self.store.clone(), paused_tasks()),
                    vault: self.vault.clone(),
                    log: self.log.clone(),
                    tabs: self.tabs(self.id),
                }),
                column_layouts: self.layouts.clone(),
                filters: self.filters.clone(),
                highlight_rules: self.highlight_rules.clone(),
                workspaces: self.workspaces.clone(),
                history: Some(self.history.clone()),
                saved: Some(self.saved.clone()),
                spawner: paused_tasks(),
            }
        }

        fn tabs(&self, id: Uuid) -> PathBuf {
            self.paths
                .workspaces_dir()
                .join(WorkspaceFileName::for_key(&SessionKey::Saved(id)).file_name())
        }

        fn drafts_of(&self, id: Uuid) -> PathBuf {
            self.drafts.root().join(
                WorkspaceFileName::for_key(&SessionKey::Saved(id))
                    .draft_scope()
                    .as_str(),
            )
        }

        fn listed(&self, id: Uuid) -> bool {
            self.store
                .load_blocking()
                .expect("the list")
                .iter()
                .any(|saved| saved.id == id)
        }

        fn has_password(&self, id: Uuid) -> bool {
            self.vault.stored_secret(id, SecretKind::DatabasePassword).is_some()
        }

        async fn history_count(&self, id: Uuid) -> u64 {
            self.history.count_for_connection(id).await.expect("the count")
        }

        async fn saved_query_count(&self, id: Uuid) -> usize {
            self.saved
                .saved_queries()
                .list(Some(id))
                .await
                .expect("the saved queries")
                .len()
        }

        /// Everything stored for `id` other than its entry and secrets
        /// is still there.
        async fn kept_everything_for(&self, id: Uuid) {
            assert_eq!(self.layouts.layout(id, Some("public"), "users"), named_width());
            assert_eq!(self.filters.filters(id, Some("public"), "users"), filter());
            assert!(self.tabs(id).exists(), "the saved tabs went");
            assert!(self.drafts_of(id).exists(), "the drafts went");
            assert_eq!(self.history_count(id).await, 1);
            assert_eq!(self.saved_query_count(id).await, 1);
        }
    }

    /// Another database opened beside the connection keeps its tabs and
    /// drafts under a name of its own, which goes with the connection.
    #[tokio::test]
    async fn the_tabs_of_its_other_databases_go_with_the_connection() {
        let fixture = fixture().await;
        let (database, other_database) = (
            SessionKey::SavedIn {
                id: fixture.id,
                database: "analytics".to_owned(),
            },
            SessionKey::SavedIn {
                id: fixture.other,
                database: "analytics".to_owned(),
            },
        );
        let names = [&database, &other_database].map(WorkspaceFileName::for_key);
        for (key, name) in [&database, &other_database].into_iter().zip(&names) {
            let draft = DraftId::new();
            fixture
                .drafts
                .write_blocking(&name.draft_scope(), draft, "SELECT 1")
                .expect("a draft");
            fixture
                .workspaces
                .schedule(
                    key,
                    WorkspaceRecord {
                        active_tab: Some(0),
                        tabs: vec![TabRecord::Editor {
                            draft,
                            file: None,
                            database: None,
                            name: None,
                            ordinal: None,
                            untitled: false,
                        }],
                    },
                )
                .expect("scheduled");
            fixture.workspaces.flush(key).await.expect("the saved tabs");
        }
        let workspaces_dir = fixture.paths.workspaces_dir();
        let drafts_dir = |name: &WorkspaceFileName| fixture.drafts.root().join(name.draft_scope().as_str());

        fixture
            .deletion()
            .run(fixture.id, DeletionOptions { delete_history: false })
            .await
            .expect("the delete");

        assert!(!workspaces_dir.join(names[0].file_name()).exists(), "its tabs stayed");
        assert!(!drafts_dir(&names[0]).exists(), "its drafts stayed");
        assert!(
            workspaces_dir.join(names[1].file_name()).exists(),
            "another connection's went"
        );
        assert!(drafts_dir(&names[1]).exists());
    }

    #[tokio::test]
    async fn secret_failure_keeps_entry_and_skips_purge() {
        let fixture = fixture().await;
        fixture.vault.fail_delete_connection(SecretError::Locked);

        let refused = fixture
            .deletion()
            .run(fixture.id, DeletionOptions { delete_history: true })
            .await;

        assert!(
            matches!(refused, Err(DeletionError::Secrets(SecretError::Locked))),
            "{refused:?}"
        );
        assert!(fixture.listed(fixture.id), "the entry went while its secrets stayed");
        assert!(fixture.log.lock().unwrap().is_empty(), "the list was written");
        assert!(fixture.has_password(fixture.id));
        fixture.kept_everything_for(fixture.id).await;
    }

    #[tokio::test]
    async fn order_is_secrets_then_list_then_purge() {
        let fixture = fixture().await;

        fixture
            .deletion()
            .run(fixture.id, DeletionOptions::default())
            .await
            .expect("the delete");

        assert_eq!(
            *fixture.log.lock().unwrap(),
            ["list, secrets deleted: true, tabs still saved: true"],
            "the steps ran out of order"
        );
        assert!(!fixture.tabs(fixture.id).exists(), "the purge did not follow the list");
    }

    #[tokio::test]
    async fn success_forgets_layouts_filters_workspace_and_drafts() {
        let fixture = fixture().await;

        let report = fixture
            .deletion()
            .run(fixture.id, DeletionOptions::default())
            .await
            .expect("the delete");

        assert!(report.is_complete(), "{report:?}");
        assert!(!fixture.listed(fixture.id));
        assert!(!fixture.has_password(fixture.id));
        assert_eq!(
            fixture.layouts.layout(fixture.id, Some("public"), "users"),
            ColumnLayout::default()
        );
        assert!(fixture.filters.filters(fixture.id, Some("public"), "users").is_empty());
        for file in [
            fixture.paths.column_layouts_file(),
            fixture.paths.filter_settings_file(),
            fixture.paths.highlight_rules_file(),
        ] {
            let on_disk = std::fs::read_to_string(&file).expect("the file");
            assert!(
                !on_disk.contains(&fixture.id.to_string()),
                "{} still names the deleted connection once the delete ended",
                file.display()
            );
            assert!(on_disk.contains(&fixture.other.to_string()));
        }
        assert!(
            !fixture.tabs(fixture.id).exists(),
            "the saved tabs outlived the connection"
        );
        assert!(
            !fixture.drafts_of(fixture.id).exists(),
            "the drafts outlived the connection"
        );
        assert_eq!(fixture.saved_query_count(fixture.id).await, 0);
        assert!(fixture.listed(fixture.other));
        assert!(fixture.has_password(fixture.other));
        fixture.kept_everything_for(fixture.other).await;
    }

    #[tokio::test]
    async fn a_failed_table_state_purge_is_reported() {
        let fixture = fixture().await;
        fixture.highlight_rules.flush().await.expect("initial write");
        let path = fixture.paths.highlight_rules_file();
        std::fs::remove_file(&path).expect("remove saved file");
        std::fs::create_dir(&path).expect("block replacement");
        let report = fixture
            .deletion()
            .run(fixture.id, DeletionOptions::default())
            .await
            .expect("deleted entry");
        assert!(!fixture.listed(fixture.id));
        assert!(
            report
                .purge_failures
                .iter()
                .any(|failure| matches!(failure, PurgeFailure::Settings(_)))
        );
        assert!(report.summary("Prod").expect("purge notice").contains("settings"));
    }

    #[tokio::test]
    async fn history_kept_unless_requested() {
        let fixture = fixture().await;

        fixture
            .deletion()
            .run(fixture.id, DeletionOptions::default())
            .await
            .expect("the delete");

        assert_eq!(fixture.history_count(fixture.id).await, 1);
    }

    #[tokio::test]
    async fn history_deleted_when_requested() {
        let fixture = fixture().await;

        let report = fixture
            .deletion()
            .run(fixture.id, DeletionOptions { delete_history: true })
            .await
            .expect("the delete");

        assert!(report.is_complete(), "{report:?}");
        assert_eq!(fixture.history_count(fixture.id).await, 0);
        assert_eq!(fixture.history_count(fixture.other).await, 1);
        let left = fixture
            .history
            .search_page(&HistoryQuery::from_input("users"), HistoryPageRequest::first(10))
            .await
            .expect("search")
            .entries;
        assert!(left.iter().all(|entry| entry.connection_id == fixture.other));
    }

    #[tokio::test]
    async fn without_the_saved_queries_store_only_the_saved_queries_are_left() {
        let fixture = fixture().await;
        let mut deletion = fixture.deletion();
        deletion.saved = None;

        let report = deletion
            .run(fixture.id, DeletionOptions { delete_history: true })
            .await
            .expect("the delete");

        assert!(
            matches!(report.purge_failures.as_slice(), [PurgeFailure::SavedQueries(_)]),
            "{report:?}"
        );
        assert_eq!(fixture.history_count(fixture.id).await, 0);
    }

    #[tokio::test]
    async fn without_the_history_database_only_the_history_is_left_and_only_when_it_was_asked_for() {
        let fixture = fixture().await;
        let mut deletion = fixture.deletion();
        deletion.history = None;

        let kept = deletion
            .run(fixture.id, DeletionOptions::default())
            .await
            .expect("the delete");
        let asked = deletion
            .run(fixture.other, DeletionOptions { delete_history: true })
            .await
            .expect("the delete");

        assert!(kept.is_complete(), "{kept:?}");
        assert_eq!(fixture.saved_query_count(fixture.id).await, 0);
        assert!(
            matches!(asked.purge_failures.as_slice(), [PurgeFailure::History(_)]),
            "{asked:?}"
        );
    }

    #[tokio::test]
    async fn purge_failure_reported_but_entry_removed() {
        let fixture = fixture().await;
        let drafts = fixture.drafts_of(fixture.id);
        std::fs::remove_dir_all(&drafts).expect("clear the drafts");
        // A file where the drafts directory goes cannot be removed as
        // one.
        std::fs::write(&drafts, b"not a directory").expect("seed");
        let mut deletion = fixture.deletion();
        deletion.history = None;
        deletion.saved = None;

        let report = deletion
            .run(fixture.id, DeletionOptions { delete_history: true })
            .await
            .expect("the delete");

        assert!(!fixture.listed(fixture.id), "a failed purge kept the entry");
        assert!(!fixture.has_password(fixture.id));
        assert!(
            report
                .purge_failures
                .iter()
                .any(|failure| matches!(failure, PurgeFailure::Workspace(_))),
            "{report:?}"
        );
        assert!(
            report
                .purge_failures
                .iter()
                .any(|failure| matches!(failure, PurgeFailure::SavedQueries(_))),
            "{report:?}"
        );
        assert!(
            report
                .purge_failures
                .iter()
                .any(|failure| matches!(failure, PurgeFailure::History(_))),
            "{report:?}"
        );
        assert_eq!(
            fixture.layouts.layout(fixture.id, Some("public"), "users"),
            ColumnLayout::default()
        );
        assert!(
            !fixture.tabs(fixture.id).exists(),
            "the saved tabs stayed with the drafts"
        );
    }
}
