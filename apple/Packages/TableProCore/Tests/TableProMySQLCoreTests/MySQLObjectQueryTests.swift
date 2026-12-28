import Foundation
import Testing

@testable import TableProMySQLCore

struct MySQLObjectQueryTests {
    @Test("A backtick a combining mark follows is still doubled", arguments: ["\u{301}", "\u{200C}", "\u{FE0F}"])
    func backtickBeforeMarkIsDoubled(mark: String) {
        let quoted = MySQLObjectQueries.quoteIdentifier("t`\(mark);DROP DATABASE prod;#")
        #expect(Array(quoted.unicodeScalars) == Array("`t``\(mark);DROP DATABASE prod;#`".unicodeScalars))
    }

    @Test("The DDL statement is schema-qualified")
    func routineDefinitionIsQualified() {
        let sql = MySQLObjectQueries.routineDefinition(kind: "PROCEDURE", schema: "analytics", name: "cleanup")
        #expect(sql == "SHOW CREATE PROCEDURE `analytics`.`cleanup`")
    }

    /// Unqualified, the server resolves the name against the session database, so browsing one
    /// database and opening another's routine returned a different routine's body.
    @Test("A nil schema is the only case that falls back to an unqualified name")
    func unqualifiedOnlyWithoutSchema() {
        let sql = MySQLObjectQueries.routineDefinition(kind: "FUNCTION", schema: nil, name: "f")
        #expect(sql == "SHOW CREATE FUNCTION `f`")
    }

    @Test("The parameter read excludes a function's return row and keeps declaration order")
    func parameterReadSkipsOrdinalZero() {
        let sql = MySQLObjectQueries.routineParameters(schema: "app", exactSchema: false)
        #expect(sql.contains("FROM information_schema.PARAMETERS"))
        #expect(sql.contains("SPECIFIC_SCHEMA = 'app'"))
        #expect(sql.contains("ORDINAL_POSITION > 0"))
        #expect(sql.hasSuffix("ORDER BY SPECIFIC_SCHEMA, ROUTINE_TYPE, SPECIFIC_NAME, ORDINAL_POSITION"))
    }

    /// MySQL 5.6.51 refills `PARAMETERS` for every row of a correlated subquery: 11.1 s for 300
    /// routines with 3,000 on the server, where the two reads apart took 0.1 s.
    @Test("The routine list reads no second catalog")
    func routineListHasNoParameterSubquery() {
        let sql = MySQLObjectQueries.routineList(schema: "app", exactSchema: false)
        #expect(sql.contains("FROM information_schema.ROUTINES"))
        #expect(!sql.contains("PARAMETERS"))
        #expect(!sql.contains("GROUP_CONCAT"))
        #expect(!sql.uppercased().contains(" JOIN "))
    }

    /// MariaDB lists a package as `PACKAGE` and `PACKAGE BODY` rows, and `SHOW CREATE FUNCTION`
    /// answers either with 1305.
    @Test("The routine list keeps standalone procedures and functions only")
    func routineListLeavesOutPackages() {
        let sql = MySQLObjectQueries.routineList(schema: "app", exactSchema: false)
        #expect(sql.contains("ROUTINE_TYPE IN ('PROCEDURE', 'FUNCTION')"))
    }

    /// Measured on MySQL 5.6.51 and MariaDB 10.6.28 under `lower_case_table_names = 0`: a read of
    /// `casedb` answered about `CASEDB` too.
    @Test("An exact read compares the schema as bytes beside the plain comparison")
    func exactSchemaAddsAByteComparison() {
        let reads = [
            ("ROUTINE_SCHEMA", MySQLObjectQueries.routineList(schema: "casedb", exactSchema: true)),
            ("SPECIFIC_SCHEMA", MySQLObjectQueries.routineParameters(schema: "casedb", exactSchema: true)),
            ("EVENT_SCHEMA", MySQLObjectQueries.eventList(schema: "casedb", exactSchema: true)),
            ("ROUTINE_SCHEMA", MySQLObjectQueries.routineCreationSettings(
                schema: "casedb", name: "f", kind: "FUNCTION", exactSchema: true
            )),
            ("EVENT_SCHEMA", MySQLObjectQueries.eventCreationSettings(schema: "casedb", name: "e", exactSchema: true)),
        ]
        for (column, sql) in reads {
            #expect(sql.contains("\(column) = 'casedb' AND CAST(\(column) AS BINARY) = CAST('casedb' AS BINARY)"))
        }
    }

    @Test("A read that is not exact keeps the plain comparison alone")
    func plainSchemaHasNoByteComparison() {
        let reads = [
            MySQLObjectQueries.routineList(schema: "casedb", exactSchema: false),
            MySQLObjectQueries.routineParameters(schema: "casedb", exactSchema: false),
            MySQLObjectQueries.eventList(schema: "casedb", exactSchema: false),
            MySQLObjectQueries.routineCreationSettings(schema: "casedb", name: "f", kind: "FUNCTION", exactSchema: false),
            MySQLObjectQueries.eventCreationSettings(schema: "casedb", name: "e", exactSchema: false),
        ]
        for sql in reads {
            #expect(sql.contains("= 'casedb'"))
            #expect(!sql.contains("BINARY"))
        }
    }

    @Test("The byte comparison escapes its literal")
    func exactSchemaEscapesTheLiteral() {
        let sql = MySQLObjectQueries.routineList(schema: #"it's\"#, exactSchema: true)
        #expect(sql.contains(#"CAST('it''s\\' AS BINARY)"#))
    }

    @Test("Both trigger scopes come from one builder")
    func triggerScopesShareOneQuery() {
        let all = MySQLObjectQueries.triggerList(schema: "app", table: nil)
        let one = MySQLObjectQueries.triggerList(schema: "app", table: "orders")
        #expect(!all.contains("EVENT_OBJECT_TABLE ="))
        #expect(one.contains("EVENT_OBJECT_TABLE = 'orders'"))
        #expect(all.contains("ACTION_CONDITION"))
        #expect(all.contains("DEFINER"))
    }

    /// Dropping DEFINER or the WHEN clause produces something that looks runnable and is not the
    /// trigger the server holds.
    @Test("The assembled statement keeps the definer and the when clause")
    func triggerStatementKeepsDefinerAndCondition() {
        let statement = MySQLObjectQueries.triggerStatement(
            name: "audit", table: "orders", schema: "app",
            timing: "BEFORE", event: "INSERT", orientation: "ROW",
            condition: "NEW.total > 0", definer: "root@localhost"
        )
        #expect(statement.contains("DEFINER = `root`@`localhost`"))
        #expect(statement.contains("WHEN (NEW.total > 0)"))
        #expect(statement.contains("`app`.`audit`"))
        #expect(statement.contains("ON `app`.`orders`"))
        #expect(statement.contains("FOR EACH ROW"))
    }

    @Test("Catalog text that is none of a trigger clause's keywords goes in as a name")
    func triggerKeywordsAreChecked() {
        let statement = MySQLObjectQueries.triggerStatement(
            name: "audit", table: "orders", schema: nil,
            timing: "BEFORE INSERT ON x FOR EACH ROW DELETE FROM y; --", event: "insert", orientation: "statement",
            condition: nil, definer: nil
        )
        #expect(statement == "CREATE TRIGGER `audit` `BEFORE INSERT ON x FOR EACH ROW DELETE FROM y; --` INSERT ON `orders` "
            + "FOR EACH STATEMENT")
    }

    @Test("A definer is split at an @ a combining mark follows")
    func definerSplitsByScalar() {
        let quoted = MySQLObjectQueries.quotedDefiner("root@\u{301}evil")
        #expect(Array(quoted.unicodeScalars) == Array("`root`@`\u{301}evil`".unicodeScalars))
    }

    @Test("A definer is quoted as two identifiers, not one")
    func definerIsQuotedInTwoParts() {
        #expect(MySQLObjectQueries.quotedDefiner("root@localhost") == "`root`@`localhost`")
        #expect(MySQLObjectQueries.quotedDefiner("a@b@c") == "`a@b`@`c`")
        #expect(MySQLObjectQueries.quotedDefiner("plain") == "`plain`")
    }

    @Test("A quote in a schema or table is escaped")
    func literalsAreEscaped() {
        #expect(MySQLObjectQueries.routineList(schema: "it's", exactSchema: false).contains("'it''s'"))
        #expect(MySQLObjectQueries.routineParameters(schema: "it's", exactSchema: false).contains("'it''s'"))
        #expect(MySQLObjectQueries.eventList(schema: "it's", exactSchema: false).contains("'it''s'"))
        #expect(MySQLObjectQueries.triggerList(schema: "app", table: "o'brien").contains("'o''brien'"))
        #expect(MySQLObjectQueries.catalogTableCount(schema: "o'brien").contains("'o''brien'"))
        #expect(MySQLObjectQueries.foreignKeyColumns(schema: "o'brien", table: nil).contains("'o''brien'"))
        #expect(MySQLObjectQueries.referentialActions(schema: "o'brien", table: nil).contains("'o''brien'"))
    }

    /// Ordering by `CONSTRAINT_NAME` alone left the order to the server. Measured on MariaDB
    /// 11.4.13, a two-column key came back as `p_tenant` then `p_id`, which the structure editor
    /// and every comparison then read as the declaration order.
    @Test("The foreign key column read ends its ordering at ORDINAL_POSITION")
    func foreignKeyColumnsOrderByOrdinalPosition() {
        let sql = MySQLObjectQueries.foreignKeyColumns(schema: "app", table: nil)
        #expect(sql.hasSuffix("ORDER BY TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION"))
        #expect(sql.contains("REFERENCED_TABLE_NAME IS NOT NULL"))
        #expect(sql.contains("REFERENCED_TABLE_SCHEMA"))
    }

    /// ShardingSphere-Proxy 5.5.3 answers any join of two `information_schema` tables with an OK
    /// packet carrying no columns, and answers each of these two reads correctly on its own.
    @Test("Neither foreign key read joins a second catalog")
    func foreignKeyReadsAreUnjoined() {
        let columns = MySQLObjectQueries.foreignKeyColumns(schema: "app", table: nil)
        let actions = MySQLObjectQueries.referentialActions(schema: "app", table: nil)

        #expect(!columns.uppercased().contains(" JOIN "))
        #expect(!actions.uppercased().contains(" JOIN "))
        #expect(columns.contains("information_schema.KEY_COLUMN_USAGE"))
        #expect(actions.contains("information_schema.REFERENTIAL_CONSTRAINTS"))
        #expect(actions.contains("CONSTRAINT_SCHEMA = 'app'"))
        #expect(actions.contains("DELETE_RULE"))
        #expect(actions.contains("UPDATE_RULE"))
    }

    @Test("The table filter is the only difference between the two foreign key scopes")
    func foreignKeyScopesShareOneBuilder() {
        #expect(!MySQLObjectQueries.foreignKeyColumns(schema: "app", table: nil).contains("TABLE_NAME = '"))
        #expect(MySQLObjectQueries.foreignKeyColumns(schema: "app", table: "orders").contains("TABLE_NAME = 'orders'"))
        #expect(!MySQLObjectQueries.referentialActions(schema: "app", table: nil).contains("TABLE_NAME = '"))
        #expect(
            MySQLObjectQueries.referentialActions(schema: "app", table: "orders").contains("TABLE_NAME = 'orders'")
        )
    }

    @Test("The columns pointed at are read from every database, whatever case the server stores the names in")
    func columnsPointedAtCoverEveryDatabase() {
        let sql = MySQLObjectQueries.columnsPointedAt(schema: "o'brien", table: "Staff")
        #expect(sql.contains("LOWER(REFERENCED_TABLE_SCHEMA) = LOWER('o''brien')"))
        #expect(sql.contains("LOWER(REFERENCED_TABLE_NAME) = LOWER('Staff')"))
        #expect(!sql.contains("WHERE TABLE_SCHEMA"))
    }

    /// One scalar, so a server that answers it with no row at all is telling the driver its catalog
    /// is not this database's: measured on DBLE 3.23, where a direct MySQL always answers one row.
    @Test("The visibility probe is a single scalar count over one catalog")
    func catalogTableCountIsOneScalar() {
        let sql = MySQLObjectQueries.catalogTableCount(schema: "app")
        #expect(sql.contains("SELECT COUNT(*)"))
        #expect(sql.contains("information_schema.TABLES"))
        #expect(sql.contains("TABLE_SCHEMA = 'app'"))
        #expect(!sql.uppercased().contains(" JOIN "))
    }

    @Test("A backtick in an identifier is doubled")
    func identifiersAreQuoted() {
        #expect(MySQLObjectQueries.quoteIdentifier("we`ird") == "`we``ird`")
    }

    @Test("SHOW FULL TABLES names its database as a quoted identifier")
    func showFullTablesQuotesTheDatabase() {
        #expect(MySQLObjectQueries.showFullTables(schema: "app") == "SHOW FULL TABLES FROM `app`")
        #expect(MySQLObjectQueries.showFullTables(schema: "we`ird") == "SHOW FULL TABLES FROM `we``ird`")
    }

    /// A caller that names no database means the one the connection is on. Dropping the one it did
    /// name is what made a read about another database answer about the session's.
    @Test("A named schema wins over the active database, and only a missing one falls back")
    func effectiveSchemaPrefersTheNamedDatabase() {
        #expect(MySQLObjectQueries.effectiveSchema("crm", activeDatabase: "app") == "crm")
        #expect(MySQLObjectQueries.effectiveSchema(nil, activeDatabase: "app") == "app")
        #expect(MySQLObjectQueries.effectiveSchema("", activeDatabase: "app") == "app")
    }

    /// A connection with no database selected has nothing to qualify against, and MySQL takes no
    /// empty qualifier, so the bare name is the only form left.
    @Test("With no database selected the name stays unqualified")
    func effectiveSchemaIsEmptyWithoutADatabase() {
        let resolved = MySQLObjectQueries.effectiveSchema(nil, activeDatabase: "")
        #expect(resolved.isEmpty)
        #expect(MySQLObjectQueries.qualifiedIdentifier(schema: resolved, name: "t") == "`t`")
    }

    /// Databend answers the same driver protocol and escapes a backtick-bearing name by switching to
    /// double quotes, so a catalog statement must qualify with the caller's quoter, not this one's.
    @Test("The qualifier is rendered with the quoter the caller passes")
    func qualifiedIdentifierUsesTheCallersQuoter() {
        let shouty: (String) -> String = { "<\($0)>" }
        #expect(MySQLObjectQueries.qualifiedIdentifier(schema: "crm", name: "t", quote: shouty) == "<crm>.<t>")
        #expect(MySQLObjectQueries.qualifiedIdentifier(schema: nil, name: "t", quote: shouty) == "<t>")
        #expect(MySQLObjectQueries.qualifiedIdentifier(schema: "crm", name: "t") == "`crm`.`t`")
    }

    /// A backslash is an escape character to MySQL unless NO_BACKSLASH_ESCAPES is set, so a literal
    /// that only doubles the quote leaves a database name ending in one able to escape its own
    /// closing quote.
    @Test("A literal escapes the backslash as well as the quote")
    func literalsEscapeBackslashes() {
        #expect(MySQLObjectQueries.escapeLiteral("a\\") == "a\\\\")
        #expect(MySQLObjectQueries.escapeLiteral("it's") == "it''s")
    }

    /// Measured on 4.1.22: `SHOW FULL TABLES` answers 1064 and `SHOW TABLES` lists the names.
    @Test("A server without the catalog lists its tables with SHOW TABLES")
    func legacyTableListing() {
        #expect(MySQLObjectQueries.showTables(schema: "ju_mijuit_new") == "SHOW TABLES FROM `ju_mijuit_new`")
        #expect(MySQLObjectQueries.showTables(schema: "we`ird") == "SHOW TABLES FROM `we``ird`")
        #expect(MySQLObjectQueries.listedTables(schema: "app", hasInformationSchema: true) == "SHOW FULL TABLES FROM `app`")
        #expect(MySQLObjectQueries.listedTables(schema: "app", hasInformationSchema: false) == "SHOW TABLES FROM `app`")
    }

    /// Measured on 4.1.22: `SHOW TABLE STATUS ... WHERE` answers 1064 and `LIKE` reads the row.
    @Test("Before 5.0.3 the status read names its table with LIKE")
    func tableStatusUsesLikeWithoutWhere() {
        #expect(
            MySQLObjectQueries.tableStatus(schema: "ju_mijuit_new", table: "apcust", acceptsWhere: false)
                == "SHOW TABLE STATUS FROM `ju_mijuit_new` LIKE 'apcust'"
        )
        #expect(
            MySQLObjectQueries.tableStatus(schema: "ju_mijuit_new", table: "apcust", acceptsWhere: true)
                == "SHOW TABLE STATUS FROM `ju_mijuit_new` WHERE Name = 'apcust'"
        )
        #expect(MySQLObjectQueries.tableStatus(schema: nil, table: "apcust", acceptsWhere: false) == "SHOW TABLE STATUS LIKE 'apcust'")
        #expect(MySQLObjectQueries.tableStatus(schema: "", table: "apcust", acceptsWhere: true) == "SHOW TABLE STATUS WHERE Name = 'apcust'")
    }

    @Test("A LIKE pattern escapes its wildcards and the backslash, and nothing else")
    func likePatternEscapesWildcards() {
        #expect(MySQLObjectQueries.likePattern(matching: #"a\b%c_d"#) == #"a\\b\%c\_d"#)
        #expect(MySQLObjectQueries.likePattern(matching: "it's `t`") == "it's `t`")
    }

    @Test("The LIKE pattern is escaped again as a literal, and the database as an identifier")
    func tableStatusEscapesHostileNames() {
        #expect(
            MySQLObjectQueries.tableStatus(schema: "ju_mijuit_new", table: "apcust_send_history", acceptsWhere: false)
                == #"SHOW TABLE STATUS FROM `ju_mijuit_new` LIKE 'apcust\\_send\\_history'"#
        )
        #expect(
            MySQLObjectQueries.tableStatus(schema: "we`ird", table: #"a\b%c_d'e"#, acceptsWhere: false)
                == #"SHOW TABLE STATUS FROM `we``ird` LIKE 'a\\\\b\\%c\\_d''e'"#
        )
        #expect(
            MySQLObjectQueries.tableStatus(schema: "we`ird", table: #"a\b%c_d'e"#, acceptsWhere: true)
                == #"SHOW TABLE STATUS FROM `we``ird` WHERE Name = 'a\\b%c_d''e'"#
        )
    }

    @Test("The event list reads its database's events by name")
    func eventList() {
        let sql = MySQLObjectQueries.eventList(schema: "app", exactSchema: false)
        #expect(sql.contains("SELECT EVENT_NAME, EVENT_TYPE, STATUS, EVENT_SCHEMA"))
        #expect(sql.contains("FROM information_schema.EVENTS"))
        #expect(sql.contains("EVENT_SCHEMA = 'app'"))
        #expect(sql.hasSuffix("ORDER BY EVENT_NAME"))
    }

    private func selectedColumns(_ sql: String) throws -> [String] {
        let select = try #require(sql.components(separatedBy: "FROM").first)
        return select
            .replacingOccurrences(of: "SELECT", with: "")
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
    }

    // Export reads these four by position on every flavor, including ones the sidebar leaves out.
    @Test("Export's event list keeps the four columns it shipped with")
    func eventListKeepsItsShippedProjection() throws {
        let sql = MySQLObjectQueries.eventList(schema: "app", exactSchema: false)
        #expect(try selectedColumns(sql) == ["EVENT_NAME", "EVENT_TYPE", "STATUS", "EVENT_SCHEMA"])
        #expect(!sql.contains("@@"))
    }

    @Test("The sidebar's event read starts with export's columns and appends the schedule columns in order")
    func eventDetailsAppendsScheduleColumns() throws {
        let sql = MySQLObjectQueries.eventDetails(schema: "app", exactSchema: true)
        #expect(try selectedColumns(sql) == [
            "EVENT_NAME", "EVENT_TYPE", "STATUS", "EVENT_SCHEMA",
            "EXECUTE_AT", "INTERVAL_VALUE", "INTERVAL_FIELD", "STARTS", "ENDS",
            "ON_COMPLETION", "LAST_EXECUTED", "DEFINER", "EVENT_COMMENT",
        ])
        #expect(sql.contains("EVENT_SCHEMA = 'app' AND CAST(EVENT_SCHEMA AS BINARY) = CAST('app' AS BINARY)"))
        #expect(!sql.contains("EVENT_NAME ="))
        #expect(!sql.contains("@@"))
        #expect(sql.hasSuffix("ORDER BY EVENT_NAME"))
    }

    @Test("A re-read of one event names it as an escaped literal")
    func eventDetailsForOneEvent() {
        let sql = MySQLObjectQueries.eventDetails(schema: "app", name: "it's", exactSchema: false)
        #expect(sql.contains("AND EVENT_NAME = 'it''s'"))
        #expect(sql.contains("EVENT_SCHEMA = 'app'"))
    }

    @Test("The event scheduler is read in a statement of its own")
    func eventSchedulerIsItsOwnStatement() {
        #expect(MySQLObjectQueries.eventScheduler == "SELECT @@global.event_scheduler")
    }

    @Test("A routine's recorded mode is read by schema, name and type, with the name selected for an exact match")
    func routineCreationSettings() {
        let sql = MySQLObjectQueries.routineCreationSettings(
            schema: "app", name: "add_course", kind: "PROCEDURE", exactSchema: false
        )
        #expect(sql.contains("SELECT ROUTINE_NAME, SQL_MODE"))
        #expect(sql.contains("FROM information_schema.ROUTINES"))
        #expect(sql.contains("ROUTINE_SCHEMA = 'app'"))
        #expect(sql.contains("ROUTINE_NAME = 'add_course'"))
        #expect(sql.contains("ROUTINE_TYPE = 'PROCEDURE'"))
    }

    @Test("A trigger's recorded mode is read by its own schema and name")
    func triggerCreationSettings() {
        let sql = MySQLObjectQueries.triggerCreationSettings(schema: "app", name: "audit")
        #expect(sql.contains("SELECT TRIGGER_NAME, SQL_MODE"))
        #expect(sql.contains("FROM information_schema.TRIGGERS"))
        #expect(sql.contains("TRIGGER_SCHEMA = 'app'"))
        #expect(sql.contains("TRIGGER_NAME = 'audit'"))
    }

    @Test("An event's recorded mode comes with its time zone")
    func eventCreationSettings() {
        let sql = MySQLObjectQueries.eventCreationSettings(schema: "app", name: "nightly", exactSchema: false)
        #expect(sql.contains("SELECT EVENT_NAME, SQL_MODE, TIME_ZONE"))
        #expect(sql.contains("FROM information_schema.EVENTS"))
        #expect(sql.contains("EVENT_SCHEMA = 'app'"))
        #expect(sql.contains("EVENT_NAME = 'nightly'"))
    }

    @Test("Names in the creation-settings reads are escaped as literals")
    func creationSettingsEscapeNames() {
        let routine = MySQLObjectQueries.routineCreationSettings(
            schema: #"a'b"#, name: #"c\d"#, kind: "FUNCTION", exactSchema: false
        )
        #expect(routine.contains(#"ROUTINE_SCHEMA = 'a''b'"#))
        #expect(routine.contains(#"ROUTINE_NAME = 'c\\d'"#))
        #expect(MySQLObjectQueries.triggerCreationSettings(schema: "app", name: "it's").contains("TRIGGER_NAME = 'it''s'"))
        #expect(
            MySQLObjectQueries.eventCreationSettings(schema: "app", name: "it's", exactSchema: false)
                .contains("EVENT_NAME = 'it''s'")
        )
    }
}
