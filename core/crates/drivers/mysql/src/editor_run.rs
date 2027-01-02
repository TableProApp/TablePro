use std::ops::Range;
use std::sync::Arc;

use futures_util::{Stream, TryStreamExt};
use sqlx::mysql::{MySqlColumn, MySqlConnection, MySqlQueryResult, MySqlRow};
use sqlx::{AssertSqlSafe, Either, Executor as _, Row as _, SqlSafeStr as _, Statement as _};
use tablepro_core::column::ResultColumn;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptToken, ScriptTokenKind};
use tablepro_core::sql_syntax::{
    SourceTable, SqlGrammar, StatementAccess, only_changes_the_session, source_table, statement_access,
    turns_read_write,
};
use tablepro_core::{
    DriverError, ErrorCategory, ReadOnlyRefusal, ResultBatch, ResultEvent, ResultSink, RowLimit, RunOptions,
    ScriptPart, SinkFlow, Truncation,
};
use tokio_util::sync::CancellationToken;

use crate::catalog::result_column;
use crate::column_origins::TracedSet;
use crate::decode::push_row;
use crate::errors::map_error;
use crate::flavour::MySqlFlavour;
use crate::mysql_timestamp_mode::MySqlTimestampMode;
use crate::mysql_wire_format::MySqlWireFormat;
use crate::script_split;
use crate::session_statements::SelectLimit;
use crate::stream_read::refuse_writes;

const SELECT_OPENERS: [&str; 4] = ["SELECT", "WITH", "TABLE", "VALUES"];

// Ordered, so a text the server runs whole takes its strictest statement's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TextKind {
    Other,
    // No INTO, lock or state change: the limit stops it, and its OK alone is an empty set.
    PlainRead,
    // A SELECT the limit would cut beyond what it shows, or an EXECUTE that may run one.
    CutSelect,
}

pub(crate) struct EditorLink {
    pub connection: MySqlConnection,
    pub read_only: bool,
    // None once a SET failed, since a KILL that stopped it may have come after it took.
    pub select_limit: Option<SelectLimit>,
    // The read-only transaction a run its script goes on from left open, for a SHOW WARNINGS after it.
    pub read_only_open: bool,
    // A statement of a script ran a USE, so the session asks where it is once the script ends.
    pub follow_pending: bool,
}

impl EditorLink {
    pub(crate) fn new(connection: MySqlConnection, read_only: bool) -> Self {
        Self {
            connection,
            read_only,
            select_limit: Some(SelectLimit::Server),
            read_only_open: false,
            follow_pending: false,
        }
    }

    // A ROLLBACK ends the read-only transaction a script left open when it stopped before its last statement.
    pub(crate) async fn end_read_only(&mut self, flavour: MySqlFlavour) -> Result<(), DriverError> {
        if !self.read_only_open {
            return Ok(());
        }
        self.read_only_open = false;
        execute(&mut self.connection, flavour, READ_ONLY_END).await
    }

    async fn limit_selects(&mut self, flavour: MySqlFlavour, wanted: SelectLimit) -> Result<(), DriverError> {
        if self.select_limit == Some(wanted) {
            return Ok(());
        }
        self.select_limit = None;
        self.connection
            .execute(AssertSqlSafe(wanted.statement()))
            .await
            .map_err(|error| map_error(&error, flavour))?;
        self.select_limit = Some(wanted);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct RunOutcome {
    pub consumer_gone: bool,
    // A stop came between two statements, so the rest was not sent.
    pub halted: bool,
    pub traced: Option<TracedSet>,
}

// A sink that stops reading cancels `stopped`; the text already sent is still read to its end, unshown, since only that frees the connection.
// A statement of a script (`options.script_part`) finds the session as the first set it up for all of them, so
// nothing between two resets what ROW_COUNT() and SHOW WARNINGS read.
pub(crate) async fn run_script(
    link: &mut EditorLink,
    flavour: MySqlFlavour,
    sql: &str,
    options: &RunOptions,
    sink: &mut dyn ResultSink,
    stopped: &CancellationToken,
    halt: impl Fn() -> bool,
) -> Result<RunOutcome, DriverError> {
    let grammar = flavour.grammar();
    // Measured on MySQL 8.4.13 and MariaDB 11.4.13: each of these turns the session's read-only default off, and
    // START TRANSACTION READ WRITE overrides it.
    if link.read_only && turns_read_write(sql, grammar) {
        return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
    }
    let limit = options.row_limit;
    let texts = script_split::texts(sql, grammar);
    // The table is looked up once the run is over, when only a run of one statement still has what that statement read.
    let trace = match texts.as_slice() {
        [text] => source_table(text, grammar).ok(),
        _ => None,
    };
    let mut emitter = Emitter {
        sink,
        limit: limit.get(),
        cap: None,
        open: None,
        held_back: None,
        sets: 0,
        gone: false,
        trace,
        traced: None,
    };
    let kinds: Vec<TextKind> = texts.iter().map(|text| text_kind(text, grammar)).collect();
    // Once, before the first statement: a SET between two would reset ROW_COUNT() and the warnings. A script's first
    // statement sets the limit every statement of it needs, as one run of its text would.
    let wanted = match &options.script_part {
        ScriptPart::Whole => wanted_select_limit(&kinds, limit),
        ScriptPart::First(script) => {
            let every: Vec<TextKind> = script.iter().map(|text| text_kind(text, grammar)).collect();
            wanted_select_limit(&every, limit).or(Some(SelectLimit::Editor(limit.get())))
        }
        ScriptPart::Middle | ScriptPart::Last => None,
    };
    if let Some(wanted) = wanted {
        link.limit_selects(flavour, wanted).await?;
    }
    emitter.cap = match link.select_limit {
        Some(SelectLimit::Editor(rows)) => Some(rows),
        Some(SelectLimit::Server) => None,
        None => Some(limit.get()),
    };
    let stopping = || stopped.is_cancelled() || halt();
    let mut halted = false;
    // A function a read calls can turn the session's read-only default off, measured on MySQL 8.4.13 and MariaDB
    // 11.4.13, so at read-only every text but a diagnostics one opens a read-only transaction. Each START commits the
    // one before.
    let mut in_read_only = std::mem::take(&mut link.read_only_open);
    let ran: Result<(), DriverError> = async {
        for (text, kind) in texts.into_iter().zip(kinds) {
            if emitter.gone {
                break;
            }
            if stopping() {
                halted = true;
                break;
            }
            if link.read_only {
                if flavour.is_starrocks() {
                    // StarRocks does not parse START TRANSACTION READ ONLY and gives no read snapshot, so a read-only
                    // session refuses a write per statement on our side and opens no transaction. USE and a session
                    // SET change the session, not data, so they run as a MySQL read-only transaction would run them.
                    if !only_changes_the_session(text, grammar) {
                        refuse_writes(text, grammar)?;
                    }
                } else if !reads_diagnostics(text, grammar) {
                    in_read_only = true;
                    execute(&mut link.connection, flavour, READ_ONLY_BEGIN).await?;
                }
            }
            let results = link
                .connection
                .fetch_many(sqlx::raw_sql(AssertSqlSafe(text.to_owned())));
            let read = emitter
                .read(results, flavour, stopped, kind == TextKind::PlainRead)
                .await;
            if read.is_err() {
                emitter.cut().await;
                emitter.release().await;
            }
            read?;
            // sqlx gives an empty set as its OK alone, and the prepare's columns tell it from a statement that sends no rows.
            if let Some(rows_affected) = emitter.held_back.take() {
                // StarRocks can't prepare reliably, so an empty result falls back to the table's own columns
                // rather than describing the statement.
                let columns = match (stopping(), flavour.is_starrocks()) {
                    (true, _) | (_, true) => Vec::new(),
                    (false, false) => described(&mut link.connection, flavour, text).await?,
                };
                emitter.answered(rows_affected, &columns).await;
            }
        }
        Ok(())
    }
    .await;
    // Kept open past a failed statement too, for a SHOW ERRORS after it; the script ends it when it stops there.
    let ended = match (in_read_only, options.script_part.continues()) {
        (true, true) => {
            link.read_only_open = true;
            Ok(())
        }
        (true, false) => execute(&mut link.connection, flavour, READ_ONLY_END).await,
        (false, _) => Ok(()),
    };
    ran?;
    ended?;
    Ok(RunOutcome {
        consumer_gone: emitter.gone,
        halted,
        traced: emitter.traced,
    })
}

const READ_ONLY_BEGIN: &str = "START TRANSACTION READ ONLY";
const READ_ONLY_END: &str = "ROLLBACK";

async fn execute(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    sql: &'static str,
) -> Result<(), DriverError> {
    connection
        .execute(sql)
        .await
        .map(drop)
        .map_err(|error| map_error(&error, flavour))
}

// SHOW WARNINGS, SHOW ERRORS and GET DIAGNOSTICS read what the text before them left, which a ROLLBACK clears on MySQL
// 8.4 (measured), and call no function, so they run in the transaction that text opened. Every way the server may read
// the text has to say so, since a `/*!99999 ... */` or `/*M! ... */` can hide the words it is read by.
fn reads_diagnostics(text: &str, grammar: SqlGrammar) -> bool {
    let Some(mut readings) = ScriptPlan::server_readings(text, grammar) else {
        return false;
    };
    readings.all(|plan| {
        let [statement] = plan.statements() else {
            return false;
        };
        let code: Vec<ScriptToken> = plan
            .tokens(statement.range.clone())
            .filter(|token| !token.kind.is_trivia())
            .collect();
        let named = |index: usize, names: &[&str]| {
            code.get(index)
                .filter(|token| token.kind == ScriptTokenKind::Word)
                .and_then(|token| text.get(token.range.clone()))
                .is_some_and(|word| names.iter().any(|name| word.eq_ignore_ascii_case(name)))
        };
        // `COUNT(*)` is the one call either statement takes.
        let calls_nothing = code.iter().enumerate().all(|(index, token)| {
            token.kind != ScriptTokenKind::OpenParen || (index > 0 && named(index - 1, &["COUNT"]))
        });
        let shows = named(0, &["SHOW"]) && named(1, &["WARNINGS", "ERRORS", "COUNT"]);
        let gets = named(0, &["GET"]) && named(1, &["DIAGNOSTICS", "CURRENT", "STACKED"]);
        calls_nothing && (shows || gets)
    })
}

// The server cuts every top-level SELECT without a LIMIT, INTO OUTFILE and locking ones too, so one of those lifts it for the run.
fn wanted_select_limit(kinds: &[TextKind], limit: RowLimit) -> Option<SelectLimit> {
    if kinds.contains(&TextKind::CutSelect) {
        return Some(SelectLimit::Server);
    }
    kinds
        .contains(&TextKind::PlainRead)
        .then_some(SelectLimit::Editor(limit.get()))
}

// Read with backslash escapes on and off, since the session's sql_mode decides where its strings end.
fn text_kind(text: &str, grammar: SqlGrammar) -> TextKind {
    [true, false]
        .into_iter()
        .map(|backslash_escapes| {
            let plan = ScriptPlan::build(text, grammar, LexicalSettings { backslash_escapes });
            plan.statements()
                .iter()
                .map(|statement| statement_kind(&plan, text, statement.range.clone(), grammar))
                .max()
                .unwrap_or(TextKind::Other)
        })
        .max()
        .unwrap_or(TextKind::Other)
}

fn statement_kind(plan: &ScriptPlan, text: &str, range: Range<usize>, grammar: SqlGrammar) -> TextKind {
    let Some(word) = opening_word(plan, text, range.clone()) else {
        return TextKind::Other;
    };
    if !SELECT_OPENERS.iter().any(|opener| opener.eq_ignore_ascii_case(word)) {
        return match word.eq_ignore_ascii_case("EXECUTE") {
            true => TextKind::CutSelect,
            false => TextKind::Other,
        };
    }
    // statement_access reads INTO, FOR UPDATE, FOR SHARE and LOCK IN SHARE MODE as writes.
    match text
        .get(range)
        .is_some_and(|statement| statement_access(statement, grammar) == StatementAccess::Read)
    {
        true => TextKind::PlainRead,
        false => TextKind::CutSelect,
    }
}

fn opening_word<'a>(plan: &ScriptPlan, text: &'a str, range: Range<usize>) -> Option<&'a str> {
    let first = plan.tokens(range).find(|token| {
        !token.kind.is_trivia()
            && !matches!(
                token.kind,
                ScriptTokenKind::OpenParen | ScriptTokenKind::ExecutableMarker
            )
    })?;
    match first.kind {
        ScriptTokenKind::Word => text.get(first.range),
        _ => None,
    }
}

// The session caches no statement, so sqlx closes this one at once.
async fn described(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    text: &str,
) -> Result<Vec<MySqlColumn>, DriverError> {
    let prepared = (&mut *connection)
        .prepare(AssertSqlSafe(text.to_owned()).into_sql_str())
        .await;
    match prepared {
        Ok(statement) => Ok(statement.columns().to_vec()),
        Err(error) => match map_error(&error, flavour) {
            lost if lost.category() == ErrorCategory::ConnectionLost => Err(lost),
            // Not every statement can be prepared, and text the server reads as several cannot.
            _ => Ok(Vec::new()),
        },
    }
}

struct OpenSet {
    batch: ResultBatch,
    retained: u64,
    seen: u64,
}

struct Emitter<'a> {
    sink: &'a mut dyn ResultSink,
    limit: u64,
    // Where sql_select_limit stops the server, which a script's first statement may have set above this one's limit.
    cap: Option<u64>,
    open: Option<OpenSet>,
    // The rows affected of a text's first answer, an OK with no set, kept until the text ends.
    held_back: Option<u64>,
    sets: usize,
    gone: bool,
    trace: Option<SourceTable>,
    traced: Option<TracedSet>,
}

impl Emitter<'_> {
    async fn read<S>(
        &mut self,
        results: S,
        flavour: MySqlFlavour,
        stopped: &CancellationToken,
        plain_read: bool,
    ) -> Result<(), DriverError>
    where
        S: Stream<Item = Result<Either<MySqlQueryResult, MySqlRow>, sqlx::Error>>,
    {
        let mut results = std::pin::pin!(results);
        let mut first = true;
        while let Some(item) = results.try_next().await.map_err(|error| map_error(&error, flavour))? {
            match item {
                Either::Right(row) => self.row(&row).await,
                Either::Left(done) => self.done(done.rows_affected(), first && plain_read).await,
            }
            first = false;
            if self.gone {
                stopped.cancel();
            }
        }
        Ok(())
    }

    async fn row(&mut self, row: &MySqlRow) {
        if self.gone {
            return;
        }
        if self.open.is_none() {
            self.release().await;
            self.open_set(row.columns()).await;
            self.open = Some(OpenSet {
                batch: ResultBatch::new(row.columns().len()),
                retained: 0,
                seen: 0,
            });
        }
        let limit = self.limit;
        let Some(set) = self.open.as_mut() else {
            return;
        };
        set.seen += 1;
        if set.retained >= limit {
            return;
        }
        let full = push_row(
            row,
            MySqlWireFormat::Text,
            MySqlTimestampMode::SessionLocal,
            &mut set.batch,
        );
        set.retained += 1;
        if full {
            let rows = set.batch.take();
            self.send(ResultEvent::Rows(rows)).await;
        }
    }

    async fn done(&mut self, rows_affected: u64, may_be_an_empty_set: bool) {
        if self.gone {
            return;
        }
        let Some(mut set) = self.open.take() else {
            if may_be_an_empty_set {
                self.held_back = Some(rows_affected);
                return;
            }
            self.release().await;
            self.send(ResultEvent::CommandCompleted {
                rows_affected: Some(rows_affected),
            })
            .await;
            return;
        };
        if !set.batch.is_empty() {
            self.send(ResultEvent::Rows(set.batch.take())).await;
        }
        let (truncation, total_rows) = truncation(set.seen, self.limit, self.cap);
        if truncation != Truncation::Complete {
            self.send(ResultEvent::RowLimitReached { retained: set.retained }).await;
        }
        self.send(ResultEvent::ResultSetFinished {
            retained: set.retained,
            total_rows,
            truncation,
        })
        .await;
    }

    // An error or a stop ended the set: the rows it read still go, and it gets no end, since it was not read to one.
    async fn cut(&mut self) {
        let Some(mut set) = self.open.take() else {
            return;
        };
        if !set.batch.is_empty() {
            self.send(ResultEvent::Rows(set.batch.take())).await;
        }
        if set.seen > set.retained {
            self.send(ResultEvent::RowLimitReached { retained: set.retained }).await;
        }
    }

    async fn answered(&mut self, rows_affected: u64, columns: &[MySqlColumn]) {
        if columns.is_empty() {
            self.send(ResultEvent::CommandCompleted {
                rows_affected: Some(rows_affected),
            })
            .await;
            return;
        }
        self.open_set(columns).await;
        self.send(ResultEvent::ResultSetFinished {
            retained: 0,
            total_rows: Some(0),
            truncation: Truncation::Complete,
        })
        .await;
    }

    // A held back OK that another answer of the same text followed was no empty set of its own.
    async fn release(&mut self) {
        if let Some(rows_affected) = self.held_back.take() {
            self.send(ResultEvent::CommandCompleted {
                rows_affected: Some(rows_affected),
            })
            .await;
        }
    }

    async fn open_set(&mut self, wire_columns: &[MySqlColumn]) {
        let columns: Arc<[ResultColumn]> = wire_columns
            .iter()
            .map(|column| result_column(column, MySqlWireFormat::Text, MySqlTimestampMode::SessionLocal))
            .collect();
        // Taken at the first set, so a second one leaves none.
        let set_index = self.sets;
        self.traced = self
            .trace
            .take()
            .map(|statement| TracedSet::new(set_index, columns.clone(), wire_columns, statement));
        self.sets += 1;
        self.send(ResultEvent::ResultSetStarted { columns }).await;
    }

    async fn send(&mut self, event: ResultEvent) {
        if self.gone {
            return;
        }
        self.gone = self.sink.accept(event).await == SinkFlow::ConsumerGone;
    }
}

// One row past the cap is where sql_select_limit stops the server, so the total is unknown there.
pub(crate) fn truncation(seen: u64, limit: u64, cap: Option<u64>) -> (Truncation, Option<u64>) {
    match seen {
        seen if seen <= limit => (Truncation::Complete, Some(seen)),
        seen if cap.is_some_and(|cap| seen == cap.saturating_add(1)) => (Truncation::ServerStopped, None),
        seen => (Truncation::ReadPastLimit, Some(seen)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit() -> RowLimit {
        RowLimit::new(100).expect("a limit")
    }

    fn run_wants(script: &[&str]) -> Option<SelectLimit> {
        let kinds: Vec<TextKind> = script.iter().map(|text| text_kind(text, SqlGrammar::MySql)).collect();
        wanted_select_limit(&kinds, limit())
    }

    #[derive(Default)]
    struct Kept(Vec<ResultEvent>);

    #[async_trait::async_trait]
    impl ResultSink for Kept {
        async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
            self.0.push(event);
            SinkFlow::Continue
        }
    }

    fn command(rows_affected: u64) -> ResultEvent {
        ResultEvent::CommandCompleted {
            rows_affected: Some(rows_affected),
        }
    }

    fn emitter(sink: &mut Kept) -> Emitter<'_> {
        Emitter {
            sink,
            limit: 100,
            cap: Some(100),
            open: None,
            held_back: None,
            sets: 0,
            gone: false,
            trace: None,
            traced: None,
        }
    }

    fn numbers(range: std::ops::Range<i64>) -> ResultBatch {
        ResultBatch::with_rows(1, range.map(|n| vec![tablepro_core::Value::Int(n)]).collect())
    }

    #[tokio::test]
    async fn an_ok_held_back_for_its_columns_keeps_its_place() {
        let mut kept = Kept::default();
        let mut emitter = emitter(&mut kept);

        emitter.done(0, true).await;
        let held = emitter.held_back;
        emitter.done(2, false).await;
        emitter.done(5, true).await;
        let last = emitter.held_back.take().unwrap();
        emitter.answered(last, &[]).await;

        assert_eq!(held, Some(0));
        assert_eq!(kept.0, [command(0), command(2), command(5)]);
    }

    // The server failed the statement, or a stop killed it, after 3 rows and before the set's own end.
    #[tokio::test]
    async fn a_set_an_error_cuts_sends_the_rows_it_read_and_no_end() {
        let mut kept = Kept::default();
        let mut emitter = emitter(&mut kept);
        emitter.open = Some(OpenSet {
            batch: numbers(0..3),
            retained: 3,
            seen: 3,
        });

        emitter.cut().await;
        emitter.cut().await;

        assert_eq!(kept.0, [ResultEvent::Rows(numbers(0..3))]);
    }

    #[tokio::test]
    async fn a_set_cut_past_its_limit_says_it_reached_the_limit() {
        let mut kept = Kept::default();
        let mut emitter = emitter(&mut kept);
        emitter.open = Some(OpenSet {
            batch: numbers(0..2),
            retained: 2,
            seen: 5,
        });

        emitter.cut().await;

        assert_eq!(
            kept.0,
            [
                ResultEvent::Rows(numbers(0..2)),
                ResultEvent::RowLimitReached { retained: 2 }
            ]
        );
    }

    #[test]
    fn a_set_cut_by_the_server_is_told_from_one_read_past_the_limit() {
        assert_eq!(truncation(40, 100, Some(100)), (Truncation::Complete, Some(40)));
        assert_eq!(truncation(100, 100, Some(100)), (Truncation::Complete, Some(100)));
        assert_eq!(truncation(101, 100, Some(100)), (Truncation::ServerStopped, None));
        assert_eq!(
            truncation(150_000, 100, Some(100)),
            (Truncation::ReadPastLimit, Some(150_000))
        );
        // A later statement of a script keeps fewer rows than the cap its first statement set.
        assert_eq!(
            truncation(60_001, 40_000, Some(60_000)),
            (Truncation::ServerStopped, None)
        );
        assert_eq!(truncation(101, 100, None), (Truncation::ReadPastLimit, Some(101)));
    }

    #[test]
    fn the_opening_word_is_past_comments_markers_and_parentheses() {
        fn first_word(text: &str) -> Option<&str> {
            let plan = ScriptPlan::build(text, SqlGrammar::MySql, LexicalSettings::default_for(SqlGrammar::MySql));
            opening_word(&plan, text, 0..text.len())
        }
        assert_eq!(first_word("SELECT 1"), Some("SELECT"));
        assert_eq!(
            first_word("  -- note\n/* more */ (select 1) UNION (SELECT 2)"),
            Some("select")
        );
        assert_eq!(first_word("/*!50000 SHOW */ TABLES"), Some("SHOW"));
        assert_eq!(first_word("# note\nWITH x AS (SELECT 1) SELECT * FROM x"), Some("WITH"));
        assert_eq!(first_word("'text'"), None);
        assert_eq!(first_word(""), None);
    }

    // script_split sends these whole, for the backslash, the `/*!` comment and the string the session's sql_mode decides.
    #[test]
    fn a_text_the_server_runs_whole_takes_its_strictest_statement() {
        for cut in [
            r"INSERT INTO log VALUES ('C:\\tmp'); SELECT * FROM big INTO OUTFILE '/tmp/big.csv'",
            "/*!40101 SET NAMES utf8mb4 */; SELECT id FROM big FOR UPDATE",
            r"INSERT INTO log VALUES ('C:\'); SELECT * FROM big INTO OUTFILE '/tmp/big.csv'",
        ] {
            assert_eq!(text_kind(cut, SqlGrammar::MySql), TextKind::CutSelect, "{cut}");
        }
        assert_eq!(
            text_kind(
                r"INSERT INTO log VALUES ('C:\\tmp'); SELECT id FROM big",
                SqlGrammar::MySql
            ),
            TextKind::PlainRead
        );
        assert_eq!(
            text_kind(
                r"INSERT INTO log VALUES ('C:\\tmp'); DELETE FROM log",
                SqlGrammar::MySql
            ),
            TextKind::Other
        );
    }

    #[test]
    fn a_select_is_a_plain_read_only_without_into_a_lock_or_a_write() {
        for read in [
            "SELECT * FROM big",
            "(SELECT id FROM big) UNION ALL (SELECT id FROM big)",
            "WITH ids AS (SELECT id FROM big) SELECT id FROM ids",
            "TABLE big",
            "VALUES ROW(1), ROW(2)",
            "SELECT share, mode FROM big",
        ] {
            assert_eq!(text_kind(read, SqlGrammar::MySql), TextKind::PlainRead, "{read}");
        }
        for cut in [
            "SELECT * FROM big INTO OUTFILE '/tmp/big.csv'",
            "SELECT * FROM big INTO DUMPFILE '/tmp/big.bin'",
            "SELECT COUNT(*) FROM big INTO @rows",
            "SELECT * FROM big FOR UPDATE",
            "SELECT * FROM big FOR SHARE",
            "SELECT * FROM big for share skip locked",
            "SELECT * FROM big LOCK IN SHARE MODE",
            "TABLE big INTO OUTFILE '/tmp/big.csv'",
            "EXECUTE every_id",
        ] {
            assert_eq!(text_kind(cut, SqlGrammar::MySql), TextKind::CutSelect, "{cut}");
        }
        for other in [
            "SHOW PROCESSLIST",
            "DESC big",
            "EXPLAIN SELECT * FROM big",
            "INSERT INTO copied SELECT id FROM big",
            "CREATE TABLE copied AS SELECT id FROM big",
            "CALL every_id()",
            "SET SESSION sql_select_limit = 5",
            "UPDATE big SET id = id",
            "BEGIN",
        ] {
            assert_eq!(text_kind(other, SqlGrammar::MySql), TextKind::Other, "{other}");
        }
    }

    #[test]
    fn a_run_sets_the_limit_once_and_only_when_a_select_needs_it() {
        let editor = Some(SelectLimit::Editor(100));
        assert_eq!(
            run_wants(&["UPDATE t SET a = 1 WHERE id < 3", "SELECT ROW_COUNT()"]),
            editor
        );
        assert_eq!(
            run_wants(&["SET SESSION sql_select_limit = 5", "SELECT * FROM t"]),
            editor
        );
        assert_eq!(run_wants(&["INSERT INTO t VALUES ('long')", "SHOW WARNINGS"]), None);
        assert_eq!(run_wants(&["CALL every_id()", "BEGIN", "COMMIT"]), None);
        assert_eq!(run_wants(&[]), None);
        assert_eq!(
            run_wants(&["SELECT * FROM big", "SELECT * FROM big INTO OUTFILE '/tmp/big.csv'"]),
            Some(SelectLimit::Server)
        );
        assert_eq!(
            run_wants(&[r"INSERT INTO log VALUES ('C:\\tmp'); SELECT * FROM big INTO OUTFILE '/tmp/big.csv'"]),
            Some(SelectLimit::Server)
        );
    }

    #[test]
    fn only_a_lone_diagnostics_statement_runs_in_the_transaction_before_it() {
        for text in [
            "SHOW WARNINGS",
            "show errors limit 2",
            "SHOW COUNT(*) WARNINGS",
            "GET DIAGNOSTICS @n = NUMBER",
            "get current diagnostics condition 1 @m = MESSAGE_TEXT",
        ] {
            assert!(reads_diagnostics(text, SqlGrammar::MySql), "{text}");
        }
        for text in [
            "SELECT wr()",
            "SHOW TABLES",
            "SHOW WARNINGS; SELECT wr()",
            "SHOW WARNINGS /*!99999 ; SELECT wr() */",
            "SELECT @@warning_count",
            "SHOW 'x\\'; SELECT wr(); -- '",
            "SHOW /*M! WARNINGS */ TABLES WHERE wr() = 1",
            "SHOW /*!99999 WARNINGS */ TABLES WHERE wr() = 1",
            "GET DIAGNOSTICS CONDITION wr() @m = MESSAGE_TEXT",
        ] {
            assert!(!reads_diagnostics(text, SqlGrammar::MySql), "{text}");
        }
    }
}
