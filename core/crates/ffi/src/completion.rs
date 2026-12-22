use std::collections::HashSet;
use std::sync::Arc;

use tablepro_core::dialect::{DatabaseLayout, SqlDialect};
use tablepro_core::meta::{ObjectInfo, ObjectKind, TableRef};
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::completion::{
    CatalogAnswer, CatalogHome, CompletionScope, Ranked, Ranking, analyze, casefold, matched_runs, starts_number,
    word_start,
};
use tablepro_core::sql_syntax::format::{format_selection, format_with_caret};
use tablepro_core::sql_syntax::script::LexicalSettings;
use tablepro_storage::saved_queries::OfferedSnippet;

use crate::catalog::TableName;
use crate::statement_at::byte_at_unit;
use crate::syntax::{SqlGrammarTag, Utf16Offsets};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CompletionKindTag {
    Keyword,
    Schema,
    Table,
    View,
    MaterializedView,
    Column,
    Function,
    // A saved query's keyword or a built-in statement; its insert text is in the snippet syntax `read_snippet` reads.
    Snippet,
}

// UTF-16 units of the label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MatchedSpan {
    pub start: u32,
    pub length: u32,
}

// Label and insert text are cased for the word ranked: a keyword follows the case the user types keywords in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    pub kind: CompletionKindTag,
    pub data_type: Option<String>,
    pub table: Option<TableName>,
    pub matched: Vec<MatchedSpan>,
    // A snippet's: the saved query's name, or the shape of the built-in's statement.
    pub snippet_name: Option<String>,
}

// `total` counts every match; `items` holds the closest of them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CompletionPage {
    pub total: u32,
    pub items: Vec<CompletionItem>,
}

// The caret counts UTF-16 units.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormattedSql {
    pub text: String,
    pub caret: u32,
}

// What one completion offers, ranked again for each word typed without reading the catalog again.
#[derive(Debug, uniffi::Object)]
pub struct CompletionList {
    candidates: Arc<[Candidate]>,
    word_start: u32,
    word: String,
}

#[uniffi::export]
impl CompletionList {
    // In UTF-16 units of the text the completion was asked for.
    pub fn word_start(&self) -> u32 {
        self.word_start
    }

    pub fn word(&self) -> String {
        self.word.clone()
    }

    // The closest `limit` matches for `word`, and how many matched in all.
    pub fn rank(&self, word: String, limit: u32) -> CompletionPage {
        let ranking = Ranking::new(self.candidates.clone(), &casefold(&word));
        let items = ranking
            .ranked()
            .iter()
            .take(usize::try_from(limit).unwrap_or(usize::MAX))
            .filter_map(|&at| self.candidates.get(usize::try_from(at).ok()?))
            .map(|candidate| candidate.item(&word, ranking.needle()))
            .collect();
        CompletionPage {
            total: u32::try_from(ranking.ranked().len()).unwrap_or(u32::MAX),
            items,
        }
    }
}

// The editor's own proposal; Linux keeps its own until it moves onto these.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ProposalKind {
    Keyword,
    DataType { keep_case: bool },
    Schema,
    Table,
    View,
    MaterializedView,
    Column { data_type: String, table: TableRef },
    Function,
    Snippet { name: Option<String> },
}

impl ProposalKind {
    // A sequence, a trigger or a key is never named on its own in a statement.
    fn for_object(kind: ObjectKind) -> Option<Self> {
        match kind {
            ObjectKind::Table | ObjectKind::PartitionedTable | ObjectKind::ForeignTable | ObjectKind::Dictionary => {
                Some(Self::Table)
            }
            ObjectKind::View => Some(Self::View),
            ObjectKind::MaterializedView => Some(Self::MaterializedView),
            ObjectKind::Function | ObjectKind::Procedure => Some(Self::Function),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Candidate {
    kind: ProposalKind,
    label: String,
    insert_text: String,
}

impl Ranked for Candidate {
    fn label(&self) -> &str {
        &self.label
    }

    fn kind_rank(&self) -> u8 {
        match self.kind {
            ProposalKind::Column { .. } => 0,
            ProposalKind::Table | ProposalKind::View | ProposalKind::MaterializedView => 1,
            ProposalKind::Schema => 2,
            ProposalKind::Function => 3,
            ProposalKind::Snippet { .. } => 4,
            ProposalKind::Keyword | ProposalKind::DataType { .. } => 5,
        }
    }

    fn leads(&self) -> bool {
        matches!(self.kind, ProposalKind::DataType { .. })
    }
}

impl Candidate {
    fn new(kind: ProposalKind, label: &str, insert_text: String) -> Self {
        Self {
            kind,
            label: label.to_owned(),
            insert_text,
        }
    }

    fn keyword(keyword: &str) -> Self {
        Self::new(ProposalKind::Keyword, keyword, keyword.to_owned())
    }

    fn data_type(data_type: &str, keep_case: bool) -> Self {
        Self::new(ProposalKind::DataType { keep_case }, data_type, data_type.to_owned())
    }

    fn snippet(snippet: OfferedSnippet) -> Self {
        let insert_text = snippet.text().to_owned();
        Self {
            kind: ProposalKind::Snippet { name: snippet.name },
            label: snippet.trigger,
            insert_text,
        }
    }

    // A keyword goes in lower case once the word typed is all lower case, and as listed otherwise; a name keeps the
    // case the catalog has.
    fn cased(&self, text: &str, word: &str) -> String {
        let lowercase = word.chars().any(char::is_lowercase) && !word.chars().any(char::is_uppercase);
        if matches!(
            self.kind,
            ProposalKind::Keyword | ProposalKind::DataType { keep_case: false }
        ) && lowercase
        {
            text.to_lowercase()
        } else {
            text.to_owned()
        }
    }

    fn item(&self, word: &str, needle: &str) -> CompletionItem {
        let label = self.cased(&self.label, word);
        let mut units = Utf16Offsets::new(&label);
        let matched = matched_runs(&label, needle)
            .into_iter()
            .filter_map(|run| {
                let start = units.at(run.start);
                let end = units.at(run.end);
                Some(MatchedSpan {
                    start: u32::try_from(start).ok()?,
                    length: u32::try_from(end - start).ok()?,
                })
            })
            .collect();
        let (kind, data_type, table) = match &self.kind {
            ProposalKind::Column { data_type, table } => (
                CompletionKindTag::Column,
                Some(data_type.clone()),
                Some(TableName {
                    schema: table.schema.clone(),
                    name: table.name.clone(),
                }),
            ),
            ProposalKind::Keyword | ProposalKind::DataType { .. } => (CompletionKindTag::Keyword, None, None),
            ProposalKind::Schema => (CompletionKindTag::Schema, None, None),
            ProposalKind::Table => (CompletionKindTag::Table, None, None),
            ProposalKind::View => (CompletionKindTag::View, None, None),
            ProposalKind::MaterializedView => (CompletionKindTag::MaterializedView, None, None),
            ProposalKind::Function => (CompletionKindTag::Function, None, None),
            ProposalKind::Snippet { .. } => (CompletionKindTag::Snippet, None, None),
        };
        let snippet_name = match &self.kind {
            ProposalKind::Snippet { name } => name.clone(),
            _ => None,
        };
        CompletionItem {
            insert_text: self.cased(&self.insert_text, word),
            label,
            kind,
            data_type,
            table,
            matched,
            snippet_name,
        }
    }
}

// What the text before the caret asks for, read before the catalog is.
pub(crate) struct CompletionRequest {
    // None on an engine that is not SQL, which completes only its snippets.
    pub(crate) scope: Option<CompletionScope>,
    word_start: u32,
    word: String,
}

impl CompletionRequest {
    // None where nothing completes, and where nothing is typed yet in a place that takes anything, unless asked.
    pub(crate) fn new(text: &str, caret: u32, grammar: SqlGrammar, asked: bool) -> Option<Self> {
        let caret = byte_at_unit(text, usize::try_from(caret).ok()?);
        let start = word_start(text, caret);
        let word = text.get(start..caret).unwrap_or_default().to_owned();
        let word_start = u32::try_from(Utf16Offsets::new(text).at(start)).ok()?;
        if !grammar.is_sql() {
            return (asked || !word.is_empty()).then_some(Self {
                scope: None,
                word_start,
                word,
            });
        }
        // A number is no name, and a name a `$` joins is longer than the word a list replaces. Only a word that starts
        // with a digit is lexed again, as MySQL's `u.2fa` names a column.
        let settings = LexicalSettings::default_for(grammar);
        let joined = text.get(..start).and_then(|before| before.chars().next_back());
        let number = word.starts_with(|c: char| c.is_ascii_digit()) && starts_number(text, start, grammar, settings);
        if number || joined.is_some_and(|c| joins_a_name(c, grammar)) {
            return None;
        }
        let scope = analyze(text, start, grammar, settings)?;
        if word.is_empty() && !asked && !scope.names_a_place() {
            return None;
        }
        Some(Self {
            scope: Some(scope),
            word_start,
            word,
        })
    }

    // Where a keyword can go, so can a statement, as the Linux editor offers them.
    pub(crate) fn offers_snippets(&self) -> bool {
        self.scope
            .as_ref()
            .is_none_or(|scope| matches!(scope, CompletionScope::General { .. }))
    }

    pub(crate) fn list(
        self,
        answer: &CatalogAnswer,
        grammar: SqlGrammar,
        dialect: Option<&dyn SqlDialect>,
        snippets: Vec<OfferedSnippet>,
    ) -> CompletionList {
        let mut found = match &self.scope {
            Some(scope) => candidates(scope, answer, grammar, dialect),
            None => Vec::new(),
        };
        found.extend(snippets.into_iter().map(Candidate::snippet));
        CompletionList {
            candidates: found.into(),
            word_start: self.word_start,
            word: self.word,
        }
    }
}

// Characters a bare name holds past its first beside letters, digits and `_`, as `SqlGrammar::is_bare_identifier` reads.
fn joins_a_name(c: char, grammar: SqlGrammar) -> bool {
    match c {
        '$' => !matches!(grammar, SqlGrammar::ClickHouse | SqlGrammar::Cql),
        '#' | '@' => grammar == SqlGrammar::MsSql,
        _ => false,
    }
}

// Where unqualified names resolve for an editor in `database`: the connection's own, or the schema the catalog lists
// the database as, or nowhere the catalog describes.
pub(crate) fn catalog_home(layout: Option<DatabaseLayout>, own: Option<&str>, database: Option<&str>) -> CatalogHome {
    match database.filter(|name| !name.is_empty()) {
        None => CatalogHome::Connection,
        Some(name) if Some(name) == own => CatalogHome::Connection,
        Some(name) if layout == Some(DatabaseLayout::AsSchemas) => CatalogHome::Schema(name.to_owned()),
        Some(name) => CatalogHome::Elsewhere(name.to_owned()),
    }
}

// In the catalog's order. A name goes in quoted only where it would read as something else bare.
fn candidates(
    scope: &CompletionScope,
    answer: &CatalogAnswer,
    grammar: SqlGrammar,
    dialect: Option<&dyn SqlDialect>,
) -> Vec<Candidate> {
    let identifier = |name: &str| match dialect {
        Some(dialect) if !grammar.is_bare_identifier(name) => dialect.quote_identifier(name),
        _ => name.to_owned(),
    };
    let mut proposals = Vec::new();
    if let CompletionScope::ColumnType { slot, .. } = scope {
        let slot = slot.in_table(grammar, answer.columns.iter().flat_map(|(_, columns)| columns.iter()));
        // The engine's types, as SAP HANA reads SQL Server's grammar with types of its own.
        let types = dialect.map_or_else(|| grammar.data_types(), |dialect| dialect.data_types());
        let keep_case = grammar.data_types_keep_case();
        let offered: Vec<&str> = slot.types(grammar, types).collect();
        proposals.extend(
            offered
                .iter()
                .map(|data_type| Candidate::data_type(data_type, keep_case)),
        );
        // A type that is also a keyword, such as CQL's TIMESTAMP or ClickHouse's Array/ARRAY, is offered once.
        let types: HashSet<String> = types
            .iter()
            .chain(&offered)
            .map(|data_type| data_type.to_ascii_uppercase())
            .collect();
        proposals.extend(
            grammar
                .keywords()
                .filter(|keyword| !types.contains(*keyword))
                .map(Candidate::keyword),
        );
        return proposals;
    }
    let mut columns: HashSet<&str> = HashSet::new();
    for (table, list) in &answer.columns {
        for column in list.iter() {
            // The same name in two joined tables is one thing to type.
            if !columns.insert(&column.name) {
                continue;
            }
            let kind = ProposalKind::Column {
                data_type: column.column_type.name.clone(),
                table: table.clone(),
            };
            proposals.push(Candidate::new(kind, &column.name, identifier(&column.name)));
        }
    }
    if matches!(scope, CompletionScope::Objects { schema: None }) {
        for schema in answer.schemas.iter().flat_map(|schemas| schemas.iter()) {
            if !schema.is_system {
                proposals.push(Candidate::new(
                    ProposalKind::Schema,
                    &schema.name,
                    identifier(&schema.name),
                ));
            }
        }
    }
    let general = matches!(scope, CompletionScope::General { .. });
    for object in answer.objects.iter().flat_map(|objects| objects.iter()) {
        if let Some(kind) = object_kind(object, general) {
            proposals.push(Candidate::new(kind, &object.name, identifier(&object.name)));
        }
    }
    if general {
        proposals.extend(grammar.keywords().map(Candidate::keyword));
    }
    proposals
}

// A relation anywhere a table goes; a function only where an expression can.
fn object_kind(object: &ObjectInfo, general: bool) -> Option<ProposalKind> {
    let kind = ProposalKind::for_object(object.kind)?;
    (kind != ProposalKind::Function || general).then_some(kind)
}

// A format changes only blanks, so the caret, in UTF-16 units, keeps the characters around it. A language that is not
// SQL comes back as it is.
#[uniffi::export]
pub fn format_sql(text: String, grammar: SqlGrammarTag, caret: u32) -> FormattedSql {
    let grammar = SqlGrammar::from(grammar);
    let caret = byte_at_unit(&text, usize::try_from(caret).unwrap_or(usize::MAX));
    let (formatted, caret) = if grammar.is_sql() {
        format_with_caret(&text, grammar, LexicalSettings::default_for(grammar), caret)
    } else {
        (text, caret)
    };
    let caret = Utf16Offsets::new(&formatted).at(caret);
    FormattedSql {
        caret: u32::try_from(caret).unwrap_or(u32::MAX),
        text: formatted,
    }
}

// The text between UTF-16 units `start` and `end` formatted, or as it is where the whole text would read differently.
#[uniffi::export]
pub fn format_sql_selection(text: String, grammar: SqlGrammarTag, start: u32, end: u32) -> String {
    let grammar = SqlGrammar::from(grammar);
    let start = byte_at_unit(&text, usize::try_from(start).unwrap_or(usize::MAX));
    let end = byte_at_unit(&text, usize::try_from(end).unwrap_or(usize::MAX)).max(start);
    if grammar.is_sql() {
        format_selection(&text, grammar, LexicalSettings::default_for(grammar), start..end)
    } else {
        text.get(start..end).unwrap_or_default().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ColumnInfo;
    use tablepro_core::column::{ColumnDefault, ColumnType};
    use tablepro_core::meta::SchemaInfo;
    use tablepro_core::sql_syntax::ColumnSlot;
    use tablepro_storage::saved_queries::SnippetOrigin;

    use super::*;

    fn request(marked: &str, asked: bool) -> Option<CompletionRequest> {
        let caret = marked.find('|').expect("a caret mark");
        let text = marked.replacen('|', "", 1);
        let units = u32::try_from(text[..caret].encode_utf16().count()).expect("a short text");
        CompletionRequest::new(&text, units, SqlGrammar::PostgreSql, asked)
    }

    fn object(name: &str, kind: ObjectKind) -> ObjectInfo {
        ObjectInfo {
            schema: Some("public".to_owned()),
            name: name.to_owned(),
            kind,
            parent_table: None,
        }
    }

    fn column(name: &str) -> ColumnInfo {
        ColumnInfo {
            name: name.to_owned(),
            column_type: ColumnType::untyped_text("integer"),
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        }
    }

    fn answer() -> CatalogAnswer {
        CatalogAnswer {
            schemas: Some(Arc::from([
                SchemaInfo {
                    name: "sales".to_owned(),
                    is_default: false,
                    is_system: false,
                },
                SchemaInfo {
                    name: "pg_catalog".to_owned(),
                    is_default: false,
                    is_system: true,
                },
            ])),
            objects: Some(Arc::from([
                object("users", ObjectKind::Table),
                object("Order Items", ObjectKind::View),
                object("refresh", ObjectKind::Function),
                object("ids", ObjectKind::Sequence),
            ])),
            columns: vec![
                (
                    TableRef::unqualified("users"),
                    Arc::from([column("id"), column("name")]),
                ),
                (
                    TableRef::unqualified("orders"),
                    Arc::from([column("id"), column("total")]),
                ),
            ],
        }
    }

    fn labels(candidates: &[Candidate]) -> Vec<&str> {
        candidates.iter().map(|candidate| candidate.label.as_str()).collect()
    }

    fn list(candidates: Vec<Candidate>) -> CompletionList {
        CompletionList {
            candidates: candidates.into(),
            word_start: 0,
            word: String::new(),
        }
    }

    #[test]
    fn a_place_that_takes_anything_waits_for_a_letter_unless_asked() {
        assert!(request("SELECT |", false).is_none());
        assert!(request("SELECT |", true).is_some());
        assert!(request("SELECT * FROM |", false).is_some());
        assert!(request("SELECT 's|'", true).is_none(), "a string completes nothing");
    }

    #[test]
    fn the_word_start_counts_utf16_units() {
        let found = request("SELECT '😀', đơn|", false).expect("a request");

        assert_eq!(found.word, "đơn");
        assert_eq!(found.word_start, 13);
    }

    #[test]
    fn a_decomposed_name_is_one_word() {
        let found = request("SELECT * FROM cafe\u{301}|", true).expect("a request");

        assert_eq!(found.word_start, 14);
        assert_eq!(found.word, "cafe\u{301}");
    }

    #[test]
    fn a_number_or_part_of_a_longer_name_completes_nothing() {
        assert!(
            request("SELECT 1|", true).is_none(),
            "a number would be replaced by a name"
        );
        assert!(request("SELECT 1.5|", true).is_none());
        assert!(
            request("SELECT * FROM foo$ba|", true).is_none(),
            "the name's head would stay"
        );
        assert!(request("SELECT * FROM foo_ba|", true).is_some());
    }

    #[test]
    fn a_language_that_is_not_sql_completes_only_its_snippets_once_a_word_is_typed_or_asked() {
        let typed = CompletionRequest::new("GET k", 5, SqlGrammar::Redis, false).expect("a request");

        assert!(typed.scope.is_none());
        assert!(typed.offers_snippets());
        assert_eq!((typed.word_start, typed.word.as_str()), (4, "k"));
        assert!(CompletionRequest::new("GET ", 4, SqlGrammar::Redis, false).is_none());
        assert!(CompletionRequest::new("GET ", 4, SqlGrammar::Redis, true).is_some());
    }

    #[test]
    fn snippets_are_offered_only_where_a_statement_can_go() {
        let offers = |marked: &str| request(marked, true).is_some_and(|found| found.offers_snippets());

        assert!(offers("SELECT 1; del|"));
        assert!(offers("ins|"));
        assert!(!offers("SELECT * FROM ins|"));
        assert!(!offers("SELECT p.ins| FROM people p"));
    }

    #[test]
    fn a_snippet_ranks_before_the_keywords_and_goes_in_as_written_with_its_name() {
        let template = "INSERT INTO ${1:table_name};${0}";
        let found = CompletionRequest::new("ins", 3, SqlGrammar::PostgreSql, false)
            .expect("a request")
            .list(
                &CatalogAnswer::default(),
                SqlGrammar::PostgreSql,
                None,
                vec![OfferedSnippet {
                    trigger: "ins".to_owned(),
                    name: Some("INSERT INTO … VALUES".to_owned()),
                    description: None,
                    origin: SnippetOrigin::BuiltIn(template),
                }],
            );

        let page = found.rank("ins".to_owned(), 10);

        let first = page.items.first().expect("a match");
        assert_eq!(
            (first.label.as_str(), first.kind, first.insert_text.as_str()),
            ("ins", CompletionKindTag::Snippet, template)
        );
        assert_eq!(first.snippet_name.as_deref(), Some("INSERT INTO … VALUES"));
        assert!(
            page.items
                .iter()
                .any(|item| item.label == "insert" && item.kind == CompletionKindTag::Keyword)
        );
        assert!(
            page.items
                .iter()
                .all(|item| item.kind == CompletionKindTag::Snippet || item.snippet_name.is_none())
        );
    }

    #[test]
    fn a_table_place_offers_relations_and_user_schemas_quoting_where_a_bare_name_would_not_read() {
        let dialect = tablepro_test_support::FakeDialect;

        let found = candidates(
            &CompletionScope::Objects { schema: None },
            &answer(),
            SqlGrammar::PostgreSql,
            Some(&dialect),
        );

        assert_eq!(labels(&found), ["id", "name", "total", "sales", "users", "Order Items"]);
        let view = found.iter().find(|candidate| candidate.label == "Order Items");
        assert_eq!(view.map(|view| view.insert_text.as_str()), Some("\"Order Items\""));
    }

    #[test]
    fn anywhere_else_offers_functions_and_keywords_but_no_schemas_or_sequences() {
        let found = candidates(
            &CompletionScope::General {
                tables_in_statement: Vec::new(),
            },
            &answer(),
            SqlGrammar::PostgreSql,
            None,
        );

        let labels = labels(&found);
        assert!(labels.contains(&"refresh"));
        assert!(labels.contains(&"SELECT"));
        assert!(!labels.contains(&"TEXT"), "a type is not a keyword");
        assert!(!labels.contains(&"sales"));
        assert!(!labels.contains(&"ids"));
    }

    const NEW_COLUMN_TYPE: CompletionScope = CompletionScope::ColumnType {
        slot: ColumnSlot::NEW,
        table: None,
    };

    #[test]
    fn a_column_type_offers_text_and_varchar_ahead_of_keywords() {
        let found = candidates(&NEW_COLUMN_TYPE, &answer(), SqlGrammar::PostgreSql, None);

        let labels = labels(&found);
        assert!(labels.contains(&"TEXT"));
        assert!(labels.contains(&"VARCHAR"));
        assert!(!labels.contains(&"users"), "a type position names no table");
        assert!(!labels.contains(&"id"));
        assert_eq!(labels.iter().filter(|label| **label == "TEXT").count(), 1);

        let lower = list(found.clone()).rank("te".to_owned(), 5);
        assert_eq!(lower.items.first().map(|item| item.label.as_str()), Some("text"));
        assert_eq!(
            lower.items.first().map(|item| item.kind),
            Some(CompletionKindTag::Keyword)
        );
        let upper = list(found.clone()).rank("TE".to_owned(), 5);
        assert_eq!(upper.items.first().map(|item| item.label.as_str()), Some("TEXT"));
        let varchar = list(found.clone()).rank("varc".to_owned(), 5);
        assert_eq!(
            varchar.items.first().map(|item| item.insert_text.as_str()),
            Some("varchar")
        );
        let integer = list(found).rank("INT".to_owned(), 5);
        assert_eq!(integer.items.first().map(|item| item.label.as_str()), Some("INT"));
    }

    #[test]
    fn clickhouse_column_types_keep_exact_case_and_dedupe_keywords() {
        let found = candidates(&NEW_COLUMN_TYPE, &answer(), SqlGrammar::ClickHouse, None);

        assert_eq!(
            labels(&found)
                .iter()
                .filter(|label| label.eq_ignore_ascii_case("ARRAY"))
                .count(),
            1
        );
        let lower = list(found).rank("uint6".to_owned(), 5);
        assert_eq!(lower.items.first().map(|item| item.label.as_str()), Some("UInt64"));
        assert_eq!(
            lower.items.first().map(|item| item.insert_text.as_str()),
            Some("UInt64")
        );
    }

    fn ranked_at(marked: &str, grammar: SqlGrammar) -> Vec<String> {
        ranked_in(marked, grammar, None)
    }

    fn ranked_in(marked: &str, grammar: SqlGrammar, dialect: Option<&dyn SqlDialect>) -> Vec<String> {
        let caret = marked.find('|').expect("a caret mark");
        let text = marked.replacen('|', "", 1);
        let units = u32::try_from(text[..caret].encode_utf16().count()).expect("a short text");
        let request = CompletionRequest::new(&text, units, grammar, true).expect("a request");
        let word = request.word.clone();
        request
            .list(&CatalogAnswer::default(), grammar, dialect, Vec::new())
            .rank(word, 100)
            .items
            .into_iter()
            .map(|item| item.label)
            .collect()
    }

    #[test]
    fn a_type_ranks_ahead_of_a_closer_keyword_where_a_type_goes() {
        let found = ranked_at("CREATE TABLE notes (body VA|", SqlGrammar::PostgreSql);

        assert_eq!(found.first().map(String::as_str), Some("VARCHAR"));
        assert!(
            found.iter().any(|label| label == "VALUES"),
            "the keywords are still offered"
        );
        let lower = ranked_at("CREATE TABLE notes (body va|", SqlGrammar::PostgreSql);
        assert_eq!(lower.first().map(String::as_str), Some("varchar"));
    }

    #[test]
    fn a_changed_column_is_not_offered_a_serial_type() {
        let changed = ranked_at("ALTER TABLE users ALTER COLUMN id TYPE SER|", SqlGrammar::PostgreSql);
        let added = ranked_at("ALTER TABLE users ADD COLUMN id SER|", SqlGrammar::PostgreSql);
        let created = ranked_at("CREATE TABLE users (id SER|", SqlGrammar::PostgreSql);

        for serial in ["SERIAL", "BIGSERIAL", "SMALLSERIAL"] {
            assert!(!changed.iter().any(|label| label == serial), "{serial} in {changed:?}");
            assert!(added.iter().any(|label| label == serial), "{serial} in {added:?}");
            assert!(created.iter().any(|label| label == serial), "{serial} in {created:?}");
        }
    }

    #[test]
    fn a_strict_sqlite_table_is_offered_only_the_types_it_takes() {
        let strict = ranked_at("CREATE TABLE notes (body VARC|) STRICT", SqlGrammar::Sqlite);
        let any = ranked_at("CREATE TABLE notes (body AN|) STRICT", SqlGrammar::Sqlite);
        let plain = ranked_at("CREATE TABLE notes (body VARC|)", SqlGrammar::Sqlite);

        assert!(!strict.iter().any(|label| label == "VARCHAR"), "{strict:?}");
        assert_eq!(any.first().map(String::as_str), Some("ANY"));
        assert_eq!(plain.first().map(String::as_str), Some("VARCHAR"));
    }

    #[test]
    fn a_column_added_to_a_strict_sqlite_table_is_offered_only_the_types_it_takes() {
        let text = "ALTER TABLE notes ADD COLUMN body VARC";
        let caret = u32::try_from(text.len()).expect("a short text");
        let added = CompletionRequest::new(text, caret, SqlGrammar::Sqlite, true).expect("a request");
        let strict_column = ColumnInfo {
            column_type: ColumnType {
                dynamic_storage: false,
                ..ColumnType::untyped_text("INTEGER")
            },
            ..column("id")
        };
        let strict = CatalogAnswer {
            columns: vec![(TableRef::unqualified("notes"), Arc::from([strict_column]))],
            ..CatalogAnswer::default()
        };
        let plain = CatalogAnswer {
            columns: vec![(TableRef::unqualified("notes"), Arc::from([column("id")]))],
            ..CatalogAnswer::default()
        };
        let scope = added.scope.expect("a SQL scope");
        let offered = |answer: &CatalogAnswer| labels(&candidates(&scope, answer, SqlGrammar::Sqlite, None)).join(" ");

        assert!(matches!(
            &scope,
            CompletionScope::ColumnType { table: Some(table), .. } if table.name == "notes"
        ));
        assert!(!offered(&strict).contains("VARCHAR"));
        assert!(offered(&plain).contains("VARCHAR"));
    }

    #[test]
    fn a_keyword_typed_in_full_ranks_ahead_of_a_type_that_holds_it() {
        let found = ranked_at(
            "CREATE TABLE orders (price INT, qty INT, total AS| (price * qty))",
            SqlGrammar::MsSql,
        );

        assert_eq!(found.first().map(String::as_str), Some("AS"));
        assert!(found.iter().any(|label| label == "DATETIMEOFFSET"), "{found:?}");
    }

    #[test]
    fn a_mysql_name_that_starts_with_a_digit_takes_a_type() {
        let found = ranked_at("CREATE TABLE users (2fa_enabled BO|)", SqlGrammar::MySql);

        assert!(found.iter().any(|label| label == "BOOLEAN"), "{found:?}");
        let asked = |text: &str, caret: u32, grammar: SqlGrammar| CompletionRequest::new(text, caret, grammar, true);
        assert!(asked("SELECT u.2fa", 12, SqlGrammar::MySql).is_some());
        assert!(asked("SELECT u.2", 10, SqlGrammar::MySql).is_some());
        assert!(asked("SELECT u.1e5", 12, SqlGrammar::MySql).is_some());
        assert!(asked("SELECT 2fa", 10, SqlGrammar::MySql).is_some());

        assert!(asked("SELECT 2fa", 10, SqlGrammar::PostgreSql).is_none());
        assert!(asked("SELECT 12", 9, SqlGrammar::MySql).is_none());
        assert!(asked("SELECT 1e5", 10, SqlGrammar::MySql).is_none());
        assert!(
            asked("SELECT 0xFF", 9, SqlGrammar::MySql).is_none(),
            "the caret inside a hex number"
        );
    }

    #[test]
    fn a_postgresql_create_table_as_names_its_columns_without_types() {
        let named = ranked_at(
            "CREATE TABLE report (label TE|) AS SELECT 'example'",
            SqlGrammar::PostgreSql,
        );
        let defined = ranked_at("CREATE TABLE report (label TE|)", SqlGrammar::PostgreSql);

        assert!(!named.iter().any(|label| label == "TEXT"), "{named:?}");
        assert_eq!(defined.first().map(String::as_str), Some("TEXT"));
    }

    #[cfg(feature = "engines")]
    #[test]
    fn a_sap_hana_row_table_is_offered_no_spatial_type() {
        let dialect = tablepro_driver_hana::HanaDialect;
        let spatial = |marked: &str| -> Vec<String> {
            let mut found: Vec<String> = ranked_in(marked, SqlGrammar::MsSql, Some(&dialect))
                .into_iter()
                .filter(|label| label.starts_with("ST_"))
                .collect();
            found.sort();
            found
        };

        assert!(spatial("CREATE ROW TABLE places (location ST_|").is_empty());
        assert_eq!(
            spatial("CREATE COLUMN TABLE places (location ST_|"),
            ["ST_GEOMETRY", "ST_POINT"]
        );
    }

    #[cfg(feature = "engines")]
    #[test]
    fn sap_hana_is_offered_its_own_types_though_it_reads_sql_servers_grammar() {
        let ranked = |word: &str| -> Vec<String> {
            let dialect = tablepro_driver_hana::HanaDialect;
            let found = candidates(&NEW_COLUMN_TYPE, &answer(), SqlGrammar::MsSql, Some(&dialect));
            list(found)
                .rank(word.to_owned(), 5)
                .items
                .into_iter()
                .map(|item| item.label)
                .collect()
        };

        assert!(!ranked("DATET").iter().any(|label| label == "DATETIME2"));
        assert_eq!(ranked("SECOND").first().map(String::as_str), Some("SECONDDATE"));
        assert_eq!(ranked("NVAR").first().map(String::as_str), Some("NVARCHAR"));
    }

    #[test]
    fn a_keyword_follows_the_case_typed_and_a_name_keeps_its_own() {
        let words = list(vec![
            Candidate::keyword("SELECT"),
            Candidate::keyword("DELETE"),
            Candidate::new(ProposalKind::Table, "Selections", "\"Selections\"".to_owned()),
        ]);

        let lower = words.rank("sel".to_owned(), 10);
        let upper = words.rank("SEL".to_owned(), 10);

        assert_eq!(lower.total, 2);
        let first = lower.items.first().expect("a match");
        assert_eq!(
            (first.label.as_str(), first.insert_text.as_str(), first.kind),
            ("select", "select", CompletionKindTag::Keyword)
        );
        assert_eq!(first.matched, [MatchedSpan { start: 0, length: 3 }]);
        assert_eq!(
            upper.items.first().map(|item| item.insert_text.as_str()),
            Some("SELECT")
        );
        let table = lower.items.iter().find(|item| item.kind == CompletionKindTag::Table);
        assert_eq!(table.map(|item| item.insert_text.as_str()), Some("\"Selections\""));
        assert_eq!(words.rank("sel".to_owned(), 1).items.len(), 1);
    }

    #[test]
    fn a_column_carries_its_type_and_table() {
        let columns = list(vec![Candidate::new(
            ProposalKind::Column {
                data_type: "integer".to_owned(),
                table: TableRef::new(Some("public".to_owned()), "users"),
            },
            "id",
            "id".to_owned(),
        )]);

        let item = columns
            .rank(String::new(), 10)
            .items
            .into_iter()
            .next()
            .expect("the column");

        assert_eq!(item.kind, CompletionKindTag::Column);
        assert_eq!(item.data_type.as_deref(), Some("integer"));
        assert_eq!(
            item.table,
            Some(TableName {
                schema: Some("public".to_owned()),
                name: "users".to_owned()
            })
        );
    }

    #[test]
    fn a_tab_in_another_database_reads_names_where_the_catalog_lists_it() {
        assert_eq!(
            catalog_home(Some(DatabaseLayout::AsSchemas), Some("shop"), None),
            CatalogHome::Connection
        );
        assert_eq!(
            catalog_home(Some(DatabaseLayout::AsSchemas), Some("shop"), Some("shop")),
            CatalogHome::Connection
        );
        assert_eq!(
            catalog_home(Some(DatabaseLayout::AsSchemas), Some("shop"), Some("analytics")),
            CatalogHome::Schema("analytics".to_owned())
        );
        assert_eq!(
            catalog_home(Some(DatabaseLayout::WithSchemas), Some("shop"), Some("analytics")),
            CatalogHome::Elsewhere("analytics".to_owned())
        );
    }

    #[test]
    fn a_format_keeps_the_caret_in_utf16_units() {
        let text = "select '😀', a from t";
        let caret = u32::try_from(text.encode_utf16().count()).expect("a short text");

        let formatted = format_sql(text.to_owned(), SqlGrammarTag::PostgreSql, caret);

        assert!(formatted.text.contains('\n'), "{}", formatted.text);
        assert_eq!(
            usize::try_from(formatted.caret).expect("a caret"),
            formatted.text.encode_utf16().count()
        );
    }

    #[test]
    fn a_caret_inside_a_literal_keeps_its_place() {
        let text = "select '😀  b', a from t";
        let caret = u32::try_from("select '😀 ".encode_utf16().count()).expect("a short text");

        let formatted = format_sql(text.to_owned(), SqlGrammarTag::PostgreSql, caret);

        let byte = byte_at_unit(&formatted.text, usize::try_from(formatted.caret).expect("a caret"));
        assert!(formatted.text[..byte].ends_with("'😀 "), "{}", formatted.text);
        assert!(formatted.text[byte..].starts_with(" b'"), "{}", formatted.text);
    }

    #[test]
    fn a_selection_counts_utf16_units_and_keeps_its_context() {
        let selected = "select a,b from t";
        for (prefix, suffix) in [("select '😀'; ", ";"), ("select '😀 ", "'")] {
            let text = format!("{prefix}{selected}{suffix}");
            let start = u32::try_from(prefix.encode_utf16().count()).expect("a short prefix");
            let end = start + u32::try_from(selected.encode_utf16().count()).expect("a short selection");

            let formatted = format_sql_selection(text, SqlGrammarTag::PostgreSql, start, end);

            if prefix.ends_with("; ") {
                assert!(formatted.contains('\n'), "{formatted}");
            } else {
                assert_eq!(formatted, selected);
            }
        }
    }

    #[test]
    fn a_language_that_is_not_sql_is_left_as_it_is() {
        let formatted = format_sql("GET  key".to_owned(), SqlGrammarTag::Redis, 3);

        assert_eq!((formatted.text.as_str(), formatted.caret), ("GET  key", 3));
        assert_eq!(
            format_sql_selection("GET  key".to_owned(), SqlGrammarTag::Redis, 0, 8),
            "GET  key"
        );
    }
}
