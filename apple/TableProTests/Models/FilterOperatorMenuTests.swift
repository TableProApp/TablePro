//
//  FilterOperatorMenuTests.swift
//  TableProTests
//

import AppKit
import TableProPluginKit
import Testing
@testable import TablePro

struct FilterOperatorMenuTests {
    private static let mysql = SQLDialectDescriptor(
        identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .regexp, booleanLiteralStyle: .numeric,
        likeEscapeStyle: .implicit, paginationStyle: .limit
    )

    private static let postgres = SQLDialectDescriptor(
        identifierQuote: "\"", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .tilde, booleanLiteralStyle: .truefalse,
        likeEscapeStyle: .explicit, paginationStyle: .limit
    )

    private static let sqlite = SQLDialectDescriptor(
        identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
        regexSyntax: .unsupported, booleanLiteralStyle: .numeric,
        likeEscapeStyle: .explicit, paginationStyle: .limit
    )

    @Test("Each operator shows the SQL it writes")
    func symbols() {
        let symbols = Dictionary(uniqueKeysWithValues: FilterOperator.allCases.map { ($0, $0.symbol) })
        #expect(symbols == [
            .equal: "=",
            .notEqual: "!=",
            .contains: "LIKE %…%",
            .notContains: "NOT LIKE %…%",
            .startsWith: "LIKE …%",
            .endsWith: "LIKE %…",
            .greaterThan: ">",
            .greaterOrEqual: ">=",
            .lessThan: "<",
            .lessOrEqual: "<=",
            .isNull: "IS NULL",
            .isNotNull: "IS NOT NULL",
            .isEmpty: "IS NULL OR = ''",
            .isNotEmpty: "IS NOT NULL AND != ''",
            .inList: "IN (…)",
            .notInList: "NOT IN (…)",
            .between: "BETWEEN … AND …",
            .regex: "REGEXP"
        ])
    }

    @Test("The SQL form matches the condition MySQL runs", arguments: FilterOperator.allCases)
    func mysqlCondition(_ filterOperator: FilterOperator) throws {
        try expectCondition(of: filterOperator, on: Self.mysql, toRead: filterOperator.symbol)
    }

    // A regex is the one operator these engines do not spell like MySQL: ~ on PostgreSQL, and nothing on SQLite.
    @Test(
        "The SQL form matches the condition PostgreSQL and SQLite run",
        arguments: FilterOperator.allCases.filter { $0 != .regex }
    )
    func postgresAndSQLiteCondition(_ filterOperator: FilterOperator) throws {
        try expectCondition(of: filterOperator, on: Self.postgres, toRead: filterOperator.symbol)
        try expectCondition(of: filterOperator, on: Self.sqlite, toRead: filterOperator.symbol)
    }

    @Test("The menu leaves out the regex operator, and only that one, where the engine has no regex", arguments: [
        ("SQL Server", false), ("SQLite", false), ("libSQL", false), ("Cloudflare D1", false), ("Cassandra", false),
        ("SAP HANA", false), ("Beancount", false), ("Teradata", false), ("ScyllaDB", false), ("DynamoDB", true),
        ("MySQL", true), ("PostgreSQL", true), ("MongoDB", true), ("BigQuery", true), ("Spanner", true), ("SurrealDB", true),
    ])
    @MainActor
    func regexIsOfferedWhereItRuns(typeId: String, offersRegex: Bool) {
        let supports = PluginManager.shared.supportsRegexFilters(for: DatabaseType(rawValue: typeId))

        #expect(supports == offersRegex)
        #expect(Set(FilterOperator.allCases).subtracting(FilterOperator.choices(offeringRegex: supports))
            == (offersRegex ? [] : [.regex]))
    }

    @Test("Before macOS 15 a menu row carries the SQL after the word")
    func singleLineRow() {
        #expect(MenuItemLabel.singleLine(title: "contains", subtitle: "LIKE %…%") == "contains  LIKE %…%")
        #expect(MenuItemLabel.singleLine(title: "equals", subtitle: "") == "equals")
    }

    // The menu builds its own label from the title and subtitle, so a label of ours would read the SQL twice.
    @Test("VoiceOver reads each operator row's word and SQL once", arguments: FilterOperator.allCases)
    @MainActor
    func rowAccessibilityLabel(_ filterOperator: FilterOperator) throws {
        guard #available(macOS 15.0, *) else { return }
        let item = NSMenuItem(title: filterOperator.displayName, action: nil, keyEquivalent: "")
        item.subtitle = filterOperator.symbol
        #expect(item.accessibilityLabel() == "\(filterOperator.displayName), \(filterOperator.symbol)")
    }

    // Each `…` stands for an operand; the pieces have to appear in the condition in order.
    private func expectCondition(of filterOperator: FilterOperator, on dialect: SQLDialectDescriptor, toRead symbol: String) throws {
        let generator = FilterSQLGenerator(dialect: dialect, columns: ["name"], columnTypes: [.text(rawType: "TEXT")])
        let filter = TableFilter(
            columnName: "name", filterOperator: filterOperator, value: "abc", secondValue: "abd", isCaseSensitive: true
        )
        let condition = try #require(generator.generateCondition(from: filter))
        let pattern = symbol.split(separator: " ")
            .map { NSRegularExpression.escapedPattern(for: String($0)).replacingOccurrences(of: "…", with: "'?ab[cd]'?") }
            .joined(separator: ".*")
        #expect(condition.range(of: pattern, options: .regularExpression) != nil, "\(condition) does not read as \(symbol)")
    }
}
