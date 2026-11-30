use std::path::PathBuf;
use std::time::Duration;

use tablepro_storage::saved_queries::SavedQuery;
use tablepro_storage::{SavedQueryDatabase, StoragePaths};
use uuid::Uuid;

use super::*;
use crate::test_support::{MemorySettings, finish_on_main, test_runtime, write_text_file};

const WAIT: Duration = Duration::from_secs(15);

fn snippet_file(snippets: &[(&str, Option<&str>, &str, &str)]) -> String {
    let body: String = snippets
        .iter()
        .map(|(trigger, name, languages, text)| {
            let name = name.map(|name| format!(" _name=\"{name}\"")).unwrap_or_default();
            format!(
                "  <snippet trigger=\"{trigger}\"{name}>\n    <text languages=\"{languages}\"><![CDATA[{text}]]></text>\n  </snippet>\n"
            )
        })
        .collect();
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<snippets _group=\"Mine\">\n{body}</snippets>\n")
}

fn snippet(language: &str, trigger: &str, text: &str) -> FolderSnippet {
    FolderSnippet {
        language: language.to_owned(),
        trigger: trigger.to_owned(),
        name: None,
        chunks: vec![GtkChunk {
            spec: text.to_owned(),
            focus: -1,
        }],
    }
}

fn plan_of(queries: &[ImportedQuery]) -> Vec<(&str, &str, Option<&str>)> {
    queries
        .iter()
        .map(|query| {
            (
                query.query.name.as_str(),
                query.query.query.as_str(),
                query.keyword.as_deref(),
            )
        })
        .collect()
}

struct Install {
    folder: PathBuf,
    store: SavedQueries,
    settings: MemorySettings,
    runtime: crate::runtime::AppRuntime,
    _root: tempfile::TempDir,
}

impl Install {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("a temporary folder");
        let paths = StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro");
        let runtime = test_runtime();
        let opening = runtime
            .tasks()
            .spawn_task(async move { SavedQueryDatabase::open(&paths).await.map(|db| db.saved_queries()) });
        let store = finish_on_main(WAIT, opening)
            .expect("the open finished")
            .expect("the open ran")
            .expect("the store opens");
        let folder = root.path().join("data").join("tablepro").join("snippets");
        std::fs::create_dir_all(&folder).expect("the snippets folder");
        Self {
            folder,
            store,
            settings: MemorySettings::new(),
            runtime,
            _root: root,
        }
    }

    fn write(&self, file: &str, snippets: &[(&str, Option<&str>, &str, &str)]) {
        write_text_file(&self.folder.join(file), &snippet_file(snippets));
    }

    fn move_once(&self) {
        let (folder, store, tasks, settings) = (
            self.folder.clone(),
            self.store.clone(),
            self.runtime.tasks(),
            self.settings.get().clone(),
        );
        finish_on_main(WAIT, async move { move_once(&folder, store, &tasks, &settings).await }).expect("the move ran");
    }

    fn saved(&self) -> Vec<SavedQuery> {
        let store = self.store.clone();
        let listing = self.runtime.tasks().spawn_task(async move { store.list(None).await });
        finish_on_main(WAIT, listing)
            .expect("the list finished")
            .expect("the list ran")
            .expect("the list")
    }

    fn keyword_of(&self, name: &str) -> Option<String> {
        self.saved()
            .into_iter()
            .find(|query| query.name == name)
            .unwrap_or_else(|| panic!("no saved query {name}"))
            .keyword
    }
}

#[gtk4::test]
fn the_folder_is_read_one_snippet_per_language_with_the_first_of_a_trigger_kept() {
    let install = Install::new();
    install.write(
        "a.snippets",
        &[
            (
                "cnt",
                Some("Count rows"),
                "postgres;mysql",
                "SELECT COUNT(*) FROM ${1:t};$0",
            ),
            ("vac", None, "postgres", "VACUUM ${1:t};"),
            ("vac", Some("Later"), "postgres", "VACUUM FULL;"),
        ],
    );

    let mut read = read_folder(&install.folder);
    read.sort_by(|left, right| (&left.trigger, &left.language).cmp(&(&right.trigger, &right.language)));

    let found: Vec<(&str, &str, Option<&str>)> = read
        .iter()
        .map(|snippet| {
            (
                snippet.trigger.as_str(),
                snippet.language.as_str(),
                snippet.name.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("cnt", "mysql", Some("Count rows")),
            ("cnt", "postgres", Some("Count rows")),
            ("vac", "postgres", None)
        ]
    );
    assert_eq!(keyword_text(&read[2].chunks), "VACUUM ${1:t};");
}

#[gtk4::test]
fn a_missing_folder_reads_as_no_snippets() {
    assert!(read_folder(std::path::Path::new("/nonexistent/tablepro-test/snippets")).is_empty());
}

#[test]
fn the_sql_snippet_of_a_trigger_comes_first_and_a_shared_text_is_one_query() {
    let planned = planned(vec![
        snippet("postgres", "cnt", "SELECT count(*) FROM pg_class"),
        snippet("mysql", "cnt", "SELECT 1"),
        snippet("sql", "cnt", "SELECT 1"),
        snippet("duckdb", "agg", "SUMMARIZE t"),
    ]);

    assert_eq!(
        plan_of(&planned),
        [
            ("agg", "SUMMARIZE t", Some("agg")),
            ("cnt", "SELECT 1", Some("cnt")),
            ("cnt", "SELECT count(*) FROM pg_class", Some("cnt"))
        ]
    );
}

#[test]
fn a_snippets_name_names_its_query() {
    let mut named = snippet("sql", "cnt", "SELECT 1");
    named.name = Some("Count rows".to_owned());

    assert_eq!(
        plan_of(&planned(vec![named])),
        [("Count rows", "SELECT 1", Some("cnt"))]
    );
}

#[gtk4::test]
fn each_snippet_becomes_a_saved_query_with_no_connection_keyed_by_its_trigger() {
    let install = Install::new();
    install.write(
        "mine.snippets",
        &[
            (
                "cnt",
                Some("Count rows"),
                "sql",
                "SELECT COUNT(*) FROM ${1:t} WHERE $1.id > 0;$0",
            ),
            ("vac", None, "postgres", "VACUUM ${1:t};"),
            ("cnt", Some("Count rows"), "postgres", "SELECT reltuples FROM pg_class;"),
        ],
    );

    install.move_once();

    let saved = install.saved();
    let moved: Vec<(&str, &str, Option<&str>, Option<Uuid>)> = saved
        .iter()
        .map(|query| {
            (
                query.name.as_str(),
                query.query.as_str(),
                query.keyword.as_deref(),
                query.connection_id,
            )
        })
        .collect();
    assert_eq!(
        moved,
        [
            (
                "Count rows",
                "SELECT COUNT(*) FROM ${1:t} WHERE ${1}.id > 0;${0}",
                Some("cnt"),
                None
            ),
            ("Count rows (2)", "SELECT reltuples FROM pg_class;", None, None),
            ("vac", "VACUUM ${1:t};", Some("vac"), None)
        ]
    );
    assert!(install.settings.get().snippets_moved());
    assert!(install.folder.join("mine.snippets").is_file(), "the file was removed");
}

#[gtk4::test]
fn a_trigger_another_query_holds_or_that_is_an_sql_word_moves_without_a_keyword() {
    let install = Install::new();
    let store = install.store.clone();
    let holding = install.runtime.tasks().spawn_task(async move {
        let id = store
            .save(NewSavedQuery {
                name: "theirs".to_owned(),
                query: "SELECT 0".to_owned(),
                connection_id: Some(Uuid::new_v4()),
                connection_name: "db".to_owned(),
            })
            .await?
            .id;
        store.set_keyword(id, Some("cnt")).await
    });
    finish_on_main(WAIT, holding)
        .expect("the save finished")
        .expect("the save ran")
        .expect("the save");
    install.write(
        "mine.snippets",
        &[
            ("cnt", Some("Count"), "sql", "SELECT COUNT(*) FROM t"),
            ("select", Some("Select"), "sql", "SELECT * FROM t"),
            ("two words", Some("Spaced"), "sql", "SELECT 2"),
        ],
    );

    install.move_once();

    assert_eq!(install.keyword_of("Count"), None);
    assert_eq!(install.keyword_of("Select"), None);
    assert_eq!(install.keyword_of("Spaced"), None);
    assert_eq!(install.keyword_of("theirs").as_deref(), Some("cnt"));
}

#[gtk4::test]
fn the_move_runs_once() {
    let install = Install::new();
    install.write("mine.snippets", &[("cnt", None, "sql", "SELECT 1")]);
    install.move_once();
    install.write("more.snippets", &[("vac", None, "sql", "VACUUM;")]);

    install.move_once();

    let names: Vec<String> = install.saved().into_iter().map(|query| query.name).collect();
    assert_eq!(names, ["cnt"]);
}

#[gtk4::test]
fn a_move_cut_short_and_run_again_writes_no_query_twice() {
    let install = Install::new();
    install.write("mine.snippets", &[("cnt", None, "sql", "SELECT 1")]);
    install.move_once();
    install
        .settings
        .get()
        .set_snippets_moved(false)
        .expect("forget the move");

    install.move_once();

    assert_eq!(install.saved().len(), 1);
}

#[gtk4::test]
fn an_empty_folder_is_recorded_as_moved() {
    let install = Install::new();

    install.move_once();

    assert!(install.settings.get().snippets_moved());
    assert!(install.saved().is_empty());
}
