//! The words each engine will not read as a plain name.
//!
//! PostgreSQL's reserved and type-or-function categories, the reserved
//! words of MySQL 8.4 and MariaDB, the T-SQL reserved keywords and all
//! of SQLite's keywords. ClickHouse reserves nothing, so its list holds
//! the words its parser takes as a clause, an operator or a literal
//! wherever they stand. DuckDB's are the `reserved` and `type_function`
//! words of its `duckdb_keywords()`. CQL's is `reserved_keywords.txt` from
//! the Apache Cassandra 5.0 jar. Oracle's were probed on 23ai: the words it
//! refuses as a bare column or table, and those such as SYSTIMESTAMP that it
//! reads as something else than the column of that name.

use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::mongo;

const POSTGRESQL: &str = "
    ALL ANALYSE ANALYZE AND ANY ARRAY AS ASC ASYMMETRIC AUTHORIZATION BINARY BOTH CASE CAST CHECK COLLATE
    COLLATION COLUMN CONCURRENTLY CONSTRAINT CREATE CROSS CURRENT_CATALOG CURRENT_DATE CURRENT_ROLE
    CURRENT_SCHEMA CURRENT_TIME CURRENT_TIMESTAMP CURRENT_USER DEFAULT DEFERRABLE DESC DISTINCT DO ELSE END
    EXCEPT FALSE FETCH FOR FOREIGN FREEZE FROM FULL GRANT GROUP HAVING ILIKE IN INITIALLY INNER INTERSECT
    INTO IS ISNULL JOIN LATERAL LEADING LEFT LIKE LIMIT LOCALTIME LOCALTIMESTAMP NATURAL NOT NOTNULL NULL
    OFFSET ON ONLY OR ORDER OUTER OVERLAPS PLACING PRIMARY REFERENCES RETURNING RIGHT SELECT SESSION_USER
    SIMILAR SOME SYMMETRIC SYSTEM_USER TABLE TABLESAMPLE THEN TO TRAILING TRUE UNION UNIQUE USER USING
    VARIADIC VERBOSE WHEN WHERE WINDOW WITH
";

const MYSQL: &str = "
    ACCESSIBLE ADD ALL ALTER ANALYZE AND AS ASC ASENSITIVE BEFORE BETWEEN BIGINT BINARY BLOB BOTH BY CALL
    CASCADE CASE CHANGE CHAR CHARACTER CHECK COLLATE COLUMN CONDITION CONSTRAINT CONTINUE CONVERT CREATE
    CROSS CUBE CUME_DIST CURRENT_DATE CURRENT_ROLE CURRENT_TIME CURRENT_TIMESTAMP CURRENT_USER CURSOR
    DATABASE DATABASES DAY_HOUR DAY_MICROSECOND DAY_MINUTE DAY_SECOND DEC DECIMAL DECLARE DEFAULT DELAYED
    DELETE DELETE_DOMAIN_ID DENSE_RANK DESC DESCRIBE DETERMINISTIC DISTINCT DISTINCTROW DIV DOUBLE
    DO_DOMAIN_IDS DROP DUAL EACH ELSE ELSEIF EMPTY ENCLOSED ESCAPED EXCEPT EXISTS EXIT EXPLAIN FALSE FETCH
    FIRST_VALUE FLOAT FLOAT4 FLOAT8 FOR FORCE FOREIGN FROM FULLTEXT FUNCTION GENERAL GENERATED GET GRANT
    GROUP GROUPING GROUPS HAVING HIGH_PRIORITY HOUR_MICROSECOND HOUR_MINUTE HOUR_SECOND IF IGNORE
    IGNORE_DOMAIN_IDS IGNORE_SERVER_IDS IN INDEX INFILE INNER INOUT INSENSITIVE INSERT INT INT1 INT2 INT3
    INT4 INT8 INTEGER INTERSECT INTERVAL INTO IO_AFTER_GTIDS IO_BEFORE_GTIDS IS ITERATE JOIN JSON_TABLE KEY
    KEYS KILL LAG LAST_VALUE LATERAL LEAD LEADING LEAVE LEFT LIKE LIMIT LINEAR LINES LOAD LOCALTIME
    LOCALTIMESTAMP LOCK LONG LONGBLOB LONGTEXT LOOP LOW_PRIORITY MASTER_BIND MASTER_HEARTBEAT_PERIOD
    MASTER_SSL_VERIFY_SERVER_CERT MATCH MAXVALUE MEDIUMBLOB MEDIUMINT MEDIUMTEXT MIDDLEINT
    MINUTE_MICROSECOND MINUTE_SECOND MOD MODIFIES NATURAL NOT NO_WRITE_TO_BINLOG NTH_VALUE NTILE NULL
    NUMERIC OF OFFSET ON OPTIMIZE OPTIMIZER_COSTS OPTION OPTIONALLY OR ORDER OUT OUTER OUTFILE OVER
    PAGE_CHECKSUM PARALLEL PARSE_VCOL_EXPR PARTITION PERCENT_RANK PRECISION PRIMARY PROCEDURE PURGE QUALIFY
    RANGE RANK READ READS READ_WRITE REAL RECURSIVE REFERENCES REF_SYSTEM_ID REGEXP RELEASE RENAME REPEAT
    REPLACE REQUIRE RESIGNAL RESTRICT RETURN RETURNING REVOKE RIGHT RLIKE ROW ROWS ROW_NUMBER SCHEMA SCHEMAS
    SECOND_MICROSECOND SELECT SENSITIVE SEPARATOR SET SHOW SIGNAL SLOW SMALLINT SPATIAL SPECIFIC SQL
    SQLEXCEPTION SQLSTATE SQLWARNING SQL_BIG_RESULT SQL_CALC_FOUND_ROWS SQL_SMALL_RESULT SSL STARTING
    STATS_AUTO_RECALC STATS_PERSISTENT STATS_SAMPLE_PAGES STORED STRAIGHT_JOIN SYSTEM TABLE TABLESAMPLE
    TERMINATED THEN TINYBLOB TINYINT TINYTEXT TO TRAILING TRIGGER TRUE UNDO UNION UNIQUE UNLOCK UNSIGNED
    UPDATE USAGE USE USING UTC_DATE UTC_TIME UTC_TIMESTAMP VALUES VARBINARY VARCHAR VARCHARACTER VARYING
    VIRTUAL WHEN WHERE WHILE WINDOW WITH WRITE XOR YEAR_MONTH ZEROFILL
";

const SQLITE: &str = "
    ABORT ACTION ADD AFTER ALL ALTER ALWAYS ANALYZE AND AS ASC ATTACH AUTOINCREMENT BEFORE BEGIN BETWEEN BY
    CASCADE CASE CAST CHECK COLLATE COLUMN COMMIT CONFLICT CONSTRAINT CREATE CROSS CURRENT CURRENT_DATE
    CURRENT_TIME CURRENT_TIMESTAMP DATABASE DEFAULT DEFERRABLE DEFERRED DELETE DESC DETACH DISTINCT DO DROP
    EACH ELSE END ESCAPE EXCEPT EXCLUDE EXCLUSIVE EXISTS EXPLAIN FAIL FILTER FIRST FOLLOWING FOR FOREIGN
    FROM FULL GENERATED GLOB GROUP GROUPS HAVING IF IGNORE IMMEDIATE IN INDEX INDEXED INITIALLY INNER INSERT
    INSTEAD INTERSECT INTO IS ISNULL JOIN KEY LAST LEFT LIKE LIMIT MATCH MATERIALIZED NATURAL NO NOT NOTHING
    NOTNULL NULL NULLS OF OFFSET ON OR ORDER OTHERS OUTER OVER PARTITION PLAN PRAGMA PRECEDING PRIMARY QUERY
    RAISE RANGE RECURSIVE REFERENCES REGEXP REINDEX RELEASE RENAME REPLACE RESTRICT RETURNING RIGHT ROLLBACK
    ROW ROWS SAVEPOINT SELECT SET TABLE TEMP TEMPORARY THEN TIES TO TRANSACTION TRIGGER UNBOUNDED UNION
    UNIQUE UPDATE USING VACUUM VALUES VIEW VIRTUAL WHEN WHERE WINDOW WITH WITHOUT
";

const MSSQL: &str = "
    ADD ALL ALTER AND ANY AS ASC AUTHORIZATION BACKUP BEGIN BETWEEN BREAK BROWSE BULK BY CASCADE CASE CHECK
    CHECKPOINT CLOSE CLUSTERED COALESCE COLLATE COLUMN COMMIT COMPUTE CONSTRAINT CONTAINS CONTAINSTABLE
    CONTINUE CONVERT CREATE CROSS CURRENT CURRENT_DATE CURRENT_TIME CURRENT_TIMESTAMP CURRENT_USER CURSOR
    DATABASE DBCC DEALLOCATE DECLARE DEFAULT DELETE DENY DESC DISK DISTINCT DISTRIBUTED DOUBLE DROP DUMP
    ELSE END ERRLVL ESCAPE EXCEPT EXEC EXECUTE EXISTS EXIT EXTERNAL FETCH FILE FILLFACTOR FOR FOREIGN
    FREETEXT FREETEXTTABLE FROM FULL FUNCTION GOTO GRANT GROUP HAVING HOLDLOCK IDENTITY IDENTITYCOL
    IDENTITY_INSERT IF IN INDEX INNER INSERT INTERSECT INTO IS JOIN KEY KILL LEFT LIKE LINENO LOAD MERGE
    NATIONAL NOCHECK NONCLUSTERED NOT NULL NULLIF OF OFF OFFSETS ON OPEN OPENDATASOURCE OPENQUERY OPENROWSET
    OPENXML OPTION OR ORDER OUTER OVER PERCENT PIVOT PLAN PRECISION PRIMARY PRINT PROC PROCEDURE PUBLIC
    RAISERROR READ READTEXT RECONFIGURE REFERENCES REPLICATION RESTORE RESTRICT RETURN REVERT REVOKE RIGHT
    ROLLBACK ROWCOUNT ROWGUIDCOL RULE SAVE SCHEMA SECURITYAUDIT SELECT SEMANTICKEYPHRASETABLE
    SEMANTICSIMILARITYDETAILSTABLE SEMANTICSIMILARITYTABLE SESSION_USER SET SETUSER SHUTDOWN SOME STATISTICS
    SYSTEM_USER TABLE TABLESAMPLE TEXTSIZE THEN TO TOP TRAN TRANSACTION TRIGGER TRUNCATE TRY_CONVERT TSEQUAL
    UNION UNIQUE UNPIVOT UPDATE UPDATETEXT USE USER VALUES VARYING VIEW WAITFOR WHEN WHERE WHILE WITH WITHIN
    WRITETEXT
";

const CLICKHOUSE: &str = "
    ALL AND ANTI ANY ARRAY AS ASC ASOF BETWEEN BY CASE CAST CROSS DESC DISTINCT ELSE END EXCEPT EXISTS FALSE
    FINAL FORMAT FROM FULL GLOBAL GROUP HAVING ILIKE IN INF INNER INTERSECT INTERVAL INTO IS JOIN LEFT LIKE
    LIMIT NAN NOT NULL OFFSET ON ONLY OR ORDER OUTER PASTE PREWHERE QUALIFY RIGHT SAMPLE SELECT SEMI
    SETTINGS THEN TO TOP TRUE UNION USING WHEN WHERE WINDOW WITH
";

const DUCKDB: &str = "
    ALL ANALYSE ANALYZE AND ANTI ANY ARRAY AS ASC ASOF ASYMMETRIC AT AUTHORIZATION BINARY BOTH BY CASE CAST
    CHECK COLLATE COLLATION COLUMN COLUMNS CONCURRENTLY CONSTRAINT CREATE CROSS DEFAULT DEFERRABLE DESC
    DESCRIBE DISTINCT DO ELSE END EXCEPT FALSE FETCH FOR FOREIGN FREEZE FROM FULL GENERATED GLOB GROUP
    HAVING ILIKE IN INITIALLY INNER INTERSECT INTO IS ISNULL JOIN LAMBDA LATERAL LEADING LEFT LIKE LIMIT MAP
    NATURAL NOT NOTNULL NULL OFFSET ON ONLY OR ORDER OUTER OVERLAPS PIVOT PIVOT_LONGER PIVOT_WIDER PLACING
    POSITIONAL PRIMARY QUALIFY REFERENCES RETURNING RIGHT SELECT SEMI SHOW SIMILAR SOME STRUCT SUMMARIZE
    SYMMETRIC TABLE TABLESAMPLE THEN TO TRAILING TRUE TRY_CAST UNION UNIQUE UNPACK UNPIVOT USING VARIADIC
    VERBOSE WHEN WHERE WINDOW WITH
";

const CQL: &str = "
    ADD ALLOW ALTER AND APPLY ASC AUTHORIZE BATCH BEGIN BY COLUMNFAMILY CREATE DELETE DESC DESCRIBE DROP
    ENTRIES EXECUTE FROM FULL GRANT IF IN INDEX INFINITY INSERT INTO IS KEYSPACE LIMIT MATERIALIZED MODIFY
    NAN NORECURSIVE NOT NULL OF ON OR ORDER PRIMARY RENAME REVOKE SCHEMA SELECT SET TABLE TO TOKEN TRUNCATE
    UNLOGGED UPDATE USE USING VIEW WHERE WITH
";

// Of SQLite's keywords, those its parser reads as a column's or a table's name: the ones that fall back to an
// identifier, INDEXED, the join words, and FILTER, OVER and WINDOW, which its tokenizer reads as names where no window
// follows. Measured on SQLite 3.54.
const SQLITE_NAMES: &str = "
    ABORT ACTION AFTER ALWAYS ANALYZE ASC ATTACH BEFORE BEGIN BY CASCADE CAST COLUMN CONFLICT CROSS CURRENT
    CURRENT_DATE CURRENT_TIME CURRENT_TIMESTAMP DATABASE DEFERRED DESC DETACH DO EACH END EXCLUDE EXCLUSIVE EXPLAIN
    FAIL FILTER FIRST FOLLOWING FOR FULL GENERATED GLOB GROUPS IF IGNORE IMMEDIATE INDEXED INITIALLY INNER INSTEAD KEY
    LAST LEFT LIKE MATCH MATERIALIZED NATURAL NO NULLS OF OFFSET OTHERS OUTER OVER PARTITION PLAN PRAGMA PRECEDING
    QUERY RAISE RANGE RECURSIVE REGEXP REINDEX RELEASE RENAME REPLACE RESTRICT RIGHT ROLLBACK ROW ROWS SAVEPOINT TEMP
    TEMPORARY TIES TRIGGER UNBOUNDED VACUUM VIEW VIRTUAL WINDOW WITH WITHOUT
";

// Of DuckDB's listed words, those it takes as a column's or a table's name. Measured on DuckDB 1.5.4.
const DUCKDB_NAMES: &str = "COLUMNS GENERATED MAP STRUCT TRY_CAST";

const ORACLE: &str = "
    ACCESS ADD ALL ALTER AND ANY AS ASC AUDIT BETWEEN BINARY_DOUBLE_INFINITY BINARY_DOUBLE_NAN
    BINARY_FLOAT_INFINITY BINARY_FLOAT_NAN BY CHAR CHECK CLUSTER COLUMN COMMENT COMPRESS CONNECT
    CONNECT_BY_ISCYCLE CONNECT_BY_ISLEAF CONNECT_BY_ROOT CREATE CURRENT CURRENT_DATE CURRENT_TIMESTAMP
    DATE DBTIMEZONE DECIMAL DEFAULT DELETE DESC DISTINCT DROP ELSE EXCEPT EXCLUSIVE EXISTS FILE FLOAT
    FOR FROM GRANT GROUP HAVING IDENTIFIED IMMEDIATE IN INCREMENT INDEX INITIAL INSERT INTEGER INTERSECT
    INTO IS LEVEL LIKE LOCALTIMESTAMP LOCK LONG MAXEXTENTS MINUS MLSLABEL MODE MODIFY NOAUDIT NOCOMPRESS
    NOT NOWAIT NULL NUMBER OF OFFLINE ON ONLINE OPTION OR ORA_INVOKING_USER ORA_INVOKING_USERID ORDER
    PCTFREE PRIOR PUBLIC RAW RENAME RESOURCE REVOKE ROW ROWID ROWNUM ROWS SELECT SESSION SESSIONTIMEZONE
    SET SHARE SIZE SMALLINT START SUCCESSFUL SYNONYM SYSDATE SYSTIMESTAMP TABLE THEN TO TRIGGER UID
    UNION UNIQUE UPDATE USER VALIDATE VALUES VARCHAR VARCHAR2 VIEW WHENEVER WHERE WITH
";

fn listed(names: &str, word: &str) -> bool {
    names
        .split_ascii_whitespace()
        .any(|name| name.eq_ignore_ascii_case(word))
}

impl SqlGrammar {
    /// Whether `name` reads as the same identifier written without
    /// quotes.
    ///
    /// PostgreSQL folds an unquoted name to lower case, so a capital
    /// changes the name there.
    pub fn is_bare_identifier(self, name: &str) -> bool {
        if self == Self::Redis {
            // A Redis argument is bare until a blank or a quote.
            return !name.is_empty() && !name.contains([' ', '\t', '\n', '\r', '"', '\'', '\\']);
        }
        if self == Self::Mongo {
            // A shell object key needs no quotes when it is a JavaScript
            // name.
            let mut chars = name.chars();
            return chars.next().is_some_and(mongo::is_name_start) && chars.all(mongo::is_name_part);
        }
        let mut chars = name.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        let letter = |c: char| match self {
            Self::ClickHouse | Self::Cql | Self::Oracle => c.is_ascii_alphabetic(),
            _ => c.is_alphabetic(),
        };
        // A CQL or Oracle name starts with a letter, never an underscore.
        let start = letter(first)
            || (first == '_' && !matches!(self, Self::Cql | Self::Oracle))
            || (self.lexes_like() == Self::MsSql && first == '#');
        let part = |c: char| {
            letter(c)
                || c.is_ascii_digit()
                || c == '_'
                || (c == '$' && !matches!(self, Self::ClickHouse | Self::Cql))
                || (self.lexes_like() == Self::MsSql && matches!(c, '#' | '@'))
                || (self == Self::Oracle && c == '#')
        };
        let folds = match self.lexes_like() {
            _ if self.folds_to_upper_case() => name.chars().any(char::is_lowercase),
            Self::PostgreSql | Self::Cql => name.chars().any(char::is_uppercase),
            _ => false,
        };
        start && chars.all(part) && !folds && !self.is_reserved(name)
    }

    pub(crate) fn is_reserved(self, word: &str) -> bool {
        self.reserved_words()
            .split_ascii_whitespace()
            .any(|reserved| reserved.eq_ignore_ascii_case(word))
    }

    // Whether `word`, written bare, can name a column in a column definition. ClickHouse takes every word its list
    // holds there, measured on 26.8.
    pub fn can_name_column(self, word: &str) -> bool {
        self == Self::ClickHouse || self.can_name_table(word)
    }

    // Whether `word`, written bare, can name a table where a statement reads one, as in `FROM filter f`.
    pub fn can_name_table(self, word: &str) -> bool {
        !self.is_reserved(word) || self.takes_keyword_as_name(word)
    }

    // A word the grammar lists that the engine still reads as a name, though it may also start a clause elsewhere.
    pub fn takes_keyword_as_name(self, word: &str) -> bool {
        match self {
            Self::Sqlite => listed(SQLITE_NAMES, word),
            Self::DuckDb => listed(DUCKDB_NAMES, word),
            _ => false,
        }
    }

    pub(crate) fn reserved_words(self) -> &'static str {
        match self {
            Self::PostgreSql
            | Self::CockroachDb
            | Self::KingbaseEs
            | Self::Trino
            | Self::Snowflake
            | Self::CloudflareR2Sql => POSTGRESQL,
            Self::MySql | Self::StarRocks | Self::BigQuery => MYSQL,
            Self::Sqlite => SQLITE,
            Self::MsSql | Self::Hana => MSSQL,
            Self::ClickHouse => CLICKHOUSE,
            Self::DuckDb => DUCKDB,
            Self::Cql => CQL,
            Self::Oracle => ORACLE,
            Self::Redis
            | Self::Mongo
            | Self::Surreal
            | Self::Cypher
            | Self::Etcd
            | Self::Elasticsearch
            | Self::Influx
            | Self::Typesense => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_list_is_upper_case_sorted_and_listed_once() {
        for grammar in SqlGrammar::SQL {
            let words: Vec<&str> = grammar.reserved_words().split_ascii_whitespace().collect();
            for pair in words.windows(2) {
                assert!(pair[0] < pair[1], "{} before {} for {grammar:?}", pair[0], pair[1]);
            }
            for word in words {
                assert_eq!(word, word.to_ascii_uppercase(), "{grammar:?}");
            }
        }
    }

    #[test]
    fn column_names_are_each_engines_own_keywords_sorted_once() {
        for (grammar, names) in [(SqlGrammar::Sqlite, SQLITE_NAMES), (SqlGrammar::DuckDb, DUCKDB_NAMES)] {
            let names: Vec<&str> = names.split_ascii_whitespace().collect();
            for pair in names.windows(2) {
                assert!(pair[0] < pair[1], "{} before {}", pair[0], pair[1]);
            }
            for name in names {
                assert!(grammar.is_reserved(name), "{name} for {grammar:?}");
            }
        }
    }

    #[test]
    fn a_column_may_take_a_keyword_its_engine_reads_as_a_name() {
        assert!(SqlGrammar::Sqlite.can_name_column("key"));
        assert!(SqlGrammar::Sqlite.can_name_column("left"));
        assert!(SqlGrammar::PostgreSql.can_name_column("final"));
        assert!(SqlGrammar::PostgreSql.can_name_column("update"));
        assert!(SqlGrammar::PostgreSql.can_name_column("key"));

        for word in ["filter", "over", "window", "column", "like", "if"] {
            assert!(SqlGrammar::Sqlite.can_name_column(word), "{word}");
        }
        for word in ["map", "struct", "generated"] {
            assert!(SqlGrammar::DuckDb.can_name_column(word), "{word}");
        }
        for word in ["like", "select", "from", "where"] {
            assert!(SqlGrammar::ClickHouse.can_name_column(word), "{word}");
        }

        for word in ["filter", "window", "left", "indexed", "offset", "natural"] {
            assert!(SqlGrammar::Sqlite.can_name_table(word), "{word}");
        }
        for word in ["map", "struct", "columns", "generated", "try_cast"] {
            assert!(SqlGrammar::DuckDb.can_name_table(word), "{word}");
        }
        assert!(!SqlGrammar::Sqlite.can_name_table("select"));
        assert!(!SqlGrammar::PostgreSql.can_name_table("window"));

        assert!(!SqlGrammar::Sqlite.can_name_column("table"));
        assert!(!SqlGrammar::DuckDb.can_name_column("column"));
        assert!(!SqlGrammar::PostgreSql.can_name_column("like"));
        assert!(!SqlGrammar::Sqlite.can_name_column("primary"));
        assert!(!SqlGrammar::PostgreSql.can_name_column("select"));
        assert!(!SqlGrammar::MySql.can_name_column("key"));
    }

    #[test]
    fn plain_names_stay_bare() {
        for grammar in SqlGrammar::SQL {
            let stored = |name: &str| match grammar.folds_to_upper_case() {
                true => name.to_uppercase(),
                false => name.to_owned(),
            };
            assert!(grammar.is_bare_identifier(&stored("users")), "{grammar:?}");
            assert!(grammar.is_bare_identifier(&stored("order_items_2")), "{grammar:?}");
            assert_eq!(
                grammar.is_bare_identifier(&stored("_draft")),
                !matches!(grammar, SqlGrammar::Cql | SqlGrammar::Oracle),
                "{grammar:?}"
            );
        }
        assert!(SqlGrammar::PostgreSql.is_bare_identifier("đơn_hàng"));
        assert!(SqlGrammar::MySql.is_bare_identifier("Users"));
        assert!(SqlGrammar::MsSql.is_bare_identifier("#scratch"));
        assert!(
            SqlGrammar::DuckDb.is_bare_identifier("Users"),
            "DuckDB matches a name in any case"
        );
    }

    #[test]
    fn an_oracle_name_is_bare_only_as_it_is_stored() {
        for name in ["ORDERS", "A$B#2", "BEGIN", "FUNCTION", "TIMESTAMP"] {
            assert!(SqlGrammar::Oracle.is_bare_identifier(name), "{name}");
        }
        for name in [
            "orders", "Orders", "$A", "#A", "ĐƠN", "A@B", "NUMBER", "LEVEL", "SYSDATE", "ROWNUM",
        ] {
            assert!(!SqlGrammar::Oracle.is_bare_identifier(name), "{name}");
        }
    }

    #[test]
    fn a_cql_name_is_lower_case_ascii_and_not_a_keyword() {
        assert!(SqlGrammar::Cql.is_bare_identifier("count"));
        assert!(
            SqlGrammar::Cql.is_bare_identifier("text"),
            "a type name is not reserved"
        );
        for name in ["Users", "đơn", "a$b", "keyspace", "token", "allow"] {
            assert!(!SqlGrammar::Cql.is_bare_identifier(name), "{name}");
        }
    }

    #[test]
    fn a_function_name_the_editor_completes_stays_bare() {
        for grammar in [SqlGrammar::PostgreSql, SqlGrammar::MySql, SqlGrammar::ClickHouse] {
            assert!(grammar.is_bare_identifier("count"), "{grammar:?}");
        }
        assert!(SqlGrammar::ClickHouse.is_bare_identifier("engine"));
    }

    #[test]
    fn names_that_read_differently_bare_need_quotes() {
        for grammar in SqlGrammar::SQL {
            assert!(!grammar.is_bare_identifier(""), "{grammar:?}");
            assert!(!grammar.is_bare_identifier("order items"), "{grammar:?}");
            assert!(!grammar.is_bare_identifier("2fa"), "{grammar:?}");
            assert!(!grammar.is_bare_identifier("order"), "{grammar:?}");
            assert!(!grammar.is_bare_identifier("a-b"), "{grammar:?}");
        }
        assert!(!SqlGrammar::PostgreSql.is_bare_identifier("Users"));
        assert!(!SqlGrammar::ClickHouse.is_bare_identifier("đơn"));
        assert!(!SqlGrammar::ClickHouse.is_bare_identifier("a$b"));
    }

    #[test]
    fn reserved_words_the_editor_does_not_complete_need_quotes() {
        for grammar in SqlGrammar::SQL {
            assert!(!grammar.is_bare_identifier("to"), "{grammar:?}");
            assert!(!grammar.is_bare_identifier("TO"), "{grammar:?}");
        }
        assert!(!SqlGrammar::MsSql.is_bare_identifier("user"));
        assert!(!SqlGrammar::PostgreSql.is_bare_identifier("user"));
        assert!(!SqlGrammar::PostgreSql.is_bare_identifier("current_date"));
        for word in ["rank", "range", "interval", "condition", "groups", "rows", "system"] {
            assert!(!SqlGrammar::MySql.is_bare_identifier(word), "{word}");
        }
        assert!(!SqlGrammar::Sqlite.is_bare_identifier("current_timestamp"));
        assert!(!SqlGrammar::ClickHouse.is_bare_identifier("nan"));
        assert!(!SqlGrammar::DuckDb.is_bare_identifier("qualify"));
        assert!(!SqlGrammar::DuckDb.is_bare_identifier("map"));
    }
}
