//
//  MySQLStatementClassificationTests.swift
//  TableProTests
//

import TableProMySQLCore
import TableProPluginKit
import Testing

struct MySQLStatementClassificationTests {
    @Test("SELECT is read-only, with leading whitespace and in lowercase too", arguments: [
        "SELECT * FROM users",
        "   \n select 1",
    ])
    func selectIsReadOnly(_ statement: String) {
        #expect(mysqlStatementIsReadOnly(statement))
    }

    @Test("SHOW, DESCRIBE, and DESC are read-only")
    func showAndDescribe() {
        #expect(mysqlStatementIsReadOnly("SHOW TABLES"))
        #expect(mysqlStatementIsReadOnly("DESCRIBE users"))
        #expect(mysqlStatementIsReadOnly("DESC users"))
    }

    @Test("Mutating statements are not read-only")
    func mutatingStatements() {
        #expect(!mysqlStatementIsReadOnly("INSERT INTO users VALUES (1)"))
        #expect(!mysqlStatementIsReadOnly("UPDATE users SET name = 'a'"))
        #expect(!mysqlStatementIsReadOnly("DELETE FROM users"))
        #expect(!mysqlStatementIsReadOnly("CALL do_work()"))
        #expect(!mysqlStatementIsReadOnly("REPLACE INTO users VALUES (1)"))
        #expect(!mysqlStatementIsReadOnly("DROP TABLE users"))
    }

    @Test("A statement behind a leading comment is treated conservatively")
    func leadingCommentIsConservative() {
        #expect(!mysqlStatementIsReadOnly("/* note */ SELECT 1"))
        #expect(!mysqlStatementIsReadOnly("-- note\nSELECT 1"))
    }

    @Test("An empty statement is not read-only")
    func emptyIsNotReadOnly() {
        #expect(!mysqlStatementIsReadOnly(""))
        #expect(!mysqlStatementIsReadOnly("   "))
    }
}

struct MySQLStopAtRowCapTests {
    @Test("A read whose rows pass the cap may be stopped on the server", arguments: [
        "SELECT * FROM orders LIMIT 100000",
        "-- all of them\nSELECT COUNT(*), region FROM orders GROUP BY region",
        "(SELECT id FROM a) UNION ALL (SELECT id FROM b)",
        "WITH recent AS (SELECT * FROM orders) SELECT * FROM recent",
        "SHOW TABLES",
    ])
    func readsMayStop(_ statement: String) {
        #expect(mysqlMayStopAtRowCap(statement, flavor: .mysql))
    }

    @Test("A statement with work left after its rows runs to its end", arguments: [
        "CALL monthly_report()",
        "/* nightly */ call shop.monthly_report()",
        "DELETE FROM orders WHERE paid RETURNING id",
        "INSERT INTO archive SELECT * FROM orders RETURNING id",
        "EXECUTE statement_from_text",
        "SELECT archive_order(id) FROM orders LIMIT 100000",
    ])
    func writesRunToTheEnd(_ statement: String) {
        #expect(!mysqlMayStopAtRowCap(statement, flavor: .mariadb))
    }
}

struct MySQLOpenSessionFailureTests {
    @Test("A socket lost under TLS is the loss it is without TLS")
    func tlsLoss() {
        let failure = MySQLStatementFailure(code: 2_026, message: "TLS/SSL error: unexpected eof while reading")
        for flavor in [MySQLServerFlavor.mysql, .mariadb] {
            let read = mysqlFailureOnOpenSession(failure, flavor: flavor)
            #expect(read.code == 2_013)
            #expect(read.message == "Lost connection to server during query (TLS/SSL error: unexpected eof while reading)")
            #expect(mysqlConnectionLossMayReplay(code: read.code, outlastedSocketTimeout: false))
        }
    }

    @Test("MySQL's answer on a session it closed for being idle is a lost connection")
    func idleClose() {
        let failure = MySQLStatementFailure(code: 4_031, message: "The client was disconnected by the server")
        let read = mysqlFailureOnOpenSession(failure, flavor: .mysql)
        #expect(read == MySQLStatementFailure(code: 2_006, message: "The client was disconnected by the server"))
        #expect(mysqlConnectionLossMayReplay(code: read.code, outlastedSocketTimeout: false))
    }

    @Test(
        "Another server's 4031 is its own error",
        arguments: [.mariadb, .oceanbase(version: nil), .tidb(version: nil), .starrocks, .databend] as [MySQLServerFlavor]
    )
    func otherServersKeep4031(flavor: MySQLServerFlavor) {
        let failure = MySQLStatementFailure(code: 4_031, message: "refused")
        #expect(mysqlFailureOnOpenSession(failure, flavor: flavor) == failure)
    }

    @Test("A TLS read past the socket timeout is the client's own, so nothing runs it again")
    func tlsTimeout() {
        let failure = MySQLStatementFailure(code: 2_026, message: "TLS/SSL error: Operation timed out (60)")
        let read = mysqlFailureOnOpenSession(failure, flavor: .mysql)
        #expect(mysqlStatementFailureCause(
            errno: read.code, message: read.message, flavor: .mysql,
            deadlineExpired: false, waited: .seconds(31), socketTimeoutSeconds: 31
        ) == .outlastedSocketTimeout)
    }

    @Test("Any other failure is left as the server sent it", arguments: [1_064, 1_317, 2_013, 2_055] as [UInt32])
    func others(code: UInt32) {
        let failure = MySQLStatementFailure(code: code, message: "refused")
        #expect(mysqlFailureOnOpenSession(failure, flavor: .mysql) == failure)
    }
}

struct MySQLReplaySafetyTests {
    /// The only caller asks this to decide whether to run a statement a second time after the
    /// connection dropped, so a plain read is the only thing that may say yes.
    @Test("A plain read is safe to replay")
    func plainReadIsSafeToReplay() {
        #expect(mysqlStatementIsSafeToReplay("SELECT * FROM users"))
        #expect(mysqlStatementIsSafeToReplay("SHOW TABLES"))
        #expect(mysqlStatementIsSafeToReplay("DESCRIBE users"))
    }

    @Test("A write is never replayed")
    func writesAreNeverReplayed() {
        #expect(mysqlStatementIsSafeToReplay("UPDATE users SET name = 'a'") == false)
        #expect(mysqlStatementIsSafeToReplay("INSERT INTO users VALUES (1)") == false)
        #expect(mysqlStatementIsSafeToReplay("CALL do_work()") == false)
    }

    /// MariaDB sequences advance on read, so a replay hands out a value the user never sees.
    @Test("A sequence read is not replayed")
    func sequenceReadsAreNotReplayed() {
        #expect(mysqlStatementIsSafeToReplay("SELECT NEXTVAL(order_seq)") == false)
        #expect(mysqlStatementIsSafeToReplay("select nextval(order_seq)") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT SETVAL(order_seq, 100)") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT NEXT VALUE FOR order_seq") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT PREVIOUS VALUE FOR order_seq") == false)
    }

    @Test("A lock function is not replayed")
    func lockFunctionsAreNotReplayed() {
        #expect(mysqlStatementIsSafeToReplay("SELECT GET_LOCK('job', 10)") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT RELEASE_LOCK('job')") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT RELEASE_ALL_LOCKS()") == false)
    }

    @Test("A read that takes row locks is not replayed")
    func rowLockingReadsAreNotReplayed() {
        #expect(mysqlStatementIsSafeToReplay("SELECT * FROM users FOR UPDATE") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT * FROM users LOCK IN SHARE MODE") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT * FROM users FOR SHARE") == false)
    }

    @Test("A read that writes somewhere is not replayed")
    func readsThatWriteAreNotReplayed() {
        #expect(mysqlStatementIsSafeToReplay("SELECT * FROM users INTO OUTFILE '/tmp/u'") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT * FROM users INTO DUMPFILE '/tmp/u'") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT id INTO @last FROM users") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT @counter := @counter + 1") == false)
    }

    @Test("A read whose value moves on its own is not replayed")
    func nonRepeatableReadsAreNotReplayed() {
        #expect(mysqlStatementIsSafeToReplay("SELECT UUID_SHORT()") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT MASTER_POS_WAIT('log', 4)") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT SLEEP(30)") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT BENCHMARK(1000000, MD5('x'))") == false)
    }

    /// Line breaks between the words must not hide the marker.
    @Test("Whitespace between the words does not hide a marker")
    func whitespaceDoesNotHideAMarker() {
        #expect(mysqlStatementIsSafeToReplay("SELECT *\n  FROM users\n  FOR   UPDATE") == false)
        #expect(mysqlStatementIsSafeToReplay("SELECT NEXT\n VALUE\tFOR order_seq") == false)
    }

    private static let withStoredFunctions: [MySQLServerFlavor] = [.mysql, .mariadb, .oceanbase(version: nil)]
    private static let withoutStoredFunctions: [MySQLServerFlavor] = [.tidb(version: nil), .starrocks, .databend]

    @Test("A read that may have run is not sent again when it calls a function that can write", arguments: [
        "SELECT audit_log('x')",
        "SELECT app.COUNT(1)",
        "SELECT `audit_log`('x')",
        "SELECT 1 /*! , audit_log('x') */",
        "SELECT 1 /*!80000 , audit_log('x') */",
        "SELECT * FROM users WHERE id = audit_log('x')",
        "SHOW TABLES WHERE audit_log('x')",
        "DESC ANALYZE SELECT audit_log('x')",
        "DESC SELECT * FROM (SELECT audit_log('x')) AS logged",
    ])
    func functionCallIsNotReplayed(_ statement: String) {
        for flavor in Self.withStoredFunctions {
            #expect(!mysqlStatementIsSafeToReplay(statement, after: .unknown, flavor: flavor), "\(flavor)")
            #expect(mysqlStatementIsSafeToReplay(statement, after: .neverSent, flavor: flavor), "\(flavor)")
        }
    }

    @Test("TiDB, StarRocks and Databend have no stored function that writes, so their functions are sent again")
    func functionsOfServersWithoutStoredOnes() {
        for flavor in Self.withoutStoredFunctions {
            #expect(mysqlStatementIsSafeToReplay("SELECT tidb_version()", after: .unknown, flavor: flavor), "\(flavor)")
            #expect(!mysqlStatementIsSafeToReplay("SELECT id FROM t FOR/**/UPDATE", after: .unknown, flavor: flavor), "\(flavor)")
        }
    }

    @Test("A clause or call split by a comment, or held in an executable one, is seen", arguments: [
        "SELECT id FROM t INTO/**/OUTFILE '/tmp/u'",
        "SELECT id FROM t INTO/**/@last",
        "SELECT id INTO@last FROM t",
        "SELECT id FROM t FOR/**/UPDATE",
        "SELECT id FROM t FOR -- lock\nUPDATE",
        "SELECT id FROM t /*! FOR UPDATE */",
        "SELECT id FROM t FOR /*!80000 UPDATE */",
        "SELECT NEXT/**/VALUE FOR s",
        "SELECT LAST_INSERT_ID/**/()",
        "SELECT `LAST_INSERT_ID`()",
        "SELECT \"GET_LOCK\" ('job', 10)",
        "SELECT 1 /*! ; DELETE FROM t */",
    ])
    func hiddenMarkerIsSeen(_ statement: String) {
        for outcome in [MySQLStatementOutcome.unknown, .neverSent] {
            #expect(!mysqlStatementIsSafeToReplay(statement, after: outcome), "\(outcome)")
            #expect(!mysqlStatementIsSafeToReplay(statement, after: outcome, flavor: .mariadb), "\(outcome)")
        }
    }

    @Test("A string literal that spells a marker does not keep a read from being sent again", arguments: [
        "SELECT CONCAT(a, 'for update') FROM t",
        "SELECT * FROM notes WHERE body = 'into outfile' AND title = \"sleep\"",
        "SELECT * FROM notes WHERE body LIKE '%:=%' -- last_insert_id",
        "SELECT * FROM notes WHERE body = 'audit_log(1) /*! , audit_log(2) */'",
    ])
    func literalIsNotAMarker(_ statement: String) {
        #expect(mysqlStatementIsSafeToReplay(statement, after: .unknown))
        #expect(mysqlStatementIsSafeToReplay(statement, after: .neverSent))
    }

    @Test("A text that closes its string under one backslash rule is judged under both")
    func backslashReadings() {
        #expect(!mysqlStatementIsSafeToReplay("SELECT '\\' , audit_log(1) -- '", after: .unknown))
        #expect(!mysqlStatementIsSafeToReplay("SELECT 'a\\'', audit_log(1), '", after: .unknown))
    }

    @Test("DESC of a statement that may have run is sent again only when it ran a read", arguments: [
        ("DESC ANALYZE DELETE FROM t", false),
        ("DESC ANALYZE INSERT INTO t VALUES (1)", false),
        ("DESC ANALYZE SELECT COUNT(*) FROM t", true),
        ("DESC SELECT COUNT(*) FROM t", true),
        ("DESC DELETE FROM t", true),
        ("DESC shop.orders", true),
    ])
    func describedStatement(_ statement: String, isReplayed: Bool) {
        for flavor in Self.withStoredFunctions + Self.withoutStoredFunctions {
            #expect(mysqlStatementIsSafeToReplay(statement, after: .unknown, flavor: flavor) == isReplayed, "\(flavor)")
        }
    }

    @Test("The driver's own catalog reads are sent again even when they may have run")
    func catalogReadsAreReplayed() {
        let reads = [
            MySQLObjectQueries.tableList(schema: "sleep", includePartitions: true),
            MySQLObjectQueries.tableList(schema: "shop", includePartitions: false),
            MySQLObjectQueries.showFullTables(schema: "shop"),
            MySQLObjectQueries.tableStatus(schema: "shop", table: "orders", acceptsWhere: true),
            MySQLObjectQueries.catalogTableCount(schema: "shop"),
            MySQLObjectQueries.foreignKeyColumns(schema: "shop", table: "orders"),
            MySQLObjectQueries.referentialActions(schema: "shop", table: nil),
            MySQLObjectQueries.partitionList(schema: "shop", table: "orders"),
            MySQLObjectQueries.lowerCaseTableNames,
            MySQLObjectQueries.routineList(schema: "shop", exactSchema: true),
            MySQLObjectQueries.routineParameters(schema: "shop", exactSchema: true),
            MySQLObjectQueries.eventList(schema: "shop", exactSchema: true),
            MySQLObjectQueries.eventDetails(schema: "shop", exactSchema: true),
            MySQLObjectQueries.eventScheduler,
            MySQLObjectQueries.routineDefinition(kind: "FUNCTION", schema: "shop", name: "total"),
            MySQLObjectQueries.triggerList(schema: "shop", table: nil),
            MySQLObjectQueries.columnCatalog(schema: "shop", table: nil, projectsGenerationExpression: true),
            MySQLObjectQueries.approximateRowCount(schema: "shop", table: "orders"),
        ]
        for read in reads {
            #expect(mysqlStatementIsSafeToReplay(read, after: .unknown), "\(read)")
        }
    }

    @Test("A statement reached the server unless it never went out or libmariadb could not write it")
    func deliveryDecidesTheOutcome() {
        let held = MySQLStatementProgress()
        #expect(held.outcome == .neverSent)

        let dropped = MySQLStatementProgress()
        dropped.noteSent()
        #expect(dropped.outcome == .unknown)

        let undelivered = MySQLStatementProgress()
        undelivered.noteSent()
        undelivered.noteUndelivered()
        #expect(undelivered.outcome == .neverSent)
        #expect(undelivered.wasSent)
    }

    private func footprint(after statements: String...) -> MySQLSessionFootprint {
        var footprint = MySQLSessionFootprint()
        for statement in statements {
            footprint.observe(statement, lexicalFeatures: MySQLLexicalFeatures.mySQL)
        }
        return footprint
    }

    /// The session that replaces a dropped one is a new one, and the statement is answered from
    /// it. Measured on MySQL 8.4.11: `SELECT @probe` came back `NULL` where it had come back 42,
    /// with nothing raised. A replay is therefore only for a session holding nothing.
    @Test("A read is replayed only on a session that holds nothing")
    func replayNeedsACleanSession() {
        #expect(mysqlMayReplay("SELECT * FROM users", on: footprint(after: "SELECT 1")))

        for statement in [
            "SET @total = 5",
            "SET SESSION sql_mode = 'ANSI'",
            "CREATE TEMPORARY TABLE staging (a INT)",
            "PREPARE stmt FROM 'SELECT 1'",
            "LOCK TABLES users WRITE",
            "FLUSH TABLES WITH READ LOCK",
            "HANDLER users OPEN",
            "USE reporting",
            "BEGIN",
            "/*!40101 BEGIN */",
            "CALL rebuild_report()",
            "/*!40103 SET TIME_ZONE='+00:00' */",
        ] {
            #expect(!mysqlMayReplay("SELECT * FROM users", on: footprint(after: statement)), "\(statement)")
        }

        var serverSideTransaction = MySQLSessionFootprint()
        serverSideTransaction.observeServerTransaction(isOpen: true)
        #expect(!mysqlMayReplay("SELECT * FROM users", on: serverSideTransaction))
    }

    /// These change nothing, so the footprint stays clean, and their answer still belongs to the
    /// session that ran the statement before them. Measured on MySQL 8.4.11: a fresh connection
    /// answers `SELECT LAST_INSERT_ID()` with `0`, so an `INSERT`, a dropped connection and a
    /// replayed read showed `0` for a row that had an id.
    @Test("A read of a session-scoped value is never replayed")
    func sessionScopedReadsAreNotReplayed() {
        for query in [
            "SELECT LAST_INSERT_ID()",
            "SELECT ROW_COUNT()",
            "SELECT FOUND_ROWS()",
            "SELECT CONNECTION_ID()",
            "select last_insert_id()",
            "SELECT @@identity",
            "SELECT @@session.identity",
            "SELECT @@`identity`",
            "SHOW WARNINGS",
            "SHOW  ERRORS LIMIT 1",
            "SHOW COUNT(*) WARNINGS",
            "SELECT @@warning_count, @@error_count",
        ] {
            #expect(!mysqlMayReplay(query, on: MySQLSessionFootprint()), "\(query)")
        }
        #expect(mysqlMayReplay("SELECT identity, error_count FROM users", on: MySQLSessionFootprint()))
    }

    @Test("A status read of the lost session is never replayed, and a server-wide one is")
    func sessionStatusIsNotReplayed() {
        for outcome in [MySQLStatementOutcome.unknown, .neverSent] {
            for query in [
                "SHOW STATUS",
                "SHOW STATUS LIKE 'Com_insert'",
                "show session\n status LIKE 'Com_insert'",
                "SHOW/**/LOCAL STATUS",
                "SELECT * FROM performance_schema.session_status",
            ] {
                #expect(!mysqlMayReplay(query, on: MySQLSessionFootprint(), after: outcome), "\(query)")
            }
            for query in ["SHOW GLOBAL STATUS LIKE 'Uptime'", "SHOW TABLE STATUS", "SHOW REPLICA STATUS"] {
                #expect(mysqlMayReplay(query, on: MySQLSessionFootprint(), after: outcome), "\(query)")
            }
        }
    }

    @Test("A read of a user variable is never replayed", arguments: [
        "SELECT @probe",
        "SELECT@probe",
        "SELECT @'probe'",
        "SELECT @`probe` + 1",
        "SELECT id FROM t WHERE a = @probe",
        "SHOW TABLES WHERE Tables_in_shop = @probe",
        "SELECT 1 /*! , @probe */",
        "SELECT 'it\\'s', @probe",
        "SELECT 'a\\', @probe, '",
        "SELECT id INTO/**/@last FROM t",
        "SELECT @counter/**/:= 1",
    ])
    func userVariableIsNotReplayed(_ query: String) {
        for outcome in [MySQLStatementOutcome.unknown, .neverSent] {
            #expect(!mysqlMayReplay(query, on: MySQLSessionFootprint(), after: outcome), "\(outcome)")
        }
    }

    @Test("An @ that names no user variable does not keep a read from being replayed", arguments: [
        "SELECT @@version",
        "SELECT @@session.time_zone",
        "SELECT id FROM users WHERE email = 'a@example.com' -- @probe",
        "SHOW GRANTS FOR 'app'@'%'",
        "SHOW CREATE USER app@localhost",
    ])
    func otherAtSignsAreReplayed(_ query: String) {
        #expect(mysqlMayReplay(query, on: MySQLSessionFootprint()))
    }

    @Test("A Databend stage is not a user variable")
    func databendStageIsReplayed() {
        #expect(mysqlMayReplay("SELECT $1 FROM @orders_stage", on: MySQLSessionFootprint(), flavor: .databend))
    }

    @Test("Where a function can write and no read-only transaction exists, only a read that never went out is sent again", arguments: [
        ("5.5.62", MySQLServerFlavor.mysql, false),
        ("8.4.13", .mysql, true),
        ("5.5.64-MariaDB-1~trusty", .mariadb, false),
        ("11.4.14-MariaDB", .mariadb, true),
        ("5.7.25-OceanBase-v4.3.5.0", .oceanbase(version: nil), false),
        ("8.0.11-TiDB-v8.5.1", .tidb(version: nil), true),
        ("8.0.33", .starrocks, true),
        ("8.0.90-v1.2.700", .databend, true),
    ])
    func replayNeedsAServerThatRefusesWrites(banner: String, flavor: MySQLServerFlavor, replaysUnknown: Bool) {
        let read = "SELECT * FROM orders_view"
        let clean = MySQLSessionFootprint()
        #expect(mysqlMayReplay(read, on: clean, after: .unknown, flavor: flavor, banner: banner) == replaysUnknown)
        #expect(mysqlMayReplay(read, on: clean, after: .neverSent, flavor: flavor, banner: banner))
    }

    @Test("A statement that is unsafe on its own is not replayed on a clean session either")
    func replayStillNeedsASafeStatement() {
        #expect(!mysqlMayReplay("UPDATE users SET name = 'a'", on: MySQLSessionFootprint()))
        #expect(!mysqlMayReplay("SELECT GET_LOCK('job', 10)", on: MySQLSessionFootprint()))
    }

    /// libmariadb reports its own read timeout as `2013 Lost connection to server during query`,
    /// which is what a server-side drop reports too. Measured on MySQL 5.5.62, the server was still
    /// running two copies of the statement after the driver reported the connection lost, so the
    /// replay would have added a third.
    @Test("A connection lost under the socket timeout is retaken, and one lost by it is not")
    func connectionLossReplay() {
        for code in [UInt32(2_006), 2_013, 2_055] {
            #expect(mysqlConnectionLossMayReplay(code: code, outlastedSocketTimeout: false), "\(code)")
            #expect(!mysqlConnectionLossMayReplay(code: code, outlastedSocketTimeout: true), "\(code)")
        }
    }

    @Test("A failure that is not a lost connection is never a reconnect")
    func otherCodesAreNotConnectionLoss() {
        for code in [UInt32(1_317), 2_026, 3_024] {
            #expect(!mysqlConnectionLossMayReplay(code: code, outlastedSocketTimeout: false), "\(code)")
        }
    }

    @Test("A transaction flag set before the server refused a statement is asked about again", arguments: [
        UInt32(1_050), 1_062, 1_213, 1_317, 3_024, 4_025,
    ])
    func serverRefusalRefreshesTransactionFlag(_ code: UInt32) {
        #expect(mysqlTransactionFlagMayBeStale(afterFailureCode: code, isFlagOpen: true, hasStatusFlags: true))
    }

    @Test("A client error, the driver's own error, a closed flag or a flavor without flags asks nothing")
    func otherFailuresLeaveTransactionFlag() {
        for code in [UInt32(2_006), 2_013, 2_055, 2_026, 0] {
            #expect(!mysqlTransactionFlagMayBeStale(afterFailureCode: code, isFlagOpen: true, hasStatusFlags: true), "\(code)")
        }
        #expect(!mysqlTransactionFlagMayBeStale(afterFailureCode: 1_050, isFlagOpen: false, hasStatusFlags: true))
        #expect(!mysqlTransactionFlagMayBeStale(afterFailureCode: 1_050, isFlagOpen: true, hasStatusFlags: false))
    }
}
