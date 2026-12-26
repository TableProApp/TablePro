#![cfg(feature = "engines")]
#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_ffi::{
    Core, DatabaseSession, DestructiveChangeTag, DraftColumnInput, FileOpenRequest, HostConfig, HostSecretError,
    HostSecrets, IndexInput, IndexKeyInput, ObjectKindTag, ProfileKindTag, RefusalTag, ResultSet, RunListener,
    RunOutcome, RunSettings, SafeModeTag, SaveBlockerTag, SaveGate, SecretDeletionTag, SecretItemTag, SecretKindTag,
    SyntaxProblemTag, TableDraftInput, TableName, TableSaveOutcome,
};

struct NoSecrets;

impl HostSecrets for NoSecrets {
    fn load(&self, _: String, _: SecretKindTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store(&self, _: String, _: SecretKindTag, _: SecretString, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn relabel(&self, _: String, _: SecretKindTag, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete(&self, _: String, _: SecretKindTag) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_connection(&self, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_profile(&self, _: String, _: ProfileKindTag) -> Result<SecretDeletionTag, HostSecretError> {
        Ok(SecretDeletionTag::Deleted)
    }

    fn load_item(&self, _: SecretItemTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store_item(&self, _: SecretItemTag, _: SecretString) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_item(&self, _: SecretItemTag) -> Result<(), HostSecretError> {
        Ok(())
    }
}

struct Quiet;

impl RunListener for Quiet {
    fn events_pending(&self) {}
}

fn table(name: &str) -> TableName {
    TableName {
        schema: None,
        name: name.to_owned(),
    }
}

async fn run(session: &DatabaseSession, sql: &str) -> Option<Arc<ResultSet>> {
    let editor = session.open_editor(None, None).await.unwrap();
    let run = editor.run(sql.to_owned(), RunSettings::default(), Box::new(Quiet));
    let outcome = run.outcome().await.unwrap();
    assert!(matches!(outcome, RunOutcome::Completed { .. }), "{outcome:?}");
    let set = run.result_set(0);
    editor.close().await.unwrap();
    set
}

async fn open(dir: &Path) -> (Arc<Core>, Arc<DatabaseSession>) {
    let core = Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: None,
        },
        Box::new(NoSecrets),
    )
    .unwrap();
    let request = FileOpenRequest {
        path: dir.join("app.sqlite").display().to_string(),
        driver_id: None,
        read_only: false,
        create: true,
        key: None,
    };
    let session = core.open_file(request, None).await.unwrap();
    (core, session)
}

fn column(name: &str, type_text: &str, primary_key: bool, nullable: bool) -> DraftColumnInput {
    DraftColumnInput {
        original_name: None,
        name: name.to_owned(),
        type_text: type_text.to_owned(),
        nullable,
        primary_key,
        auto_increment: false,
        default_text: String::new(),
        comment: None,
        character_set: None,
        collation: None,
    }
}

async fn column_names(session: &DatabaseSession, name: &str) -> Vec<String> {
    session
        .table_structure(table(name), ObjectKindTag::Table, None)
        .await
        .unwrap()
        .columns
        .into_iter()
        .map(|column| column.name)
        .collect()
}

#[tokio::test]
async fn a_new_table_is_created_through_the_designer() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let designer = session.open_table_designer(None, None, None).await.unwrap();
    let draft = TableDraftInput {
        schema: None,
        name: "gadgets".to_owned(),
        columns: vec![
            column("id", "INTEGER", true, false),
            column("label", "TEXT", false, true),
        ],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        options: None,
    };

    let plan = designer.plan(draft).unwrap();
    let outcome = designer.run(plan.plan_id, true, None).await.unwrap();

    assert!(plan.blocked.is_none());
    assert_eq!(plan.gate, SaveGate::Run);
    assert_eq!(plan.saved_table_name.as_deref(), Some("gadgets"));
    assert!(
        plan.statements[0].to_uppercase().contains("CREATE TABLE"),
        "{:?}",
        plan.statements
    );
    assert_eq!(outcome, TableSaveOutcome::Done);
    assert_eq!(column_names(&session, "gadgets").await, ["id", "label"]);
}

#[tokio::test]
async fn a_column_added_in_the_designer_lands_on_the_table() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(
        &session,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT NOT NULL)",
    )
    .await;
    let designer = session
        .open_table_designer(Some(table("people")), None, None)
        .await
        .unwrap();

    let mut draft = designer.starting_draft().unwrap();
    assert_eq!(
        draft
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect::<Vec<_>>(),
        ["id", "name"]
    );
    draft.columns.push(column("age", "INTEGER", false, true));
    let plan = designer.plan(draft).unwrap();
    let outcome = designer.run(plan.plan_id, true, None).await.unwrap();

    assert_eq!(plan.operations, 1);
    assert_eq!(outcome, TableSaveOutcome::Done);
    assert_eq!(column_names(&session, "people").await, ["id", "name", "age"]);
}

#[tokio::test]
async fn a_plan_runs_once_and_a_stale_id_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(&session, "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT)").await;
    let designer = session
        .open_table_designer(Some(table("notes")), None, None)
        .await
        .unwrap();

    let mut draft = designer.starting_draft().unwrap();
    draft.columns.push(column("tag", "TEXT", false, true));
    let plan = designer.plan(draft).unwrap();
    let first = designer.run(plan.plan_id, true, None).await.unwrap();
    let again = designer.run(plan.plan_id, true, None).await.unwrap_err();
    let stale = designer
        .run(plan.plan_id.wrapping_sub(1), true, None)
        .await
        .unwrap_err();

    assert_eq!(first, TableSaveOutcome::Done);
    assert_eq!(again.code(), "designer.already_run");
    assert_eq!(stale.code(), "designer.not_planned");
}

#[tokio::test]
async fn a_default_the_parser_refuses_holds_the_save() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let designer = session.open_table_designer(None, None, None).await.unwrap();
    let mut note = column("note", "TEXT", false, true);
    note.default_text = "1 +".to_owned();
    let draft = TableDraftInput {
        schema: None,
        name: "loose".to_owned(),
        columns: vec![column("id", "INTEGER", true, false), note],
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        options: None,
    };

    let plan = designer.plan(draft).unwrap();
    let refused = designer.run(plan.plan_id, true, None).await.unwrap_err();

    assert!(
        matches!(plan.blocked, Some(SaveBlockerTag::UnparsedDefault { ref column }) if column == "note"),
        "{:?}",
        plan.blocked
    );
    assert_eq!(refused.code(), "designer.unparsed_default");
}

#[tokio::test]
async fn a_safe_mode_saved_after_the_plan_refuses_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(&session, "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT)").await;
    let designer = session
        .open_table_designer(Some(table("items")), None, None)
        .await
        .unwrap();

    let mut draft = designer.starting_draft().unwrap();
    draft.columns.push(column("qty", "INTEGER", false, true));
    let plan = designer.plan(draft).unwrap();
    assert!(session.set_safe_mode(SafeModeTag::Alert));
    let refused = designer.run(plan.plan_id, true, None).await.unwrap_err();

    assert_eq!(plan.gate, SaveGate::Run);
    assert_eq!(refused.code(), "designer.safe_mode_changed");
    assert_eq!(column_names(&session, "items").await, ["id", "name"]);
}

fn draft_of(name: &str, columns: Vec<DraftColumnInput>) -> TableDraftInput {
    TableDraftInput {
        schema: None,
        name: name.to_owned(),
        columns,
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        options: None,
    }
}

#[tokio::test]
async fn a_table_read_back_unchanged_has_nothing_to_save() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(
        &session,
        "CREATE TABLE tags (id INTEGER PRIMARY KEY, label TEXT DEFAULT 'none', made TEXT DEFAULT CURRENT_TIMESTAMP)",
    )
    .await;
    let designer = session
        .open_table_designer(Some(table("tags")), None, None)
        .await
        .unwrap();

    let plan = designer.plan(designer.starting_draft().unwrap()).unwrap();
    let refused = designer.run(plan.plan_id, true, None).await.unwrap_err();

    assert!(!plan.has_changes, "the loaded defaults read back as they were");
    assert_eq!(plan.operations, 0);
    assert!(plan.statements.is_empty(), "{:?}", plan.statements);
    assert_eq!(refused.code(), "designer.nothing_to_save");
}

#[tokio::test]
async fn a_draft_the_engine_cannot_write_is_a_blocked_preview_not_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(&session, "CREATE TABLE crates (id INTEGER PRIMARY KEY, label TEXT)").await;
    let designer = session
        .open_table_designer(Some(table("crates")), None, None)
        .await
        .unwrap();

    let mut draft = designer.starting_draft().unwrap();
    draft.columns[1].name = String::new();
    let plan = designer.plan(draft).unwrap();
    let refused = designer.run(plan.plan_id, true, None).await.unwrap_err();

    assert_eq!(
        plan.blocked,
        Some(SaveBlockerTag::Draft {
            code: "draft.empty_column_name".to_owned(),
            subject: None,
            used_by: Vec::new(),
        })
    );
    assert!(plan.statements.is_empty());
    assert_eq!(refused.code(), "draft.empty_column_name");
}

#[tokio::test]
async fn a_duplicate_column_names_the_column_it_repeats() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let designer = session.open_table_designer(None, None, None).await.unwrap();
    let draft = draft_of(
        "twice",
        vec![column("id", "INTEGER", true, false), column("id", "TEXT", false, true)],
    );

    let plan = designer.plan(draft).unwrap();

    assert_eq!(
        plan.blocked,
        Some(SaveBlockerTag::Draft {
            code: "draft.duplicate_column_name".to_owned(),
            subject: Some("id".to_owned()),
            used_by: Vec::new(),
        })
    );
}

#[tokio::test]
async fn dropping_a_column_asks_first_and_names_what_it_loses() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(
        &session,
        "CREATE TABLE boxes (id INTEGER PRIMARY KEY, label TEXT, size INTEGER)",
    )
    .await;
    let designer = session
        .open_table_designer(Some(table("boxes")), None, None)
        .await
        .unwrap();

    let mut draft = designer.starting_draft().unwrap();
    draft.columns.retain(|column| column.name != "size");
    let plan = designer.plan(draft).unwrap();
    let unanswered = designer.run(plan.plan_id, false, None).await.unwrap_err();
    let outcome = designer.run(plan.plan_id, true, None).await.unwrap();

    assert_eq!(plan.gate, SaveGate::Confirm);
    assert!(
        plan.destructive
            .iter()
            .any(|change| matches!(change, DestructiveChangeTag::DropColumn { column } if column == "size")),
        "{:?}",
        plan.destructive
    );
    assert_eq!(unanswered.code(), "designer.not_confirmed");
    assert_eq!(outcome, TableSaveOutcome::Done);
    assert_eq!(column_names(&session, "boxes").await, ["id", "label"]);
}

#[tokio::test]
async fn the_abilities_follow_the_engine_and_each_typed_value() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(&session, "CREATE TABLE shelves (id INTEGER PRIMARY KEY, label TEXT)").await;
    let designer = session
        .open_table_designer(Some(table("shelves")), None, None)
        .await
        .unwrap();

    let mut draft = designer.starting_draft().unwrap();
    let mut loose = column("width", "INTEGER((", false, true);
    loose.default_text = "1 +".to_owned();
    draft.columns.push(loose);
    let abilities = designer.abilities(draft).unwrap();

    assert!(!abilities.new_table);
    assert_eq!(abilities.columns.len(), 3);
    assert_eq!(abilities.columns[2].type_problem, Some(SyntaxProblemTag::Invalid));
    assert_eq!(abilities.columns[2].default_problem, Some(SyntaxProblemTag::Invalid));
    assert_eq!(
        abilities.columns[1].type_problem, None,
        "the catalogue's own type is never parsed again"
    );
    assert!(abilities.columns[1].takes_character_set);
    assert!(!abilities.columns[0].takes_character_set);
    assert!(!abilities.column_comments, "SQLite keeps no column comment");
    assert_eq!(abilities.columns[1].alter_comment, Some(RefusalTag::EngineUnsupported));
    assert!(!abilities.table_options);
    assert_eq!(abilities.next_auto_increment_maximum, None);
    assert!(!abilities.type_suggestions.is_empty());
    assert_eq!(
        abilities.update_actions, abilities.referential_actions,
        "SQLite takes the same actions on both"
    );
}

#[tokio::test]
async fn a_new_table_takes_every_change_to_its_draft() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let designer = session.open_table_designer(None, None, None).await.unwrap();

    let abilities = designer
        .abilities(draft_of("fresh", vec![column("id", "INTEGER", true, false)]))
        .unwrap();

    assert!(abilities.new_table);
    assert!(abilities.add_column);
    assert!(abilities.add_foreign_key);
    assert_eq!(abilities.columns[0].drop, None);
    assert_eq!(abilities.columns[0].rename, None);
    assert_eq!(abilities.foreign_key_removal, None);
    assert!(!abilities.default_column_type.is_empty());
}

#[tokio::test]
async fn an_engine_without_character_sets_refuses_the_read() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let designer = session.open_table_designer(None, None, None).await.unwrap();

    let refused = designer.character_sets(None).await.unwrap_err();

    assert_ne!(refused.code(), "cancelled");
}

#[tokio::test]
async fn an_index_kept_as_read_is_no_change_and_survives_an_unrelated_edit() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(
        &session,
        "CREATE TABLE shelves (id INTEGER PRIMARY KEY, label TEXT, width INTEGER)",
    )
    .await;
    run(
        &session,
        "CREATE INDEX by_label ON shelves (label DESC) WHERE width > 0",
    )
    .await;
    let designer = session
        .open_table_designer(Some(table("shelves")), None, None)
        .await
        .unwrap();

    let untouched = designer.plan(designer.starting_draft().unwrap()).unwrap();
    let mut draft = designer.starting_draft().unwrap();
    draft.columns.push(column("depth", "INTEGER", false, true));
    let added = designer.plan(draft).unwrap();

    assert!(!untouched.has_changes, "{:?}", untouched.statements);
    assert_eq!(added.operations, 1, "{:?}", added.statements);
    assert!(
        added.statements.iter().all(|sql| !sql.contains("by_label")),
        "{:?}",
        added.statements
    );
}

/// The record says neither that the key has no name nor when it is
/// checked, and a key taken for another one rebuilds the table.
#[tokio::test]
async fn a_foreign_key_kept_as_read_is_no_change() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(&session, "CREATE TABLE rooms (id INTEGER PRIMARY KEY)").await;
    run(
        &session,
        "CREATE TABLE beds (id INTEGER PRIMARY KEY, room_id INTEGER REFERENCES rooms (id) DEFERRABLE INITIALLY DEFERRED)",
    )
    .await;
    let designer = session
        .open_table_designer(Some(table("beds")), None, None)
        .await
        .unwrap();

    let untouched = designer.plan(designer.starting_draft().unwrap()).unwrap();

    assert!(!untouched.has_changes, "{:?}", untouched.statements);
}

#[tokio::test]
async fn an_index_expression_or_predicate_with_a_statement_after_it_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    run(&session, "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)").await;
    run(&session, "CREATE TABLE victim (id INTEGER PRIMARY KEY)").await;
    let designer = session
        .open_table_designer(Some(table("people")), None, None)
        .await
        .unwrap();
    let indexed = |keys: Vec<IndexKeyInput>, predicate: Option<&str>| {
        let mut draft = designer.starting_draft().unwrap();
        draft.indexes.push(IndexInput {
            name: "by_name".to_owned(),
            keys,
            unique: false,
            primary: false,
            predicate: predicate.map(str::to_owned),
        });
        draft
    };
    let by_id = || {
        vec![IndexKeyInput::Column {
            name: "id".to_owned(),
            descending: false,
        }]
    };

    let predicate = designer
        .plan(indexed(by_id(), Some("1=1; DROP TABLE victim; --")))
        .unwrap();
    let refused = designer.run(predicate.plan_id, true, None).await.unwrap_err();
    let key = designer
        .plan(indexed(
            vec![IndexKeyInput::Expression {
                sql: "id)); DROP TABLE victim; --".to_owned(),
                descending: false,
            }],
            None,
        ))
        .unwrap();

    for plan in [&predicate, &key] {
        assert!(
            matches!(&plan.blocked, Some(SaveBlockerTag::InvalidIndexExpression { index, .. }) if index == "by_name"),
            "{:?}",
            plan.blocked
        );
        assert!(plan.statements.is_empty(), "{:?}", plan.statements);
    }
    assert_eq!(refused.code(), "designer.blocked");
    assert_eq!(
        designer
            .expression_problem("1=1; DROP TABLE victim".to_owned())
            .unwrap(),
        Some(SyntaxProblemTag::Invalid)
    );
    assert_eq!(
        designer.expression_problem("name IS NOT NULL".to_owned()).unwrap(),
        None
    );
    assert_eq!(column_names(&session, "victim").await, ["id"]);
}
