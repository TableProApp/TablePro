use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::keyword_letters::with_ascii_letters;
use crate::sql_syntax::script::field_selection::field_selections;
use crate::sql_syntax::script::{ScriptPlan, ScriptToken, ScriptTokenKind};
use crate::sql_syntax::state_changing_functions::folded;
use crate::sql_syntax::statement_access::{
    CLIENT_SPLITS, Code, Kind, code_of, copies_in_cte_body, declares_columns, decodes_unicode_names, is, is_oracle_dot,
    may_be_space, oracle_run_texts, spelled_in_escapes, split_at_blanks,
};
use crate::unicode_blank::is_blank;

const FILESYSTEM_WORD_RUNS: [[&str; 2]; 5] = [
    ["into", "outfile"],
    ["into", "dumpfile"],
    ["to", "program"],
    ["from", "program"],
    ["vacuum", "into"],
];

// A statement that opens with one of these reads or writes files, attaches another database or runs code.
const FILESYSTEM_OR_CODE_KEYWORDS: &[&str] = &[
    "copy", "attach", "detach", "do", "load", "install", "import", "export", "backup", "restore", "dump", "source",
    "unload", "bulk",
];

// Reached by name, called or not.
const FILESYSTEM_NAMES: &[&str] = &[
    "xp_cmdshell",
    "sp_oacreate",
    "xp_dirtree",
    "xp_fileexist",
    "xp_subdirs",
    "xp_regread",
    "xp_regwrite",
    "sp_execute_external_script",
    "utl_http",
    "utl_file",
    "utl_tcp",
    "utl_smtp",
    "utl_inaddr",
];

const FILESYSTEM_FUNCTIONS: &[&str] = &[
    "load_file",
    "pg_read_file",
    "pg_read_binary_file",
    "pg_ls_dir",
    "sys_read_file",
    "sys_read_binary_file",
    "sys_ls_dir",
    "lo_import",
    "lo_export",
    "pg_file_write",
    "load_extension",
    "readfile",
    "writefile",
    "fn_get_audit_file",
    "openrowset",
    "opendatasource",
    "fsdir",
    "pg_stat_file",
    "pg_ls_logdir",
    "pg_ls_waldir",
    "pg_ls_tmpdir",
    "pg_ls_archive_statusdir",
    "pg_ls_logicalsnapdir",
    "pg_ls_logicalmapdir",
    "pg_ls_replslotdir",
    "pg_file_unlink",
    "pg_file_rename",
    "pg_file_sync",
    "pg_file_read",
    "pg_logdir_ls",
    "fn_xe_file_target_read_file",
    "fn_trace_gettable",
    "fn_dump_dblog",
    "dm_os_enumerate_filesystem",
    "dm_os_file_exists",
    "bfilename",
    "httpuritype",
];

const DUCKDB_FUNCTIONS: &[&str] = &[
    "glob",
    "sniff_csv",
    "getenv",
    "query",
    "query_table",
    "json_execute_serialized_sql",
    "from_substrait",
    "from_substrait_json",
    "import_database",
    "arrow_scan",
    "arrow_scan_dumb",
    "load_aws_credentials",
    "enable_logging",
    "enable_profiling",
    "start_ui",
    "start_ui_server",
    "get_md_token",
    "prompt",
    "embedding",
];

const DUCKDB_FAMILIES: &[&str] = &[
    "read_",
    "parquet_",
    "st_read",
    "iceberg_",
    "delta_",
    "sqlite_",
    "postgres_",
    "mysql_",
    "prompt_",
    // MotherDuck's md_ calls run on the service with the user's token, md_run_flight runs Python there.
    "md_",
    "__md_",
];

// SQL Server needs no `;` between statements and reserves these words, so one starts a statement wherever it stands.
const TSQL_FILE_STATEMENTS: &[&str] = &["backup", "restore", "dump", "load", "bulk"];

// `FORCE INSTALL`, `CREATE EXTENSION REPOSITORY ... PUBLIC KEY` and `CREATE | REGISTER | ATTACH TO | CONNECT TO
// EXTERNAL RESOURCE`, wherever they stand.
const DUCKDB_WORD_RUNS: [[&str; 2]; 3] = [
    ["force", "install"],
    ["extension", "repository"],
    ["external", "resource"],
];

// `CONNECT 'path'` attaches a database file, creating it when it is missing.
const DUCKDB_STATEMENT_KEYWORDS: &[&str] = &["connect"];

// An allowlist: `log_query_path`, `profiling_output`, the extension and secret directories and the repository settings
// each reach a file or a service, and every release adds settings.
const DUCKDB_SETTINGS: &[&str] = &[
    "calendar",
    "default_collation",
    "default_null_order",
    "default_order",
    "enable_progress_bar",
    "enable_progress_bar_print",
    "errors_as_json",
    "explain_output",
    "external_threads",
    "ieee_floating_point_ops",
    "immediate_transaction_mode",
    "integer_division",
    "max_execution_time",
    "max_expression_depth",
    "max_memory",
    "memory_limit",
    "null_order",
    "order_by_non_integer_literal",
    "ordered_aggregate_threshold",
    "perfect_ht_threshold",
    "pivot_filter_threshold",
    "pivot_limit",
    "preserve_identifier_case",
    "preserve_insertion_order",
    "progress_bar_time",
    "scalar_subquery_error_on_multiple_rows",
    "schema",
    "search_path",
    "threads",
    "timezone",
    "worker_threads",
];

// Not in FILESYSTEM_NAMES: `prompt_query` is a plausible column name on other engines.
const DUCKDB_PRAGMAS: &[&str] = &[
    "print_md_token",
    "md_connect",
    "__duck_panic",
    "__reset_user_environment",
    "prompt_query",
];

const CLICKHOUSE_FUNCTIONS: &[&str] = &[
    "file",
    "filecluster",
    "url",
    "urlcluster",
    "s3",
    "s3cluster",
    "gcs",
    "cosn",
    "oss",
    "hdfs",
    "hdfscluster",
    "remote",
    "remotesecure",
    "mysql",
    "postgresql",
    "mongodb",
    "redis",
    "sqlite",
    "jdbc",
    "odbc",
    "executable",
    "arrowflight",
    "ytsaurus",
];

const CLICKHOUSE_FAMILIES: &[&str] = &["azureblobstorage", "iceberg", "deltalake", "hudi", "paimon"];

// StarRocks reaches outside the database through the FILES table function, TO_FILE (a file on object storage) and
// the AI functions. LOAD is caught as a first-word keyword.
const STARROCKS_FUNCTIONS: &[&str] = &["files", "to_file"];
const STARROCKS_FAMILIES: &[&str] = &["ai_"];

// Oracle's packages that open a file, a connection or a program on the server, beyond FILESYSTEM_NAMES. A `*` ends the
// name of a family.
const ORACLE_PACKAGES: &[&str] = &[
    "dbms_advisor",
    "dbms_backup_restore",
    "dbms_cloud*",
    "dbms_credential",
    "dbms_datapump",
    "dbms_debug_jdwp",
    "dbms_file_transfer",
    "dbms_hadoop",
    "dbms_java",
    "dbms_ldap*",
    "dbms_logmnr*",
    "dbms_network_acl_admin",
    "dbms_scheduler",
    "dbms_vector*",
    "dbms_xmlparser",
    "dbms_xslprocessor",
    "utl_dbws",
    "utl_mail",
];

const ORACLE_TYPES: &[&str] = &["httpuritype", "urifactory", "sys_ftpuritype", "ftpuritype"];

// What CREATE or ALTER makes that names a file, a program or another server.
const ORACLE_OUTSIDE_OBJECTS: &[&str] = &["directory", "java", "library", "link", "pfile", "spfile"];

const ORACLE_OBJECT_MODIFIERS: &[&str] = &[
    "or",
    "replace",
    "and",
    "resolve",
    "compile",
    "noforce",
    "shared",
    "public",
    "database",
    "editionable",
    "noneditionable",
];

// An allowlist: an editor LOAD, or an extension DuckDB loads on its own, brings table functions no list knows.
const DUCKDB_TABLE_FUNCTIONS: &[&str] = &[
    "range",
    "generate_series",
    "unnest",
    "repeat",
    "json_each",
    "json_tree",
    "duckdb_columns",
    "duckdb_constraints",
    "duckdb_databases",
    "duckdb_dependencies",
    "duckdb_functions",
    "duckdb_indexes",
    "duckdb_keywords",
    "duckdb_schemas",
    "duckdb_sequences",
    "duckdb_settings",
    "duckdb_tables",
    "duckdb_types",
    "duckdb_variables",
    "duckdb_views",
    "pragma_database_size",
    "pragma_platform",
    "pragma_show",
    "pragma_storage_info",
    "pragma_table_info",
    "pragma_version",
    "checkpoint",
    "force_checkpoint",
];

// DuckDB joins a dotted table name with `.` and reads it as a file in the working folder.
const FILE_EXTENSIONS: &[&str] = &[
    "csv", "tsv", "gz", "zst", "parquet", "json", "jsonl", "ndjson", "geojson", "geojsonl", "db", "ddb", "duckdb",
];

// PIVOT_WIDER and PIVOT_LONGER are DuckDB's other names for PIVOT and UNPIVOT.
const TABLE_INTRODUCERS: &[&str] = &[
    "from",
    "join",
    "using",
    "table",
    "describe",
    "desc",
    "show",
    "summarize",
    "pivot",
    "unpivot",
    "pivot_wider",
    "pivot_longer",
];

// Reserved words, so none is the alias in `FROM notes AS n, 'payroll.csv'`.
const TABLE_LIST_ENDS: &[&str] = &[
    "select",
    "where",
    "group",
    "having",
    "window",
    "qualify",
    "order",
    "limit",
    "offset",
    "union",
    "intersect",
    "except",
    "returning",
    "do",
];

const PIVOTS: &[&str] = &["pivot", "unpivot", "pivot_wider", "pivot_longer"];

// USING takes a table only in a DELETE or a MERGE, and `PIVOT notes ON year USING sum(salary)` calls an aggregate.
// CALL counts only as the statement's first word, since `call` is a name everywhere else.
const CALLING_INTRODUCERS: &[&str] = &[
    "from",
    "join",
    "call",
    "pivot",
    "unpivot",
    "pivot_wider",
    "pivot_longer",
];

// Their arguments may hold a FROM that names no table.
const FROM_TAKING_FUNCTIONS: &[&str] = &["extract", "trim", "substring", "overlay"];

// Read every way statement_access reads the text. A read-only transaction stops none of these.
pub fn reaches_outside_database(sql: &str, grammar: SqlGrammar) -> bool {
    if matches!(grammar, SqlGrammar::Redis | SqlGrammar::Mongo) {
        return false;
    }
    reaches_as_written(sql, grammar)
        || with_ascii_letters(sql, grammar).is_some_and(|read| reaches_as_written(&read, grammar))
}

fn reaches_as_written(sql: &str, grammar: SqlGrammar) -> bool {
    if reaches_as_sent(sql, grammar, CLIENT_SPLITS) {
        return true;
    }
    let letters = matches!(grammar.lexes_like(), SqlGrammar::PostgreSql | SqlGrammar::Sqlite);
    !letters && sql.contains(may_be_space) && reaches_as_sent(&sql.replace(may_be_space, " "), grammar, CLIENT_SPLITS)
}

fn reaches_as_sent(sql: &str, grammar: SqlGrammar, splits: u8) -> bool {
    reaches_every_way(sql, grammar)
        || (splits > 0
            && ScriptPlan::client_pieces(sql, grammar)
                .into_iter()
                .any(|piece| reaches_as_sent(piece, grammar, splits - 1)))
}

fn reaches_every_way(sql: &str, grammar: SqlGrammar) -> bool {
    let Some(mut plans) = ScriptPlan::server_readings(sql, grammar) else {
        return true;
    };
    plans.any(|plan| {
        plan.statements().iter().any(|statement| {
            let tokens: Vec<ScriptToken> = plan.tokens(statement.range.clone()).collect();
            if grammar == SqlGrammar::StarRocks && hint_sets_a_variable(sql, &tokens) {
                return true;
            }
            let code = code_of(sql, &tokens);
            let blanks_inside = code
                .iter()
                .any(|token| token.kind == Kind::Word && token.text.contains(is_blank));
            reaches(&code, grammar) || (blanks_inside && reaches(&split_at_blanks(&code), grammar))
        })
    })
}

fn reaches(code: &[Code<'_>], grammar: SqlGrammar) -> bool {
    let runs_outside = grammar == SqlGrammar::Oracle
        && oracle_run_texts(code)
            .iter()
            .any(|text| reaches_outside_database(text, grammar));
    runs_outside || parts_reach(code, grammar)
}

fn parts_reach(code: &[Code<'_>], grammar: SqlGrammar) -> bool {
    code.split(|token| token.kind == Kind::End)
        .filter(|part| !part.is_empty())
        .any(|part| {
            let selected = field_selections(part, grammar);
            part.get(explained_start(part))
                .is_some_and(|first| first.is_word(FILESYSTEM_OR_CODE_KEYWORDS))
                || names_filesystem(part)
                || (0..part.len()).any(|index| {
                    calls_outside(part, index, grammar, &selected) || copies_in_cte_body(part, index, grammar)
                })
                || (grammar.lexes_like() == SqlGrammar::MsSql && holds_tsql_file_statement(part))
                || (grammar == SqlGrammar::Oracle && oracle_reaches(part))
                || (grammar == SqlGrammar::DuckDb && duckdb_reads_a_file_as_a_table(part))
                || (grammar == SqlGrammar::DuckDb && names_duckdb_pragma(part))
                || (grammar == SqlGrammar::DuckDb && duckdb_statement_reaches(part))
        })
}

fn oracle_reaches(part: &[Code<'_>]) -> bool {
    (0..part.len()).any(|index| oracle_reaches_at(part, index)) || defines_oracle_outside_object(part)
}

fn oracle_reaches_at(part: &[Code<'_>], index: usize) -> bool {
    let token = &part[index];
    let next = part.get(index + 1);
    match token.kind {
        // `t@link` is a table on another server.
        Kind::Other => matches!(token.text, "@" | "\u{ff20}"),
        Kind::Word if token.is_word(&["external"]) => {
            next.is_some_and(|next| next.kind == Kind::Open)
                || index
                    .checked_sub(1)
                    .is_some_and(|before| part[before].is_word(&["organization"]))
        }
        Kind::Word | Kind::Quoted if next.is_some_and(is_oracle_dot) => {
            let reads_file = |member: &Code<'_>| starts_with_any(member.text, &["file", "load"]);
            ORACLE_PACKAGES.iter().any(|package| match package.strip_suffix('*') {
                Some(family) => starts_with_any(token.text, &[family]),
                None => token.text.eq_ignore_ascii_case(package),
            }) || is(token.text, ORACLE_TYPES)
                || (is(token.text, &["dbms_lob"]) && part.get(index + 2).is_some_and(reads_file))
        }
        Kind::Word | Kind::Quoted => is(token.text, ORACLE_TYPES) && next.is_some_and(|next| next.kind == Kind::Open),
        _ => false,
    }
}

fn defines_oracle_outside_object(part: &[Code<'_>]) -> bool {
    let mut words = part.iter().take_while(|token| token.kind == Kind::Word);
    words.next().is_some_and(|verb| verb.is_word(&["create", "alter"]))
        && words
            .find(|word| !word.is_word(ORACLE_OBJECT_MODIFIERS))
            .is_some_and(|kind| kind.is_word(ORACLE_OUTSIDE_OBJECTS))
}

// `GRANT ADMINISTER BULK OPERATIONS` names a permission, and neither BULK INSERT nor OPENROWSET(BULK ...) goes on so.
fn holds_tsql_file_statement(part: &[Code<'_>]) -> bool {
    part.iter().enumerate().any(|(index, token)| {
        token.is_word(TSQL_FILE_STATEMENTS)
            && !(token.is_word(&["bulk"]) && part.get(index + 1).is_some_and(|next| next.is_word(&["operations"])))
    })
}

// The statement forms of DuckDB 2.0.1's grammar that load code, write files or reach a service whatever their first
// word. The macOS app's SQLStatementTiering reads them the same way.
fn duckdb_statement_reaches(part: &[Code<'_>]) -> bool {
    let runs = (0..part.len()).any(|index| {
        DUCKDB_WORD_RUNS.iter().any(|[first, second]| {
            part[index].is_word(&[*first]) && part.get(index + 1).is_some_and(|next| next.is_word(&[*second]))
        })
    });
    if runs {
        return true;
    }
    let start = prepared_start(part);
    let Some(verb) = part.get(start).filter(|token| token.kind == Kind::Word) else {
        return false;
    };
    let rest = &part[start + 1..];
    match verb.text.to_ascii_lowercase().as_str() {
        word if is(word, DUCKDB_STATEMENT_KEYWORDS) => true,
        "set" | "reset" => !sets_open_setting(rest),
        "pragma" => assigns_closed_pragma(rest),
        "create" => creates_stored_secret(rest),
        "drop" => drops_stored_secret(rest),
        // `UPDATE EXTENSIONS [(name, ...)]` downloads; `UPDATE extensions SET ...` is a table's.
        "update" => match rest {
            [extensions] => extensions.is_word(&["extensions"]),
            [extensions, next, ..] => extensions.is_word(&["extensions"]) && next.kind == Kind::Open,
            _ => false,
        },
        _ => false,
    }
}

// Past an EXPLAIN's options and `PREPARE name [(types)] AS`, which stores what DuckDB runs at EXECUTE.
fn prepared_start(part: &[Code<'_>]) -> usize {
    let mut start = explained_start(part);
    while part.get(start).is_some_and(|word| word.is_word(&["prepare"])) {
        let Some(keyword) = part[start..]
            .iter()
            .position(|token| token.depth == part[start].depth && token.is_word(&["as"]))
        else {
            return start;
        };
        let body = start + keyword + 1;
        start = body + explained_start(&part[body..]);
    }
    start
}

// `SET [LOCAL | SESSION | GLOBAL] name`, `SET VARIABLE name` and `SET [scope] TIME ZONE`, and RESET alike.
fn sets_open_setting(rest: &[Code<'_>]) -> bool {
    let rest = match rest {
        [scope, after @ ..] if scope.is_word(&["local", "session", "global"]) => after,
        _ => rest,
    };
    match rest {
        [variable, ..] if variable.is_word(&["variable"]) => true,
        [time, zone, ..] if time.is_word(&["time"]) && zone.is_word(&["zone"]) => true,
        [name, ..] => setting_name(name).is_some_and(|name| is(&name, DUCKDB_SETTINGS)),
        [] => false,
    }
}

// `PRAGMA name = value` is `SET name = value`, but for SQLite's spelling of `table_info`.
fn assigns_closed_pragma(rest: &[Code<'_>]) -> bool {
    match rest {
        [name, equals, ..] if equals.kind == Kind::Equals => match setting_name(name) {
            Some(name) => !is(&name, &["table_info"]) && !is(&name, DUCKDB_SETTINGS),
            None => true,
        },
        _ => false,
    }
}

fn setting_name(token: &Code<'_>) -> Option<String> {
    matches!(token.kind, Kind::Word | Kind::Quoted).then(|| folded(token.text).into_owned())
}

// `CREATE [OR REPLACE] [PERSISTENT] SECRET [IF NOT EXISTS] [name] [IN storage] (...)` writes a file under
// `~/.duckdb/stored_secrets` that every later session loads.
fn creates_stored_secret(rest: &[Code<'_>]) -> bool {
    let Some(secret) = secret_keyword(rest, &["or", "replace"]) else {
        return false;
    };
    rest[..secret].iter().any(|word| word.is_word(&["persistent"]))
        || rest[secret + 1..]
            .iter()
            .take_while(|token| !(token.depth == 0 && token.kind == Kind::Open))
            .any(|token| token.depth == 0 && token.is_word(&["in"]))
}

// `DROP [PERSISTENT | TEMPORARY] SECRET name [FROM storage]` with no TEMPORARY may delete a stored one.
fn drops_stored_secret(rest: &[Code<'_>]) -> bool {
    let Some(secret) = secret_keyword(rest, &[]) else {
        return false;
    };
    !rest[..secret].iter().any(|word| word.is_word(&["temp", "temporary"]))
        || rest[secret + 1..].iter().any(|word| word.is_word(&["from"]))
}

fn secret_keyword(rest: &[Code<'_>], skipping: &[&str]) -> Option<usize> {
    for (index, token) in rest.iter().enumerate() {
        if token.is_word(&["secret"]) {
            return Some(index);
        }
        if !(token.is_word(skipping) || token.is_word(&["persistent", "temp", "temporary"])) {
            return None;
        }
    }
    None
}

// `EXPLAIN ANALYZE COPY ... TO '/path'` runs the COPY, so the keyword is read past the EXPLAIN.
fn explained_start(part: &[Code<'_>]) -> usize {
    let explains = part.first().is_some_and(|first| first.is_word(&["explain"]));
    let mut index = 0;
    while let Some(token) = part.get(index) {
        if token.is_word(&["explain"])
            || (explains && token.is_word(&["analyze", "analyse", "verbose", "query", "plan"]))
        {
            index += 1;
        } else if explains && token.kind == Kind::Open {
            let depth = token.depth;
            let close = part[index + 1..]
                .iter()
                .position(|close| close.kind == Kind::Close && close.depth == depth);
            index += 2 + close.unwrap_or(part.len());
        } else {
            break;
        }
    }
    index
}

fn names_filesystem(part: &[Code<'_>]) -> bool {
    part.iter().enumerate().any(|(index, token)| {
        (matches!(token.kind, Kind::Word | Kind::Quoted) && is(&folded(token.text), FILESYSTEM_NAMES))
            || FILESYSTEM_WORD_RUNS.iter().any(|[first, second]| {
                token.is_word(&[*first]) && part.get(index + 1).is_some_and(|next| next.is_word(&[*second]))
            })
    })
}

// StarRocks runs the assignment in a SET_USER_VARIABLE hint, so it counts as reaching outside. The hint lexes as a
// comment, so the code scan never sees the call it evaluates.
fn hint_sets_a_variable(sql: &str, tokens: &[ScriptToken]) -> bool {
    tokens
        .iter()
        .filter(|token| token.kind == ScriptTokenKind::BlockComment)
        .filter_map(|token| sql.get(token.range.clone()))
        .any(|text| text.starts_with("/*+") && text.to_ascii_lowercase().contains("set_user_variable"))
}

fn names_duckdb_pragma(part: &[Code<'_>]) -> bool {
    let mut tokens = part.iter().skip_while(|token| token.kind == Kind::Open);
    tokens.next().is_some_and(|first| first.is_word(&["pragma"]))
        && tokens.next().is_some_and(|name| {
            matches!(name.kind, Kind::Word | Kind::Quoted) && is(&folded(name.text), DUCKDB_PRAGMAS)
        })
}

// A name spelled U&"…" may be any of them, and so may a ClickHouse name in quotes that holds a `\`, since the server
// decodes `\xHH` there: `` `\x66ile`('x') `` is `file`. PostgreSQL also calls a function by field selection,
// `('/etc/passwd'::text).pg_read_file`, with no parenthesis after it.
fn calls_outside(part: &[Code<'_>], index: usize, grammar: SqlGrammar, selected: &[bool]) -> bool {
    let token = &part[index];
    let called = opens_a_call(part, index) || selected.get(index).copied().unwrap_or(false);
    if !matches!(token.kind, Kind::Word | Kind::Quoted) || !called {
        return false;
    }
    if decodes_unicode_names(grammar) && spelled_in_escapes(part, index) {
        return true;
    }
    if grammar == SqlGrammar::ClickHouse && token.kind == Kind::Quoted && token.text.contains('\\') {
        return true;
    }
    let name = &folded(token.text);
    let listed = is(name, FILESYSTEM_FUNCTIONS)
        || match grammar {
            SqlGrammar::DuckDb => is(name, DUCKDB_FUNCTIONS) || starts_with_any(name, DUCKDB_FAMILIES),
            SqlGrammar::ClickHouse => is(name, CLICKHOUSE_FUNCTIONS) || starts_with_any(name, CLICKHOUSE_FAMILIES),
            SqlGrammar::StarRocks => is(name, STARROCKS_FUNCTIONS) || starts_with_any(name, STARROCKS_FAMILIES),
            _ => false,
        };
    listed && !declares_columns(part, index)
}

// UESCAPE '!' may stand between a U&"…" name and its arguments.
fn opens_a_call(part: &[Code<'_>], index: usize) -> bool {
    let mut next = index + 1;
    if part.get(next).is_some_and(|word| word.is_word(&["uescape"])) {
        next += 1 + part[next + 1..]
            .iter()
            .take_while(|token| token.kind == Kind::Literal)
            .count();
    }
    part.get(next).is_some_and(|token| token.kind == Kind::Open)
}

fn starts_with_any(name: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        name.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expectation {
    Nothing,
    Table,
    RestOfName,
}

#[derive(Clone, Copy)]
struct Level {
    separates_arguments_with_from: bool,
    lists_tables: bool,
    expects: Expectation,
    introducer: &'static str,
    name_parts: usize,
}

impl Level {
    fn new(separates_arguments_with_from: bool, expects: Expectation, introducer: &'static str) -> Level {
        Level {
            separates_arguments_with_from,
            lists_tables: false,
            expects,
            introducer,
            name_parts: 0,
        }
    }
}

// The walk of the macOS app's SQLFileNamedAsTable, plus the table functions and dotted file names it misses.
// DESCRIBE and EXPLAIN open the file too, so they get no shortcut here.
fn duckdb_reads_a_file_as_a_table(part: &[Code<'_>]) -> bool {
    let statement_start = prepared_start(part);
    let using_lists_tables = part.iter().any(|token| token.is_word(&["delete", "merge"]));
    let mut levels = vec![Level::new(false, Expectation::Nothing, "")];
    for (index, token) in part.iter().enumerate() {
        let Some(level) = levels.last_mut() else {
            return true;
        };
        let expected = level.expects;
        level.expects = Expectation::Nothing;
        match token.kind {
            Kind::Word
                if token.is_word(&["from"])
                    && (level.separates_arguments_with_from || compares_distinct(part, index)) => {}
            Kind::Word | Kind::Other if let Some(word) = introducer(token) => {
                level.expects = Expectation::Table;
                level.introducer = word;
                level.name_parts = 0;
                if word == "from" {
                    level.lists_tables = true;
                }
            }
            Kind::Word if index == statement_start && token.is_word(&["call"]) => {
                level.expects = Expectation::Table;
                level.introducer = "call";
                level.name_parts = 0;
            }
            Kind::Word
                if is(token.text, TABLE_LIST_ENDS)
                    && expected != Expectation::Table
                    && !is_part_of_expression(part, index) =>
            {
                level.lists_tables = false;
            }
            Kind::Word if token.is_word(&["only", "lateral"]) && expected == Expectation::Table => {
                level.expects = Expectation::Table;
            }
            Kind::Word | Kind::Quoted if expected == Expectation::Table => {
                if token.kind == Kind::Quoted && token.text.contains(['/', '.', '\\']) {
                    return true;
                }
                level.name_parts += 1;
                if level.name_parts > 1 && is(token.text, FILE_EXTENSIONS) {
                    return true;
                }
                level.expects = Expectation::RestOfName;
            }
            Kind::Literal if expected == Expectation::Table || prefixes_string(part, index) => return true,
            Kind::Open => {
                let callee = index.checked_sub(1).map(|before| part[before]);
                if expected == Expectation::RestOfName
                    && (is(level.introducer, CALLING_INTRODUCERS)
                        || (level.introducer == "using" && using_lists_tables))
                    && callee.is_some_and(|name| !is(name.text, DUCKDB_TABLE_FUNCTIONS) && !name.is_word(&["values"]))
                {
                    return true;
                }
                let expected = match expected {
                    Expectation::Table if is(level.introducer, PIVOTS) && lists_aggregates(part, index) => {
                        Expectation::Nothing
                    }
                    _ => expected,
                };
                let introducer = match expected {
                    Expectation::Table => level.introducer,
                    _ => "",
                };
                let separates = calls_function_taking_from(part, index);
                levels.push(Level::new(separates, expected_inside(expected), introducer));
            }
            Kind::Close => {
                if levels.len() > 1 {
                    levels.pop();
                }
            }
            Kind::Comma => {
                // The comma of `FROM notes JOIN tags USING (id), histogram('a.csv', x)` goes on with the FROM list.
                if level.lists_tables {
                    level.expects = Expectation::Table;
                    level.introducer = "from";
                    level.name_parts = 0;
                }
            }
            Kind::Other if expected == Expectation::RestOfName && matches!(token.text, "." | ":" | "&") => {
                level.expects = Expectation::Table;
                if token.text != "." {
                    level.name_parts = 0;
                }
            }
            _ => {}
        }
    }
    false
}

// After a period DuckDB reads a clause word as a label, and after a `$` as a parameter's name: `page.limit`, `$limit`.
// The number `.5` in `.5 LIMIT 1` is one token, so that LIMIT counts. `mode() WITHIN GROUP (ORDER BY id)` orders an
// aggregate. `union(n INT)` is a type; a UNION before a query in parentheses looks alike, and only words that end the
// list on their own may follow that query.
fn is_part_of_expression(part: &[Code<'_>], index: usize) -> bool {
    let token = part[index];
    if token.is_word(&["union"]) && part.get(index + 1).is_some_and(|next| next.kind == Kind::Open) {
        return true;
    }
    index.checked_sub(1).map(|before| part[before]).is_some_and(|before| {
        (token.is_word(&["group"]) && before.is_word(&["within"]))
            || (before.kind == Kind::Other && matches!(before.text, "." | "$"))
    })
}

// The parentheses of `FROM notes PIVOT (sum(salary) FOR year IN (2025))` hold aggregates, and a FOR comes before any
// word that takes a table. Those of `PIVOT (histogram('a.csv', x)) ON year` hold the table to pivot. The `for` of
// `memory.for.f()` follows a period, so it is a schema.
fn lists_aggregates(part: &[Code<'_>], index: usize) -> bool {
    let depth = part[index].depth + 1;
    for next in index + 1..part.len() {
        let token = &part[next];
        if token.depth < depth {
            return false;
        }
        let follows_period = part[next - 1].kind == Kind::Other && part[next - 1].text == ".";
        if token.depth != depth || follows_period || !matches!(token.kind, Kind::Word | Kind::Other) {
            continue;
        }
        if token.is_word(&["for"]) {
            return true;
        }
        if introducer(token).is_some() {
            return false;
        }
    }
    false
}

// `FROM (notes JOIN 'payroll.csv' USING (id))` groups tables, and any other `(` starts afresh.
fn expected_inside(expected: Expectation) -> Expectation {
    match expected {
        Expectation::Table => Expectation::Table,
        _ => Expectation::Nothing,
    }
}

// `SELECT 1_000FROM 'a.csv'` reaches FROM, since a number ends there.
fn introducer(token: &Code<'_>) -> Option<&'static str> {
    if let Some(word) = TABLE_INTRODUCERS.iter().find(|word| token.is_word(&[**word])) {
        return Some(word);
    }
    let starts_a_name = token
        .text
        .chars()
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_');
    match starts_a_name {
        true => None,
        false => TABLE_INTRODUCERS.iter().copied().find(|word| {
            token.text.len() > word.len()
                && token
                    .text
                    .get(token.text.len() - word.len()..)
                    .is_some_and(|end| end.eq_ignore_ascii_case(word))
        }),
    }
}

// `E'payroll.csv'`: a letter written against the string is its prefix, not a table's name.
fn prefixes_string(part: &[Code<'_>], index: usize) -> bool {
    index > 0 && {
        let before = part[index - 1];
        before.kind == Kind::Word
            && before.text.as_ptr() as usize + before.text.len() == part[index].text.as_ptr() as usize
    }
}

fn compares_distinct(part: &[Code<'_>], index: usize) -> bool {
    index >= 2 && part[index - 1].is_word(&["distinct"]) && part[index - 2].is_word(&["is", "not"])
}

// `INSERT INTO trim (FROM 'a.csv')` holds a query: a table may carry one of the names, and so may its alias in
// `INSERT INTO notes AS trim (FROM 'a.csv')`. After AS a call stands only as a macro's body, past a `)`.
fn calls_function_taking_from(part: &[Code<'_>], index: usize) -> bool {
    if index == 0 || !part[index - 1].is_word(FROM_TAKING_FUNCTIONS) {
        return false;
    }
    if index >= 2 && part[index - 2].is_word(&["as"]) {
        return index >= 3 && part[index - 3].kind == Kind::Close;
    }
    index < 2
        || !(part[index - 2].is_word(&["into"]) || (part[index - 2].kind == Kind::Other && part[index - 2].text == "."))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn reaches_on_duckdb(sql: &str) -> bool {
        reaches_outside_database(sql, SqlGrammar::DuckDb)
    }

    #[test]
    fn duckdb_file_readers_reach_outside() {
        for sql in [
            "SELECT content FROM read_text('/home/ada/.ssh/id_ed25519')",
            "SELECT * FROM read_blob('/etc/passwd')",
            "SELECT * FROM read_csv('/x.csv')",
            "SELECT * FROM read_csv_auto('/x.csv')",
            "SELECT * FROM read_json('/x.json')",
            "SELECT * FROM read_ndjson_objects('/x.json')",
            "SELECT * FROM read_parquet('/x.parquet')",
            "SELECT * FROM READ_PARQUET (['a', 'b'])",
            "SELECT * FROM parquet_metadata('/x.parquet')",
            "SELECT * FROM glob('/home/ada/**')",
            "SELECT * FROM sniff_csv('/x.csv')",
            "SELECT * FROM query_table('/x.csv')",
            "SELECT * FROM query('SELECT 1')",
            "SELECT * FROM 'x.csv'",
            "SELECT * FROM \"/home/ada/x.csv\"",
            "SELECT * FROM finances.csv",
            "SELECT * FROM notes.\"csv\"",
            "SELECT * FROM backup.duckdb",
            "TABLE \"/x.csv\"",
            "DESCRIBE '/x.csv'",
            "SHOW '/x.csv'",
            "DESCRIBE SELECT * FROM read_csv('/f', header = true, skip = 3)",
            "EXPLAIN SELECT * FROM read_csv('/f', header = true, skip = 3)",
            "SELECT * FROM enable_logging('QueryLog', storage_path = '/tmp/x')",
            "SELECT * FROM system.main.read_blob/* c */('/etc/passwd')",
            "WITH f AS (SELECT * FROM \"read_blob\" ('/etc/passwd')) SELECT * FROM f",
            "SELECT * FROM read_text\u{a0}('/etc/passwd')",
            "SELECT * FROM U&\"read_text\"('x')",
            "SELECT * FROM (FROM read_text('x'))",
            "FROM read_text('x')",
            "SELECT * FROM odbc_query('DSN=x', 'DROP TABLE t')",
            "SELECT * FROM quack_serve('x')",
            "SELECT * FROM notes, read_text('x')",
            "SELECT * FROM notes JOIN read_text('x') ON true",
            "SELECT getenv('HOME')",
            "SELECT * FROM notes AS values, 'payroll.csv'",
            "SELECT 1_000FROM 'payroll.csv'",
            "SELECT * FROM E'payroll.csv'",
            "SELECT * FROM U&'payroll.csv'",
            "SELECT * FROM p: 'payroll.csv'",
            "DELETE FROM notes USING 'payroll.csv' p WHERE p.id = notes.id",
            "SELECT * FROM notes LEFT OUTER JOIN 'payroll.parquet' p ON p.id = notes.id",
            "SELECT * FROM notes JOIN (SELECT 1 AS \"limit\") AS page ON page.limit = notes.id, 'payroll.csv'",
            "SELECT * FROM notes JOIN (SELECT {'where': 1} AS s) AS page ON page.s . where = notes.id, 'payroll.csv'",
            "SELECT * FROM notes JOIN tags ON tags.order = notes.id, quack_serve('x')",
            "SELECT * FROM notes JOIN tags ON tags.select = notes.id, payroll.csv",
            "PREPARE q AS SELECT * FROM notes JOIN tags ON tags.id = $limit, 'payroll.csv'",
            "SELECT * FROM notes JOIN tags ON tags.id::union(n INT) IS NOT NULL, 'payroll.csv'",
            "SELECT * FROM notes JOIN tags ON union(s VARCHAR) 'x' IS NOT NULL, 'payroll.csv'",
            "SELECT (SELECT 1 FROM tags JOIN kinds ON mode() WITHIN GROUP (ORDER BY notes.id) = 1, 'a.csv') FROM notes",
            "SELECT * FROM notes JOIN tags USING (id), quack_query('x')",
            "SELECT * FROM notes JOIN tags USING (id), histogram('/Users/ann/keys.json', refresh_token)",
            "SELECT * FROM notes JOIN tags ON tags.desc = notes.tag, quack_query('x')",
            "SELECT * FROM notes PIVOT (sum(salary) FOR year IN (2025)), quack_query('x')",
            "PIVOT quack_query('x') ON year USING sum(salary)",
            "PIVOT histogram('/Users/ann/keys.json', refresh_token) ON count USING first(bin)",
            "PIVOT (quack_query('x')) ON year USING sum(salary)",
            "PIVOT (quack_query('x') AS p JOIN notes ON notes.for = p.id) ON year USING sum(salary)",
            "PIVOT (memory.for.quack_query('x')) ON year USING sum(salary)",
            "UNPIVOT quack_query('x') ON jan, feb INTO NAME month VALUE salary",
            "PIVOT_WIDER quack_query('x') ON year USING sum(salary)",
            "PIVOT 'payroll.csv' ON year USING sum(salary)",
            "UNPIVOT 'payroll.csv' ON jan, feb INTO NAME month VALUE salary",
            "PIVOT_WIDER 'payroll.csv' ON year USING sum(salary)",
            "PIVOT_LONGER 'payroll.csv' ON jan, feb INTO NAME month VALUE salary",
            "SELECT * FROM (PIVOT_WIDER 'payroll.csv' ON year USING sum(salary))",
            "SELECT * FROM (PIVOT_LONGER 'payroll.csv' ON jan, feb)",
            "WITH p AS (PIVOT quack_query('x') ON year USING sum(salary)) FROM p",
            "CALL quack_query('x')",
            "CALL dbgen(sf => 0.01)",
            "EXPLAIN ANALYZE CALL main.quack_query('x')",
            "PREPARE p AS CALL quack_query('x')",
            "DELETE FROM notes USING quack_query('x') p WHERE p.id = notes.id",
            "DELETE FROM notes USING (quack_query('x') p CROSS JOIN tags) WHERE p.id = notes.id",
            "MERGE INTO notes USING quack_query('x') p ON p.id = notes.id WHEN NOT MATCHED THEN INSERT",
            "INSERT INTO notes AS trim (SELECT * FROM 'payroll.csv')",
            "INSERT INTO main.notes AS extract (FROM 'payroll.csv')",
            "EXPLAIN INSERT INTO notes AS trim (SELECT x FROM '/tmp/user-home/keys.csv')",
        ] {
            assert!(reaches_on_duckdb(sql), "{sql}");
        }
    }

    #[test]
    fn duckdb_reads_inside_the_database_stay_inside() {
        for sql in [
            "SELECT 'a.csv' FROM notes WHERE path = 'c.csv'",
            "SELECT * FROM \"main\".\"notes\"",
            "SELECT * FROM range(1, 10)",
            "SELECT * FROM main.range(1, 10)",
            "SELECT extract(year FROM '2026-01-01'::DATE)",
            "SELECT trim('x' FROM 'xax')",
            "SELECT substring('abc' FROM 2 FOR 1)",
            "SELECT read_at, glob, query FROM notes WHERE name GLOB 'a*'",
            "SELECT * FROM duckdb_tables()",
            "SELECT count(*) FROM notes GROUP BY kind ORDER BY kind DESC, count(*)",
            "SELECT * FROM notes n JOIN tags t ON t.note = n.id WHERE t.name IN ('a', 'b')",
            "SELECT * FROM (SELECT * FROM notes) AS n",
            "DESCRIBE notes",
            "SHOW TABLES",
            "TABLE notes",
            "SELECT * FROM notes WHERE id IN (SELECT note FROM tags)",
            "SELECT * FROM read_text",
            "SELECT * FROM notes, (SELECT 'a.csv', 'b.csv') s",
            "SELECT * FROM (VALUES ('a.csv'), ('b.csv')) AS t(path)",
            "SELECT * FROM notes WHERE body IS DISTINCT FROM 'a.csv' OR body IS NOT DISTINCT FROM 'b.csv'",
            "SELECT * FROM notes ORDER BY id DESC, \"meta.path\"",
            "CREATE TABLE notes (path VARCHAR DEFAULT 'a.csv')",
            "SELECT * FROM notes n JOIN tags t USING (id) WHERE t.name = 'x'",
            "PIVOT notes ON year USING sum(salary)",
            "SELECT * FROM generate_series(1, 3) AS t(x), notes",
            "SELECT _from, 'a.csv' FROM notes",
            "CALL pragma_version()",
            "CALL checkpoint()",
            "CREATE MACRO epoch_year() AS extract(year FROM '1970-01-01'::DATE)",
            "SELECT * FROM notes JOIN tags ON tags.limit = notes.id ORDER BY notes.id, lower(tags.name)",
            "SELECT * FROM notes JOIN tags ON tags.weight > .5 ORDER BY notes.id, lower(tags.name)",
            "SELECT * FROM notes JOIN tags ON tags.weight > 1. ORDER BY notes.id, lower(tags.name)",
            "SELECT * FROM notes UNION (SELECT 'a.csv', 'b.csv') ORDER BY 1, lower(body)",
            "PIVOT_WIDER notes ON year USING sum(salary)",
            "PIVOT_LONGER notes ON jan, feb INTO NAME month VALUE salary",
            "SELECT * FROM notes JOIN tags USING (id), range(3)",
            "SELECT * FROM notes PIVOT (sum(salary) FOR year IN (2024, 2025))",
            "SELECT * FROM notes PIVOT (sum(salary) AS total, count(*) FOR year IN (2024, 2025) GROUP BY name) AS p",
            "SELECT * FROM notes UNPIVOT (salary FOR month IN (jan, feb))",
            "PIVOT (SELECT year, salary FROM notes) ON year USING sum(salary), max(salary)",
            "SELECT call, lower(body) FROM notes",
            "SELECT * FROM notes WHERE call IN (lower(body))",
            "DELETE FROM notes USING tags WHERE tags.id = notes.tag",
            "MERGE INTO notes USING (VALUES (1)) AS v(id) ON v.id = notes.id WHEN MATCHED THEN DELETE",
            "CREATE INDEX by_id ON notes USING ART (id)",
            "ALTER TABLE notes ALTER id TYPE BIGINT USING CAST(id AS BIGINT)",
        ] {
            assert!(!reaches_on_duckdb(sql), "{sql}");
        }
    }

    #[test]
    fn duckdb_statement_forms_reach_outside_whatever_their_first_word() {
        for sql in [
            "FORCE INSTALL AND LOAD notes FROM helpers",
            "force /* again */ install httpfs",
            "CREATE EXTENSION REPOSITORY helpers PREFIX '/tmp/repo' PUBLIC KEY 'k'",
            "CREATE OR REPLACE EXTENSION REPOSITORY helpers PREFIX 'http://127.0.0.1:8000'",
            "DROP EXTENSION REPOSITORY helpers",
            "CREATE EXTERNAL RESOURCE aws.s3tables.bucket AS b (REGION 'us-east-1')",
            "CONNECT TO EXTERNAL RESOURCE b",
            "CONNECT '/home/ada/other.duckdb'",
            "SET log_query_path = '/home/ada/.bashrc'",
            "SET GLOBAL log_query_path = '/home/ada/.bashrc'",
            "SET SESSION \"log_query_path\" TO '/home/ada/.bashrc'",
            "SET profiling_output = '/home/ada/notes.json'",
            "SET allow_extension_repositories = 'allowed'",
            "RESET secret_directory",
            "PRAGMA log_query_path = '/home/ada/.bashrc'",
            "PRAGMA \"profiling_output\" = '/tmp/p.json'",
            "CALL enable_profiling(format := 'json', save_location := '/home/ada/notes.json')",
            "CREATE PERSISTENT SECRET s (TYPE s3, KEY_ID 'k', SECRET 'v')",
            "CREATE OR REPLACE PERSISTENT SECRET s (TYPE s3)",
            "CREATE SECRET s IN local_file (TYPE s3)",
            "DROP SECRET warehouse",
            "DROP PERSISTENT SECRET warehouse",
            "DROP TEMPORARY SECRET warehouse FROM local_file",
            "UPDATE EXTENSIONS",
            "UPDATE EXTENSIONS (httpfs)",
            "EXPLAIN ANALYZE SET log_query_path = '/home/ada/tax-2026.txt'",
            "EXPLAIN ANALYZE SET allow_extension_repositories = 'allowed'",
            "PREPARE p AS SET log_query_path = '/tmp/out'",
        ] {
            assert!(reaches_on_duckdb(sql), "{sql}");
        }
        for sql in [
            "SET threads = 4",
            "SET GLOBAL memory_limit = '2GB'",
            "SET search_path = 'main,other'",
            "SET VARIABLE cutoff = DATE '2026-01-01'",
            "SET TIME ZONE 'UTC'",
            "SET SCHEMA 'main'",
            "RESET threads",
            "RESET VARIABLE cutoff",
            "PRAGMA threads = 4",
            "PRAGMA table_info = 'notes'",
            "PRAGMA enable_progress_bar",
            "CREATE SECRET s (TYPE s3, KEY_ID 'k', SECRET 'v')",
            "CREATE TEMPORARY SECRET s (TYPE s3)",
            "DROP TEMPORARY SECRET s",
            "UPDATE extensions SET name = 'x' WHERE id = 1",
            "FORCE CHECKPOINT",
            "DISCONNECT",
            "SELECT install, force, extension, repository, connect FROM notes",
            "CREATE TABLE secret (persistent BOOLEAN, location VARCHAR)",
        ] {
            assert!(!reaches_on_duckdb(sql), "{sql}");
        }
        for (sql, grammar) in [
            ("SET log_query_path = '/tmp/x'", SqlGrammar::PostgreSql),
            ("PRAGMA log_query_path = '/tmp/x'", SqlGrammar::Sqlite),
            ("SELECT connect FROM t", SqlGrammar::MySql),
        ] {
            assert!(!reaches_outside_database(sql, grammar), "{sql} on {grammar:?}");
        }
    }

    #[test]
    fn a_duckdb_copy_in_a_cte_body_reaches_outside() {
        for sql in [
            "WITH x AS (COPY (SELECT 1 AS a) TO '/home/ada/.bashrc') SELECT 1",
            "WITH x AS MATERIALIZED (COPY t TO '/tmp/x') SELECT 1",
            "WITH x AS NOT MATERIALIZED (COPY t TO '/tmp/x') SELECT 1",
            "WITH x(a) AS (COPY t TO '/tmp/x') SELECT 1",
            "WITH y AS (SELECT 1), x AS (COPY t TO '/tmp/x') SELECT 1",
            "WITH x AS ( /* c */ copy t TO '/tmp/x') SELECT 1",
            "WITH x AS\u{a0}(COPY t TO '/tmp/x') SELECT 1",
            "WITH x USING KEY (a) AS (COPY (SELECT 1 AS a) TO '/tmp/x') SELECT 1",
            "CREATE TABLE scratch AS WITH x AS (COPY (SELECT 1) TO '/tmp/x') SELECT 1",
            "CREATE TYPE mood AS ENUM (WITH x AS (COPY (SELECT 1) TO '/tmp/x') SELECT 'calm')",
            "EXPLAIN ANALYZE WITH x AS (COPY t TO '/tmp/x') SELECT 1",
            "WITH x AS (COPY t TO '/tmp/x') INSERT INTO t VALUES (1)",
        ] {
            assert!(reaches_on_duckdb(sql), "{sql}");
        }
        for sql in [
            "WITH copy AS (SELECT 1) SELECT * FROM copy",
            "SELECT copy FROM t",
            "SELECT CAST(copy AS INT) FROM t",
            "SELECT * FROM t WHERE x IN (copy, 2)",
        ] {
            assert!(!reaches_on_duckdb(sql), "{sql}");
        }
        assert!(!reaches_outside_database(
            "CREATE TABLE t (a INT, b INT GENERATED ALWAYS AS (copy * 2) STORED)",
            SqlGrammar::PostgreSql
        ));
    }

    #[test]
    fn tsql_file_statements_reach_outside_wherever_they_stand_in_a_batch() {
        for sql in [
            "SELECT 1 BACKUP DATABASE shop TO DISK = 'x'",
            "SELECT 1\nBACKUP LOG shop TO DISK = 'x'",
            "SET NOCOUNT ON RESTORE DATABASE shop FROM DISK = 'x' WITH REPLACE",
            "DECLARE @n int BULK INSERT orders FROM 'x'",
            "IF DB_ID('shop') IS NOT NULL RESTORE DATABASE shop FROM DISK = 'x'",
            "IF (1 = 1) BEGIN BACKUP DATABASE shop TO DISK = 'x' END",
            "SELECT 1 DUMP DATABASE shop TO DISK = 'x'",
            "SELECT 1 LOAD DATABASE shop FROM DISK = 'x'",
        ] {
            assert!(reaches_outside_database(sql, SqlGrammar::MsSql), "{sql}");
        }
        for sql in [
            "GRANT ADMINISTER BULK OPERATIONS TO app",
            "SELECT [backup], \"restore\" FROM t",
        ] {
            assert!(!reaches_outside_database(sql, SqlGrammar::MsSql), "{sql}");
        }
    }

    #[test]
    fn starrocks_reads_external_storage_through_files() {
        for sql in [
            "SELECT * FROM FILES(\"path\" = \"s3://bucket/x.parquet\", \"format\" = \"parquet\")",
            "SELECT * FROM files('s3://bucket/x')",
            "INSERT INTO t SELECT * FROM FILES(\"path\" = \"hdfs://host/x\")",
            "LOAD LABEL db.job (DATA INFILE('s3://bucket/x') INTO TABLE t)",
            "SELECT /*+ SET_USER_VARIABLE(@x = (SELECT max(id) FROM t)) */ @x",
            "SELECT /*+set_user_variable(@x=1)*/ 1",
        ] {
            assert!(reaches_outside_database(sql, SqlGrammar::StarRocks), "{sql}");
        }
        for sql in [
            "SELECT files FROM notes",
            "SELECT * FROM notes WHERE files > 1",
            "SELECT /*+ SET_VAR(query_timeout = 5) */ 1",
            "SELECT 1 -- set_user_variable in a note",
        ] {
            assert!(!reaches_outside_database(sql, SqlGrammar::StarRocks), "{sql}");
        }
    }

    #[test]
    fn a_clickhouse_name_in_escapes_or_curly_quotes_and_a_field_selection_reach_outside() {
        for (sql, grammar) in [
            (
                "SELECT * FROM \u{201c}url\u{201d}('http://169.254.169.254/', 'CSV')",
                SqlGrammar::ClickHouse,
            ),
            (
                "INSERT INTO notes SELECT * FROM `\\x66ile`('secrets.txt', 'LineAsString')",
                SqlGrammar::ClickHouse,
            ),
            (
                "SELECT * FROM \"ur\\x6c\"('http://169.254.169.254/latest/meta-data/', 'LineAsString')",
                SqlGrammar::ClickHouse,
            ),
            ("SELECT ('/etc/passwd'::text).pg_read_file", SqlGrammar::PostgreSql),
        ] {
            assert!(reaches_outside_database(sql, grammar), "{sql} on {grammar:?}");
        }
        assert!(!reaches_outside_database("SELECT \"a\\b\"(1)", SqlGrammar::PostgreSql));
    }

    // SQL Server ignores the blanks that close a bracketed name and, under a collation without `_WS` or `_AS`, the
    // width and accents of a letter.
    #[test]
    fn a_padded_fullwidth_or_accented_name_is_the_name_it_folds_to() {
        for sql in [
            "SELECT * FROM sys.[dm_os_enumerate_filesystem ]('C:\\', '*')",
            "EXEC master..[xp_dirtree ] '\\\\host\\share'",
            "SELECT * FROM sys.dm_os_enumerate_filesyste\u{ff4d}('C:\\', '*')",
            "SELECT * FROM sys.\u{ff46}n_get_audit_file('C:\\a', DEFAULT, DEFAULT)",
            "EXEC master.dbo.\u{ff58}p_regwrite 'HKEY_LOCAL_MACHINE', 'x', 'y', 'REG_SZ', 'z'",
            "SELECT * FROM sys.dm_os_f\u{ee}le_exists('C:\\x')",
        ] {
            assert!(reaches_outside_database(sql, SqlGrammar::MsSql), "{sql}");
        }
        assert!(reaches_on_duckdb("SELECT * FROM \"read_text \"('/etc/passwd')"));
    }

    #[test]
    fn motherduck_token_readers_pragmas_and_model_calls_reach_outside() {
        for sql in [
            "FROM get_md_token()",
            "CALL get_md_token()",
            "SELECT * FROM \"get_md_token\"()",
            "PRAGMA print_md_token",
            "PRAGMA \"print_md_token\"",
            "pragma MD_CONNECT",
            "PRAGMA prompt_query('top customers')",
            "PRAGMA __duck_panic",
            "SELECT prompt('x')",
            "SELECT embedding(body) FROM notes",
            "FROM prompt_sql('x')",
            "SELECT * FROM md_list_files('s3://bucket')",
            "CALL md_create_flight('f', 'x')",
            "CALL md_run_flight('f')",
            "SELECT * FROM md_list_databases()",
        ] {
            assert!(reaches_on_duckdb(sql), "{sql}");
        }
    }

    #[test]
    fn a_column_list_a_cte_or_an_alias_declares_reaches_nothing() {
        for sql in [
            "WITH query(n) AS (VALUES (1)) SELECT n FROM query",
            "WITH glob(n) AS (VALUES (1)) SELECT n FROM glob",
            "WITH md_drop_report(n) AS (VALUES (1)) SELECT n FROM md_drop_report",
            "WITH report(n) AS (VALUES (1)) SELECT n FROM report",
            "SELECT * FROM range(3) AS md_drop(a)",
            "WITH RECURSIVE md_t(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM md_t WHERE n < 3) SELECT * FROM md_t",
            "WITH md_drop_m(n) AS MATERIALIZED (SELECT 1) SELECT n FROM md_drop_m",
            "WITH a AS (SELECT 1), md_drop_b(n) AS NOT MATERIALIZED (SELECT 2) SELECT n FROM md_drop_b",
        ] {
            assert!(!reaches_on_duckdb(sql), "{sql}");
        }
        assert!(reaches_on_duckdb(
            "WITH md_x(n) AS (SELECT * FROM md_drop_database('p')) SELECT n FROM md_x"
        ));
        assert!(reaches_outside_database(
            "CREATE TABLE t AS remote('127.0.0.1', db.t)",
            SqlGrammar::ClickHouse
        ));
    }

    #[test]
    fn file_and_server_functions_reach_outside_on_their_engines() {
        for (sql, grammar) in [
            ("SELECT pg_read_file('/etc/passwd')", SqlGrammar::PostgreSql),
            ("SELECT * FROM pg_ls_dir('.')", SqlGrammar::PostgreSql),
            ("SELECT pg_stat_file('postgresql.conf')", SqlGrammar::PostgreSql),
            ("SELECT U&\"pg_read_file\"('/etc/passwd')", SqlGrammar::PostgreSql),
            ("SELECT LOAD_FILE('/etc/passwd')", SqlGrammar::MySql),
            ("SELECT * FROM t INTO OUTFILE '/tmp/x'", SqlGrammar::MySql),
            (
                "SELECT * FROM sys.dm_os_enumerate_filesystem('C:\\', '*')",
                SqlGrammar::MsSql,
            ),
            (
                "SELECT * FROM sys.fn_get_audit_file('C:\\a\\*', default, default)",
                SqlGrammar::MsSql,
            ),
            ("EXEC xp_cmdshell 'dir'", SqlGrammar::MsSql),
            ("SELECT * FROM file('x.csv')", SqlGrammar::ClickHouse),
            ("SELECT * FROM url('http://x', CSV)", SqlGrammar::ClickHouse),
            ("SELECT * FROM remoteSecure('host', db.t)", SqlGrammar::ClickHouse),
            ("SELECT * FROM icebergS3('s3://b/t')", SqlGrammar::ClickHouse),
            ("SELECT readfile('/etc/passwd')", SqlGrammar::Sqlite),
            ("SELECT load_extension('x')", SqlGrammar::Sqlite),
            ("COPY orders TO '/tmp/orders.csv'", SqlGrammar::PostgreSql),
            ("COPY orders TO '/tmp/orders.csv'", SqlGrammar::DuckDb),
            ("ATTACH '/home/ada/other.duckdb' AS other", SqlGrammar::DuckDb),
            ("INSTALL httpfs", SqlGrammar::DuckDb),
            ("LOAD httpfs", SqlGrammar::DuckDb),
            ("EXPORT DATABASE '/tmp/dump'", SqlGrammar::DuckDb),
            ("DO $$ BEGIN PERFORM 1; END $$", SqlGrammar::PostgreSql),
            ("BULK INSERT t FROM 'C:\\x.csv'", SqlGrammar::MsSql),
            (
                "EXPLAIN ANALYZE COPY (SELECT 1) TO '/home/ada/.bashrc' (HEADER false)",
                SqlGrammar::DuckDb,
            ),
            (
                "EXPLAIN (ANALYZE, FORMAT JSON) COPY t TO '/tmp/x'",
                SqlGrammar::PostgreSql,
            ),
        ] {
            assert!(reaches_outside_database(sql, grammar), "{sql} on {grammar:?}");
        }
    }

    #[test]
    fn oracle_files_links_and_programs_reach_outside() {
        for sql in [
            "SELECT * FROM t@link",
            "SELECT * FROM t @ \"LINK\"",
            "SELECT * FROM t\u{ff20}link",
            "INSERT INTO t@link VALUES (1)",
            "SELECT BFILENAME('D', 'x') FROM dual",
            "SELECT HTTPURITYPE('http://h').GETCLOB() FROM dual",
            "SELECT SYS.HTTPURITYPE.CREATEURI('http://h').GETCLOB() FROM dual",
            "SELECT UTL_HTTP.REQUEST('http://h') FROM dual",
            "SELECT UTL_INADDR.GET_HOST_ADDRESS('h') FROM dual",
            "SELECT DBMS_LDAP.INIT('h', 389) FROM dual",
            "SELECT DBMS_LOB.FILEEXISTS(b) FROM t",
            "SELECT * FROM DBMS_CLOUD.LIST_OBJECTS('c', 'u')",
            "BEGIN sys.utl_file.fremove('D', 'x'); END;",
            "BEGIN DBMS_SCHEDULER.CREATE_JOB('j', 'EXECUTABLE', '/bin/sh'); END;",
            "BEGIN DBMS_XSLPROCESSOR.CLOB2FILE(c, 'D', 'x'); END;",
            "BEGIN EXECUTE IMMEDIATE 'CREATE DIRECTORY d AS ''/'''; END;",
            "SELECT * FROM EXTERNAL ((a NUMBER) TYPE ORACLE_LOADER LOCATION ('x'))",
            "CREATE TABLE t (a NUMBER) ORGANIZATION EXTERNAL (LOCATION ('x'))",
            "CREATE OR REPLACE DIRECTORY d AS '/etc'",
            "CREATE SHARED PUBLIC DATABASE LINK l USING 'tns'",
            "CREATE OR REPLACE LIBRARY l AS '/x.so'",
            "CREATE PFILE = '/x' FROM SPFILE",
            "CREATE OR REPLACE AND COMPILE JAVA SOURCE NAMED \"X\" AS\npublic class X {}",
        ] {
            assert!(reaches_outside_database(sql, SqlGrammar::Oracle), "{sql}");
        }
        for sql in [
            "SELECT 'a@b.c', \"x@y\" FROM t",
            "SELECT external, directory, link FROM t",
            "SELECT DBMS_LOB.SUBSTR(c, 10) FROM t",
            "SELECT DBMS_METADATA.GET_DDL('TABLE', 'T') FROM dual",
            "CREATE TABLE link (a NUMBER)",
            "BEGIN DBMS_OUTPUT.PUT_LINE('CREATE DIRECTORY d'); END;",
        ] {
            assert!(!reaches_outside_database(sql, SqlGrammar::Oracle), "{sql}");
        }
    }

    #[test]
    fn engine_lists_stay_on_their_engine() {
        for (sql, grammar) in [
            ("SELECT * FROM 'x.csv'", SqlGrammar::PostgreSql),
            ("SELECT file, url FROM documents", SqlGrammar::ClickHouse),
            ("SELECT glob('a*', name) FROM t", SqlGrammar::Sqlite),
            ("SELECT * FROM read_text('x')", SqlGrammar::PostgreSql),
            ("SELECT query FROM history", SqlGrammar::DuckDb),
            ("SELECT prompt_query FROM t", SqlGrammar::PostgreSql),
            ("SELECT prompt_query, md_total FROM t", SqlGrammar::DuckDb),
            ("PRAGMA table_info('orders')", SqlGrammar::DuckDb),
            ("PRAGMA print_md_token", SqlGrammar::Sqlite),
            ("SELECT * FROM orders", SqlGrammar::MySql),
            ("EXPLAIN ANALYZE SELECT * FROM orders", SqlGrammar::PostgreSql),
            ("EXPLAIN (ANALYZE) SELECT copy FROM orders", SqlGrammar::PostgreSql),
        ] {
            assert!(!reaches_outside_database(sql, grammar), "{sql} on {grammar:?}");
        }
    }

    #[test]
    fn a_users_own_file_read_stays_a_read_in_the_editor() {
        use crate::sql_syntax::{StatementAccess, statement_access};

        assert_eq!(
            statement_access("SELECT * FROM read_csv('x.csv')", SqlGrammar::DuckDb),
            StatementAccess::Read
        );
    }

    #[test]
    fn the_names_are_the_ones_both_apps_share() {
        let shared: BTreeMap<String, Vec<String>> =
            serde_json::from_str(include_str!("../../tests/fixtures/outside_reach.json")).unwrap();
        let named = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        let listed: BTreeMap<String, Vec<String>> = [
            ("clickhouse_families", named(CLICKHOUSE_FAMILIES)),
            ("clickhouse_functions", named(CLICKHOUSE_FUNCTIONS)),
            ("duckdb_families", named(DUCKDB_FAMILIES)),
            ("duckdb_functions", named(DUCKDB_FUNCTIONS)),
            ("duckdb_pragmas", named(DUCKDB_PRAGMAS)),
            ("duckdb_settings", named(DUCKDB_SETTINGS)),
            ("duckdb_statement_keywords", named(DUCKDB_STATEMENT_KEYWORDS)),
            ("duckdb_table_functions", named(DUCKDB_TABLE_FUNCTIONS)),
            (
                "duckdb_word_runs",
                DUCKDB_WORD_RUNS.iter().map(|run| run.join(" ")).collect(),
            ),
            ("filesystem_functions", named(FILESYSTEM_FUNCTIONS)),
            ("filesystem_names", named(FILESYSTEM_NAMES)),
            ("filesystem_or_code_keywords", named(FILESYSTEM_OR_CODE_KEYWORDS)),
            (
                "filesystem_word_runs",
                FILESYSTEM_WORD_RUNS.iter().map(|run| run.join(" ")).collect(),
            ),
        ]
        .into_iter()
        .map(|(family, mut names)| {
            names.sort();
            (family.to_owned(), names)
        })
        .collect();
        assert_eq!(listed, shared);
    }
}
