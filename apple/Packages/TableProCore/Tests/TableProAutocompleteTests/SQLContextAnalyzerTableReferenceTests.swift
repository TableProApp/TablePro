import Foundation
@testable import TableProAutocomplete
import TableProSQLGrammar
import Testing

struct SQLContextAnalyzerTableReferenceTests {
    private let analyzer = SQLContextAnalyzer()

    private func tables(_ statement: String) -> [String] {
        analyzer.tableReferences(in: statement, grammar: .ansi).map(\.tableName)
    }

    @Test("A statement that ends in a comment still names its tables")
    func trailingComment() {
        #expect(tables("SELECT * FROM orders -- recent orders") == ["orders"])
        #expect(tables("SELECT * FROM orders /* recent */") == ["orders"])
        #expect(analyzer.analyze(query: "SELECT * FROM orders -- recent", cursorPosition: 30).tableReferences.isEmpty)
    }

    @Test("A statement that ends in a string still names its tables")
    func trailingLiteral() {
        #expect(tables("SELECT * FROM orders WHERE note = 'open") == ["orders"])
    }

    @Test("A CTE that shares a table's name still names the table its body reads")
    func shadowingCommonTableExpression() {
        let references = analyzer.tableReferences(
            in: "WITH orders AS (SELECT * FROM orders WHERE active) SELECT * FROM orders",
            grammar: .ansi
        )
        #expect(references.contains { $0.tableName == "orders" && $0.derivedColumns == nil })
    }

    @Test("Joined, updated and altered tables are named")
    func everyClause() {
        #expect(tables("SELECT * FROM orders o JOIN customers c ON c.id = o.customer_id") == ["orders", "customers"])
        #expect(tables("UPDATE customers SET name = 'x'").contains("customers"))
        #expect(tables("ALTER TABLE invoices ADD COLUMN due DATE") == ["invoices"])
    }

    @Test("A path that ends in a dot names no table yet")
    func unfinishedPath() {
        #expect(tables("SELECT * FROM sales.").isEmpty)
        #expect(tables("SELECT * FROM orders o JOIN sales.") == ["orders"])
        #expect(tables("UPDATE sales.").isEmpty)
        #expect(tables("INSERT INTO sales.").isEmpty)
        #expect(tables("ALTER TABLE sales.").isEmpty)
        #expect(analyzer.analyze(query: "SELECT * FROM sales.", cursorPosition: 20).tableReferences.isEmpty)
        #expect(tables("SELECT * FROM sales.orders") == ["orders"])
    }

    @Test("A schema-qualified ALTER target keeps its schema")
    func qualifiedAlterTarget() {
        let references = analyzer.tableReferences(in: "ALTER TABLE archive.orders ADD COLUMN due DATE", grammar: .ansi)
        #expect(references.map(\.tableName) == ["orders"])
        #expect(references.first?.schema == "archive")
        let context = analyzer.analyze(query: "ALTER TABLE archive.orders DROP COLUMN ", cursorPosition: 39)
        #expect(context.tableReferences.contains { $0.tableName == "orders" && $0.schema == "archive" })
    }

    // MySQL reads a word right after a qualifier's dot as a name (sql_lex.cc, MY_LEX_IDENT_SEP), PostgreSQL and DuckDB
    // any word there (measured on PostgreSQL 18 and DuckDB 2.0); SQLite refuses `main.order`.
    @Test("A keyword after a qualifier names a table where the engine reads one there")
    func keywordAfterQualifier() {
        for engine in ["MySQL", "PostgreSQL", "DuckDB"] {
            let references = analyzer.tableReferences(
                in: "SELECT o.id FROM app.order o JOIN app.join j ON true", grammar: .engine(engine)
            )
            #expect(references.contains { $0.tableName == "order" && $0.schema == "app" && $0.alias == "o" }, "\(engine)")
            #expect(references.contains { $0.tableName == "join" && $0.schema == "app" && $0.alias == "j" }, "\(engine)")
        }
        let sqlite = analyzer.tableReferences(in: "SELECT * FROM main. JOIN users ON users.id = 1", grammar: .engine("SQLite"))
        #expect(sqlite.map(\.tableName) == ["users"])
        let spaced = analyzer.tableReferences(in: "SELECT * FROM app. JOIN users ON true", grammar: .engine("MySQL"))
        #expect(spaced.map(\.tableName) == ["users"])
    }

    @Test("A clause after a joined table is no alias, so the table keeps its own name")
    func clauseAfterTableIsNoAlias() {
        let cases = [
            ("SELECT * FROM orders STRAIGHT_JOIN customers ON orders.customer_id = customers.id", "MySQL"),
            ("SELECT * FROM orders TABLESAMPLE SYSTEM (10)", "PostgreSQL"),
            ("SELECT * FROM customers JOIN archive.orders USING (id)", "PostgreSQL"),
            ("SELECT * FROM customers JOIN archive.orders FORCE INDEX (by_total) ON true", "MySQL"),
            ("SELECT * FROM customers JOIN main.orders INDEXED BY by_total ON true", "SQLite"),
            ("SELECT * FROM customers JOIN dbo.orders WITH (NOLOCK) ON 1 = 1", "SQL Server"),
            ("SELECT * FROM customers CROSS JOIN orders ORDER BY customers.id", "PostgreSQL"),
            ("SELECT * FROM customers CROSS JOIN orders LIMIT 5", "SQLite"),
            ("SELECT * FROM orders PARTITION (p0) WHERE true", "MySQL"),
            ("SELECT * FROM orders FORCE INDEX (by_total)", "MySQL"),
        ]
        for (statement, engine) in cases {
            let references = analyzer.tableReferences(in: statement, grammar: .engine(engine))
            #expect(references.contains { $0.tableName == "orders" && $0.alias == nil }, "\(statement)")
        }
        let aliased = [
            "SELECT * FROM orders pivot",
            "SELECT * FROM orders qualify WHERE true",
            "SELECT * FROM orders minus",
            "SELECT * FROM main.orders AS indexed",
            "SELECT * FROM main.orders force",
            "SELECT * FROM customers JOIN main.orders AS indexed ON true",
            "SELECT * FROM customers JOIN main.orders force ON true",
        ]
        for statement in aliased {
            let references = analyzer.tableReferences(in: statement, grammar: .engine("SQLite"))
            #expect(references.contains { $0.tableName == "orders" && $0.alias != nil }, "\(statement)")
        }
    }

    // On SQLite 3.54 `UPDATE orders AS o SET total = 3 RETURNING orders.id` runs and `RETURNING o.id` fails.
    @Test("SQLite's RETURNING names the changed table by its own name, not its alias")
    func sqliteReturningReadsTheTableName() {
        let text = "UPDATE orders AS o SET total = 3 RETURNING "
        let length = (text as NSString).length
        let sqlite = analyzer.analyze(query: text, cursorPosition: length, grammar: .engine("SQLite"))
        #expect(sqlite.tableReferences.contains { $0.tableName == "orders" && $0.alias == nil })
        let postgres = analyzer.analyze(query: text, cursorPosition: length, grammar: .engine("PostgreSQL"))
        #expect(postgres.tableReferences.contains { $0.tableName == "orders" && $0.alias == "o" })
        for marked in [
            "UPDATE orders AS o SET total = 3 RETURNING orders.|",
            "UPDATE orders AS o SET total = 3 RETURNING coalesce(orders.|, 0)",
            "WITH c AS (SELECT id FROM archive.orders) UPDATE main.orders AS o SET total = 3 RETURNING orders.|",
            "UPDATE orders AS o SET total = l.total FROM ledger AS l RETURNING orders.|",
            "UPDATE orders AS o SET total = 3 RETURNING CASE WHEN orders.| THEN 1 ELSE 0 END",
        ] {
            let marker = (marked as NSString).range(of: "|")
            let query = (marked as NSString).replacingCharacters(in: marker, with: "")
            let context = analyzer.analyze(query: query, cursorPosition: marker.location, grammar: .engine("SQLite"))
            #expect(context.tableReferences.map(\.tableName) == ["orders"], "\(marked)")
            #expect(context.tableReferences.allSatisfy { $0.alias == nil }, "\(marked)")
        }
    }
}
