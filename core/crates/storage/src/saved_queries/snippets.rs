// What an editor's completion offers to expand: the saved queries' keywords and the grammar's built-in snippets, both
// in the snippet syntax of `tablepro_core::sql_syntax::keyword_snippet` (core ADR 0129).

use std::collections::HashSet;

use tablepro_core::sql_syntax::{SqlGrammar, builtin_snippets};
use uuid::Uuid;

use super::{SavedQuery, expanding_in};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedSnippet {
    pub trigger: String,
    pub name: Option<String>,
    // A saved query's first line.
    pub description: Option<String>,
    pub origin: SnippetOrigin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnippetOrigin {
    BuiltIn(&'static str),
    SavedQuery(String),
}

impl OfferedSnippet {
    pub fn text(&self) -> &str {
        match &self.origin {
            SnippetOrigin::BuiltIn(text) => text,
            SnippetOrigin::SavedQuery(query) => query,
        }
    }
}

// The keywords `connection` shows, in `expanding_in`'s order, then the built-ins whose trigger no keyword takes, in any
// case.
pub fn offered_snippets(queries: &[SavedQuery], connection: Option<Uuid>, grammar: SqlGrammar) -> Vec<OfferedSnippet> {
    let mut offered = Vec::new();
    let mut triggers: HashSet<String> = HashSet::new();
    for query in expanding_in(queries, connection) {
        let Some(keyword) = &query.keyword else {
            continue;
        };
        triggers.insert(keyword.to_lowercase());
        let summary = query.summary();
        offered.push(OfferedSnippet {
            trigger: keyword.clone(),
            name: Some(query.name.clone()),
            description: (!summary.is_empty()).then(|| summary.to_owned()),
            origin: SnippetOrigin::SavedQuery(query.query.clone()),
        });
    }
    for builtin in builtin_snippets(grammar) {
        if triggers.insert(builtin.trigger.to_lowercase()) {
            offered.push(OfferedSnippet {
                trigger: builtin.trigger.to_owned(),
                name: Some(builtin.name.to_owned()),
                description: None,
                origin: SnippetOrigin::BuiltIn(builtin.text),
            });
        }
    }
    offered
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;

    fn query(name: &str, sql: &str, connection: Option<Uuid>, keyword: &str, created_secs: u64) -> SavedQuery {
        SavedQuery {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            query: sql.to_owned(),
            connection_id: connection,
            connection_name: "local".to_owned(),
            keyword: Some(keyword.to_owned()),
            folder_id: None,
            order: 0,
            created_at: SystemTime::UNIX_EPOCH + Duration::from_secs(created_secs),
            updated_at: SystemTime::UNIX_EPOCH,
        }
    }

    fn triggers(offered: &[OfferedSnippet]) -> Vec<&str> {
        offered.iter().map(|snippet| snippet.trigger.as_str()).collect()
    }

    #[test]
    fn with_no_keyword_the_engines_built_ins_are_offered_by_their_shape() {
        let offered = offered_snippets(&[], Some(Uuid::new_v4()), SqlGrammar::PostgreSql);

        assert_eq!(triggers(&offered), ["sel", "ins", "upd", "del", "selj", "ctab", "cidx"]);
        let insert = offered
            .iter()
            .find(|snippet| snippet.trigger == "ins")
            .expect("an INSERT");
        assert_eq!(insert.name.as_deref(), Some("INSERT INTO … VALUES"));
        assert_eq!(insert.description, None);
        assert!(
            insert.text().starts_with("INSERT INTO ${1:table_name}"),
            "{}",
            insert.text()
        );
        assert!(offered_snippets(&[], None, SqlGrammar::Redis).is_empty());
    }

    #[test]
    fn a_keyword_comes_first_with_its_name_and_first_line_and_its_text_as_saved() {
        let queries = [query(
            "Count rows",
            "\n  SELECT COUNT(*) FROM ${1:t};\n",
            None,
            "cnt",
            1,
        )];

        let offered = offered_snippets(&queries, None, SqlGrammar::Sqlite);

        let first = offered.first().expect("an offer");
        assert_eq!(first.trigger, "cnt");
        assert_eq!(first.name.as_deref(), Some("Count rows"));
        assert_eq!(first.description.as_deref(), Some("SELECT COUNT(*) FROM ${1:t};"));
        assert_eq!(first.text(), "\n  SELECT COUNT(*) FROM ${1:t};\n");
    }

    #[test]
    fn a_connections_own_and_the_global_keywords_are_offered_and_another_connections_are_not() {
        let (mine, theirs) = (Uuid::new_v4(), Uuid::new_v4());
        let queries = [
            query("global", "SELECT 1", None, "glo", 1),
            query("mine", "SELECT 2", Some(mine), "own", 2),
            query("theirs", "SELECT 3", Some(theirs), "other", 3),
        ];

        let offered = offered_snippets(&queries, Some(mine), SqlGrammar::PostgreSql);
        let unconnected = offered_snippets(&queries, None, SqlGrammar::PostgreSql);

        assert_eq!(triggers(&offered)[..2], ["own", "glo"]);
        assert!(!triggers(&offered).contains(&"other"));
        assert!(triggers(&unconnected).contains(&"glo"));
        assert!(!triggers(&unconnected).contains(&"own"));
    }

    #[test]
    fn a_keyword_replaces_the_built_in_with_its_trigger_in_any_case() {
        let queries = [query("Mine", "SELECT 1;", None, "SEL", 1)];

        let offered = offered_snippets(&queries, None, SqlGrammar::PostgreSql);

        assert!(triggers(&offered).contains(&"SEL"));
        assert!(!triggers(&offered).contains(&"sel"), "the built-in is offered too");
        assert!(triggers(&offered).contains(&"ins"));
    }

    #[test]
    fn an_engine_without_sql_is_offered_the_keywords_alone() {
        let queries = [query("Scan", "SCAN 0 MATCH ${1:*}", None, "scan", 1)];

        assert_eq!(
            triggers(&offered_snippets(&queries, Some(Uuid::new_v4()), SqlGrammar::Redis)),
            ["scan"]
        );
    }
}
