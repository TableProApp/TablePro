use std::time::Duration;

use sourceview5::prelude::*;

use super::*;
use crate::test_support::{KeywordQueries, finish_on_main, wait_until};

const WAIT: Duration = Duration::from_secs(15);

fn triggers(offered: &[OfferedSnippet]) -> Vec<&str> {
    offered.iter().map(|snippet| snippet.trigger.as_str()).collect()
}

fn find<'a>(offered: &'a [OfferedSnippet], trigger: &str) -> &'a OfferedSnippet {
    offered
        .iter()
        .find(|snippet| snippet.trigger == trigger)
        .unwrap_or_else(|| panic!("no {trigger} in {:?}", triggers(offered)))
}

struct Followed {
    queries: KeywordQueries,
}

impl Followed {
    fn new() -> Self {
        Self {
            queries: KeywordQueries::new(),
        }
    }

    fn save(&self, name: &str, sql: &str, connection: Option<Uuid>, keyword: &str) {
        self.queries.save(name, sql, connection, keyword);
    }

    fn library(&self) -> &Rc<SnippetLibrary> {
        &self.queries.library
    }

    fn wait_for(&self, connection: Option<Uuid>, grammar: SqlGrammar, trigger: &str) -> Vec<OfferedSnippet> {
        wait_until(WAIT, || {
            triggers(&self.library().offered(connection, grammar)).contains(&trigger)
        })
        .unwrap_or_else(|_| panic!("{trigger} was never offered"));
        self.library().offered(connection, grammar)
    }
}

#[gtk4::test]
fn every_built_in_writes_its_defaults_and_selects_its_first_stop() {
    let library = SnippetLibrary::new();
    for grammar in SqlGrammar::SQL {
        for offered in library.offered(None, grammar) {
            let SnippetOrigin::BuiltIn(text) = offered.origin else {
                panic!("{} is not a built-in", offered.trigger);
            };
            let view = sourceview5::View::new();
            let buffer = view.buffer();
            let snippet = library.snippet(&offered).expect("the built-in parses");
            let stops: HashSet<i32> = (0..snippet.n_chunks())
                .map(|nth| snippet.nth_chunk(nth).focus_position())
                .filter(|position| *position > 0)
                .collect();
            let mut first = None;
            let expected = tablepro_test_support::expand_snippet(text, |default| {
                first.get_or_insert_with(|| default.to_owned());
                None
            })
            .expect("the built-in expands");

            view.push_snippet(&snippet, Some(&mut buffer.start_iter()));

            let written = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            assert_eq!(written, expected, "{grammar:?} {}", offered.trigger);
            assert_eq!(
                stops.len(),
                text.matches("${").count(),
                "{grammar:?} {}",
                offered.trigger
            );
            let selected = buffer
                .selection_bounds()
                .map(|(start, end)| buffer.text(&start, &end, false).to_string());
            assert_eq!(selected, first, "{grammar:?} {}", offered.trigger);
        }
    }
}

#[gtk4::test]
fn with_no_saved_query_the_engines_built_ins_are_offered() {
    let library = SnippetLibrary::new();

    let offered = library.offered(Some(Uuid::new_v4()), SqlGrammar::PostgreSql);

    assert_eq!(triggers(&offered), ["sel", "ins", "upd", "del", "selj", "ctab", "cidx"]);
    assert_eq!(find(&offered, "ins").name.as_deref(), Some("INSERT INTO … VALUES"));
    assert!(library.offered(None, SqlGrammar::Redis).is_empty());
}

#[gtk4::test]
fn a_saved_query_with_a_keyword_is_offered_by_its_keyword_with_its_name_and_first_line() {
    let followed = Followed::new();

    followed.save("Count rows", "\n  SELECT COUNT(*) FROM ${1:t};\n", None, "cnt");

    let offered = followed.wait_for(None, SqlGrammar::Sqlite, "cnt");
    let cnt = find(&offered, "cnt");
    assert_eq!(cnt.name.as_deref(), Some("Count rows"));
    assert_eq!(cnt.description.as_deref(), Some("SELECT COUNT(*) FROM ${1:t};"));
    assert_eq!(
        cnt.origin,
        SnippetOrigin::SavedQuery("\n  SELECT COUNT(*) FROM ${1:t};\n".to_owned())
    );
    assert_eq!(
        followed.library().snippet(cnt),
        None,
        "a saved query has no GtkSourceView text"
    );
}

#[gtk4::test]
fn a_connections_own_and_the_global_keywords_are_offered_and_another_connections_are_not() {
    let followed = Followed::new();
    let (mine, theirs) = (Uuid::new_v4(), Uuid::new_v4());
    followed.save("global", "SELECT 1", None, "glo");
    followed.save("mine", "SELECT 2", Some(mine), "own");
    followed.save("theirs", "SELECT 3", Some(theirs), "other");

    let offered = followed.wait_for(Some(mine), SqlGrammar::PostgreSql, "own");

    assert!(triggers(&offered).contains(&"glo"));
    assert!(!triggers(&offered).contains(&"other"));
    let unconnected = followed.library().offered(None, SqlGrammar::PostgreSql);
    assert!(triggers(&unconnected).contains(&"glo"));
    assert!(!triggers(&unconnected).contains(&"own"));
}

#[gtk4::test]
fn a_global_keyword_is_offered_on_an_engine_without_sql() {
    let followed = Followed::new();

    followed.save("Scan", "SCAN 0 MATCH ${1:*}", None, "scan");

    assert_eq!(
        triggers(&followed.wait_for(Some(Uuid::new_v4()), SqlGrammar::Redis, "scan")),
        ["scan"]
    );
}

#[gtk4::test]
fn a_keyword_replaces_the_built_in_with_its_trigger_in_any_case() {
    let followed = Followed::new();

    followed.save("Mine", "SELECT 1;", None, "SEL");

    let offered = followed.wait_for(None, SqlGrammar::PostgreSql, "SEL");
    assert!(!triggers(&offered).contains(&"sel"), "the built-in is offered too");
    assert!(triggers(&offered).contains(&"ins"));
}

#[gtk4::test]
fn a_keyword_set_while_the_app_runs_is_offered_and_a_cleared_one_goes() {
    let followed = Followed::new();
    followed.save("Count", "SELECT COUNT(*) FROM t", None, "cnt");
    followed.wait_for(None, SqlGrammar::Sqlite, "cnt");
    let store = followed.queries.store.clone();

    let clearing = followed.queries.runtime.tasks().spawn_task(async move {
        let listed = store.with_keywords().await?;
        for query in listed {
            store.set_keyword(query.id, None).await?;
        }
        Ok::<_, tablepro_storage::StorageError>(())
    });
    finish_on_main(WAIT, clearing)
        .expect("the clear finished")
        .expect("the clear ran")
        .expect("the clear");

    wait_until(WAIT, || {
        !triggers(&followed.library().offered(None, SqlGrammar::Sqlite)).contains(&"cnt")
    })
    .expect("the cleared keyword gone");
}
