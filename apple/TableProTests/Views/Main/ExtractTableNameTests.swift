// extractTableName(from:) over SQL and MQL query patterns, including the MongoDB bracket notation.

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
struct ExtractTableNameTests {
    private func makeCoordinator(type: DatabaseType = .mysql) -> MainContentCoordinator {
        makeCoordinator(for: TestFixtures.makeConnection(database: "db_a", type: type))
    }

    private func makeCoordinator(for connection: DatabaseConnection) -> MainContentCoordinator {
        let tabManager = QueryTabManager()
        let toolbarState = ConnectionToolbarState()

        return MainContentCoordinator(
            connection: connection,
            tabManager: tabManager,
            toolbarState: toolbarState
        )
    }

    private func connect(_ state: PluginSessionLexicalState?) -> DatabaseConnection {
        let connection = TestFixtures.makeConnection(database: "db_a", type: .mysql)
        let driver = PluginDriverAdapter(connection: connection, pluginDriver: AnsweringDriver(state))
        DatabaseManager.shared.injectSession(ConnectionSession(connection: connection, driver: driver), for: connection.id)
        return connection
    }

    // MARK: - SQL extraction

    @Test("SQL: SELECT * FROM users")
    func sqlSelectStar() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "SELECT * FROM users")
        #expect(result == "users")
    }

    @Test("SQL: SELECT with columns and WHERE clause")
    func sqlSelectWithWhere() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "SELECT id, name FROM orders WHERE id = 1")
        #expect(result == "orders")
    }

    @Test("SQL: extra whitespace and LIMIT")
    func sqlWhitespaceAndLimit() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "  SELECT * FROM  products  LIMIT 10")
        #expect(result == "products")
    }

    @Test("SQL: backtick-quoted table name")
    func sqlBacktickQuoted() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "SELECT * FROM `quoted_table` WHERE 1")
        #expect(result == "quoted_table")
    }

    // MARK: - MQL bracket notation (regression fix)

    @Test("MQL bracket: db[\"users\"].find()")
    func mqlBracketSimple() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "db[\"users\"].find()")
        #expect(result == "users")
    }

    @Test("MQL bracket: hyphenated collection name")
    func mqlBracketHyphenated() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "db[\"my-collection\"].find({})")
        #expect(result == "my-collection")
    }

    @Test("MQL bracket: dotted collection name")
    func mqlBracketDotted() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "db[\"my.dotted.collection\"].find()")
        #expect(result == "my.dotted.collection")
    }

    @Test("MQL bracket: leading whitespace with aggregate")
    func mqlBracketLeadingWhitespace() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "  db[\"users\"].aggregate([])")
        #expect(result == "users")
    }

    // MARK: - MQL dot notation

    @Test("MQL dot: db.users.find()")
    func mqlDotSimple() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "db.users.find()")
        #expect(result == "users")
    }

    @Test("MQL dot: db.orders.aggregate([])")
    func mqlDotAggregate() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "db.orders.aggregate([])")
        #expect(result == "orders")
    }

    @Test("MQL dot: leading whitespace")
    func mqlDotLeadingWhitespace() {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: "  db.products.find({})")
        #expect(result == "products")
    }

    // MARK: - Edge cases

    @Test("An empty string, plain text or non-SELECT SQL names no table", arguments: [
        "", "hello world this is not a query", "INSERT INTO users VALUES (1)",
    ])
    func textWithoutASelectNamesNoTable(text: String) {
        let coordinator = makeCoordinator()
        defer { coordinator.teardown() }

        let result = coordinator.extractTableName(from: text)
        #expect(result == nil)
    }

    // MARK: - Table editability (#2150)

    @Test("SQL: a table alias resolves to the table")
    func sqlTableAlias() {
        let coordinator = makeCoordinator(type: .postgresql)
        defer { coordinator.teardown() }

        #expect(coordinator.extractTableName(from: "select * from users u WHERE u.id = 1;") == "users")
        #expect(coordinator.extractTableName(from: "SELECT * FROM users AS u WHERE u.id = 1") == "users")
    }

    @Test("A query tab whose SELECT uses a table alias is editable")
    func aliasedQueryTabIsEditable() {
        let coordinator = makeCoordinator(type: .postgresql)
        defer { coordinator.teardown() }

        let sql = "select * from users u WHERE u.id = 1"
        let tab = QueryTab(query: sql, tabType: .query)
        let resolved = coordinator.resolveTableEditability(tab: tab, sql: sql)

        #expect(resolved.tableName == "users")
        #expect(resolved.isEditable)
    }

    @Test("A query tab reading from more than one table stays read-only")
    func multiSourceQueryTabIsNotEditable() {
        let coordinator = makeCoordinator(type: .postgresql)
        defer { coordinator.teardown() }

        let joinSQL = "SELECT * FROM users u JOIN orders o ON o.user_id = u.id"
        let joined = coordinator.resolveTableEditability(tab: QueryTab(query: joinSQL, tabType: .query), sql: joinSQL)
        #expect(joined.tableName == nil)
        #expect(!joined.isEditable)

        let unionSQL = "SELECT * FROM users u WHERE u.id > 0 UNION SELECT * FROM admins a WHERE a.id > 0"
        let unioned = coordinator.resolveTableEditability(tab: QueryTab(query: unionSQL, tabType: .query), sql: unionSQL)
        #expect(unioned.tableName == nil)
        #expect(!unioned.isEditable)
    }

    @Test("PostgreSQL jsonb path operators are not read as comments")
    func postgresJsonbOperatorsResolve() {
        let coordinator = makeCoordinator(type: .postgresql)
        defer { coordinator.teardown() }

        #expect(coordinator.extractTableName(from: "SELECT data #>> '{name}' FROM users WHERE id = 1") == "users")
    }

    @Test("A hash comment does not hide the table on a MySQL server, and names none before a server answered")
    func mysqlHashCommentIsTrivia() {
        // Tests beside this one read by type alone: an unanswered connection keeps every reading open for them.
        let unanswered = connect(nil)
        defer { DatabaseManager.shared.removeSession(for: unanswered.id) }
        let answered = connect(ServerLexicalFactsTests.mySQL)
        defer { DatabaseManager.shared.removeSession(for: answered.id) }

        let sql = "SELECT * # FROM evil\nFROM users"
        for (connection, table) in [(answered, "users"), (unanswered, nil)] {
            let coordinator = makeCoordinator(for: connection)
            defer { coordinator.teardown() }
            #expect(coordinator.extractTableName(from: sql) == table)
        }
    }

    @Test("Before a server answered, a comment servers read differently names no table, and any other still does", arguments: [
        ("SELECT id, name\n--FROM orders WHERE id = 1\nFROM users", "orders", nil),
        ("SELECT id /*! , name */ FROM users", "users", nil),
        ("SELECT id /* a /* b */ FROM orders WHERE id = 1 -- */\nFROM users", "orders", nil),
        ("SELECT id -- note\rFROM orders WHERE id = 1\nFROM users", nil, nil),
        ("SELECT id -- note\r\nFROM users", "users", "users"),
        ("SELECT id -- note\nFROM users", "users", "users"),
        ("SELECT id --\nFROM users", "users", "users"),
        ("SELECT * FROM users --", "users", "users"),
        ("SELECT id /* note */ FROM users", "users", "users"),
    ] as [(String, String?, String?)])
    func commentsBeforeAndAfterAnAnswer(sql: String, answeredTable: String?, unansweredTable: String?) {
        let unanswered = connect(nil)
        defer { DatabaseManager.shared.removeSession(for: unanswered.id) }
        let answered = connect(ServerLexicalFactsTests.mySQL)
        defer { DatabaseManager.shared.removeSession(for: answered.id) }

        for (connection, table) in [(answered, answeredTable), (unanswered, unansweredTable)] {
            let coordinator = makeCoordinator(for: connection)
            defer { coordinator.teardown() }
            #expect(coordinator.extractTableName(from: sql) == table)
        }
    }

    @Test("Two connections of one type each read the table by their own server, and both stay editable")
    func eachConnectionReadsByItsOwnServer() {
        let unanswered = connect(nil)
        defer { DatabaseManager.shared.removeSession(for: unanswered.id) }
        let mySQL = connect(ServerLexicalFactsTests.mySQL)
        defer { DatabaseManager.shared.removeSession(for: mySQL.id) }
        let starRocks = connect(ServerLexicalFactsTests.starRocks)
        defer { DatabaseManager.shared.removeSession(for: starRocks.id) }

        let cases = [
            (mySQL, "SELECT * FROM users # newest first", "users"),
            (mySQL, "SELECT a --b FROM orders WHERE 1\nFROM users", "orders"),
            (starRocks, "SELECT a --b FROM orders WHERE 1\nFROM users", "users"),
        ]
        for (connection, sql, table) in cases {
            let coordinator = makeCoordinator(for: connection)
            defer { coordinator.teardown() }
            let resolved = coordinator.resolveTableEditability(tab: QueryTab(query: sql, tabType: .query), sql: sql)
            #expect(resolved.tableName == table)
            #expect(resolved.isEditable)
        }
    }
}
