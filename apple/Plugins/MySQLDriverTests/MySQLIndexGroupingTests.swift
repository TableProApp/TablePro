//
//  MySQLIndexGroupingTests.swift
//  TableProTests
//

import Foundation
import TableProMySQLCore
import TableProPluginKit
import Testing

struct MySQLIndexGroupingTests {
    private func row(
        _ index: String,
        _ column: String,
        table: String = "orders",
        isNonUnique: Bool = true,
        prefixLength: Int? = nil
    ) -> MySQLIndexRow {
        MySQLIndexRow(
            table: table,
            index: index,
            key: MySQLIndexKey(part: .column(column, prefixLength: prefixLength), isDescending: false),
            isNonUnique: isNonUnique,
            type: "BTREE"
        )
    }

    private func catalogRow(
        _ index: String,
        column: String?,
        expression: String? = nil,
        collation: String? = "A",
        type: String = "BTREE"
    ) -> MySQLIndexRow? {
        MySQLIndexRow(
            table: "t",
            index: index,
            column: column,
            catalogExpression: expression,
            prefixLength: nil,
            collation: collation,
            isNonUnique: index != "PRIMARY",
            type: type
        )
    }

    private func grouped(_ rows: [MySQLIndexRow?]) -> [String: PluginIndexInfo] {
        let indexes = MySQLIndexGrouping.group(rows.compactMap { $0 })["t"] ?? []
        return Dictionary(uniqueKeysWithValues: indexes.map { ($0.name, $0) })
    }

    @Test("A descending key says so, and an index written from its fields keeps it")
    func descendingKeysAreNamed() throws {
        let read = try #require(grouped([
            catalogRow("i_ab", column: "a"),
            catalogRow("i_ab", column: "b", collation: "D"),
            catalogRow("i_ab", column: nil, expression: "lower(`c`)", collation: "D")
        ])["i_ab"])
        #expect(read.descendingColumns == ["b", "lower(`c`)"])
        #expect(grouped([catalogRow("i_a", column: "a")])["i_a"]?.descendingColumns == nil)

        #expect(mysqlIndexKeyClause(mysqlIndexKeys(of: edited(read, type: "BTREE")), type: "BTREE")
            == "(`a`, `b` DESC, (lower(`c`)) DESC) USING BTREE")
        #expect(mysqlIndexKeys(of: edited(read, type: "FULLTEXT")).allSatisfy { !$0.isDescending })
    }

    private static let mysql = MySQLIndexOptions(takesComment: true, hiddenWord: "INVISIBLE")
    private static let mariaDB = MySQLIndexOptions(takesComment: true, hiddenWord: "IGNORED")

    private func read(comment: String?, hidden: String?) throws -> PluginIndexDefinition {
        var row = try #require(catalogRow("i_a", column: "a"))
        row.options = MySQLIndexRow.options(comment: comment, hidden: hidden)
        let info = try #require(grouped([row])["i_a"])
        return PluginIndexDefinition(
            name: info.name, columns: info.columns, isUnique: false, indexType: "BTREE", columnPrefixes: nil,
            whereClause: nil, expressions: nil, includedColumns: nil, ddlMethodAndKeys: info.ddlMethodAndKeys,
            ddlWhereClause: nil, descendingColumns: nil, isConstraint: false, schema: nil
        )
    }

    @Test("A comment is in the spelling, and only a server that takes one gets it")
    func commentIsReadAndWritten() throws {
        #expect(try read(comment: "", hidden: nil).ddlMethodAndKeys == nil)
        let commented = try read(comment: #"it's a \ INVISIBLE"#, hidden: nil)
        #expect(mysqlIndexDefinitionSQL(commented, options: Self.mysql)
            == #"INDEX `i_a` (`a`) USING BTREE COMMENT 'it''s a \\ INVISIBLE'"#)
        #expect(mysqlIndexExpressionRefusal(for: commented, flavor: .mysql) == nil)
        #expect(mysqlIndexDefinitionSQL(commented, options: MySQLIndexOptions(takesComment: false, hiddenWord: nil))
            == "INDEX `i_a` (`a`) USING BTREE")
    }

    @Test("A hidden index is written in the word its server takes", arguments: ["INVISIBLE", "IGNORED"])
    func hiddenIndexIsReadAndWritten(word: String) throws {
        let hidden = try read(comment: "x", hidden: word)
        let plain = try read(comment: nil, hidden: nil)
        #expect(hidden.ddlMethodAndKeys == "(`a`) USING BTREE COMMENT 'x' \(word)")
        #expect(mysqlIndexDefinitionSQL(hidden, options: Self.mysql) == "INDEX `i_a` (`a`) USING BTREE COMMENT 'x' INVISIBLE")
        #expect(mysqlIndexDefinitionSQL(hidden, options: Self.mariaDB) == "INDEX `i_a` (`a`) USING BTREE COMMENT 'x' IGNORED")
        #expect(mysqlIndexDefinitionSQL(hidden) == "INDEX `i_a` (`a`) USING BTREE COMMENT 'x'")
        #expect(mysqlModifyIndexSQL(
            table: "t", oldIndexName: "i_a", newIndex: hidden, flavor: .mariadb, spelling: .backslashEscapes, options: Self.mariaDB
        )?.hasSuffix("COMMENT 'x' IGNORED") == true)
        #expect(mysqlAddIndexSQL(table: "t", index: hidden, spelling: .backslashEscapes, options: Self.mysql)
            .hasSuffix("COMMENT 'x' INVISIBLE"))

        let table = PluginCreateTableDefinition(
            tableName: "t", columns: [PluginColumnDefinition(name: "a", dataType: "INT")], indexes: [hidden]
        )
        #expect(mysqlCreateTableSQL(definition: table, isMariaDB: true, indexOptions: Self.mariaDB)?
            .contains("INDEX `i_a` (`a`) USING BTREE COMMENT 'x' IGNORED") == true)

        #expect(mysqlHiddenIndexRefusal(from: hidden, to: hidden, options: Self.mysql) == nil)
        #expect(mysqlHiddenIndexRefusal(from: hidden, to: hidden, options: .commentOnly)?.contains(" \(word).") == true)
        #expect(mysqlHiddenIndexRefusal(from: hidden, to: plain, options: .commentOnly) == nil)
        #expect(mysqlHiddenIndexRefusal(from: plain, to: hidden, options: .commentOnly) == nil)
    }

    @Test("Each server hides an index from its own release on, in its own word")
    func hiddenWordFollowsTheRelease() {
        func word(_ banner: String?, _ flavor: MySQLServerFlavor) -> String? {
            MySQLServerVersion.hiddenIndex(banner: banner, flavor: flavor)?.word
        }
        #expect(word("8.0.36", .mysql) == "INVISIBLE")
        #expect(word("5.7.44", .mysql) == nil)
        #expect(word(nil, .mysql) == nil)
        #expect(word("10.6.21-MariaDB", .mariadb) == "IGNORED")
        #expect(word("10.5.28-MariaDB", .mariadb) == nil)
        #expect(word("8.0.11-TiDB-v8.5.0", .tidb(version: nil)) == "INVISIBLE")
        #expect(word("5.7.25-OceanBase-v4.3", .oceanbase(version: nil)) == nil)
        #expect(MySQLServerVersion.hasIndexComments(banner: "5.5.62", flavor: .mysql))
        #expect(!MySQLServerVersion.hasIndexComments(banner: "5.1.73", flavor: .mysql))
    }

    @Test("The whole-schema read asks for a comment and visibility only where the release has them")
    func catalogReadsCommentAndVisibility() throws {
        func cells(_ hidden: String) -> [PluginCellValue] {
            ["t", "i_a", "a", "1", "BTREE", nil, "A", nil, "by a", hidden].map { $0.map(PluginCellValue.text) ?? .null }
        }
        func spelling(_ catalog: MySQLIndexCatalog, _ hidden: String) -> String? {
            MySQLIndexGrouping.group([cells(hidden)].compactMap(catalog.row))["t"]?.first?.ddlMethodAndKeys
        }
        let current = MySQLIndexCatalog(banner: "8.4.11", flavor: .mysql)
        #expect(current.query(database: "o'ps").contains("EXPRESSION, INDEX_COMMENT, IS_VISIBLE"))
        #expect(current.query(database: "o'ps").contains(mysqlEscapeStringLiteral("o'ps")))
        #expect(spelling(current, "NO") == "(`a`) USING BTREE COMMENT 'by a' INVISIBLE")
        #expect(spelling(current, "YES") == "(`a`) USING BTREE COMMENT 'by a'")

        let mariaDB = MySQLIndexCatalog(banner: "11.4.14-MariaDB", flavor: .mariadb)
        #expect(mariaDB.query(database: "shop").contains("NULL, INDEX_COMMENT, IGNORED"))
        #expect(spelling(mariaDB, "YES") == "(`a`) USING BTREE COMMENT 'by a' IGNORED")
        #expect(spelling(mariaDB, "NO") == "(`a`) USING BTREE COMMENT 'by a'")

        #expect(MySQLIndexCatalog(banner: "5.7.44", flavor: .mysql).query(database: "shop").contains("NULL, INDEX_COMMENT, NULL"))
        #expect(MySQLIndexCatalog(banner: "5.1.73", flavor: .mysql).query(database: "shop").contains("NULL, NULL, NULL"))
    }

    private func edited(_ index: PluginIndexInfo, type: String) -> PluginIndexDefinition {
        PluginIndexDefinition(
            name: index.name, columns: index.columns, isUnique: index.isUnique, indexType: type,
            columnPrefixes: nil, whereClause: nil, expressions: index.expressions, includedColumns: nil,
            ddlMethodAndKeys: nil, ddlWhereClause: nil, descendingColumns: index.descendingColumns,
            isConstraint: false, schema: nil
        )
    }

    /// Compare & Sync reads a table twice, once to compare and once before writing the script, and
    /// refuses the script when the two reads differ. A read that listed the same indexes in a new
    /// order every time refused a table nobody had touched.
    @Test("Indexes keep the order their first row arrived in, on every read")
    func indexesKeepArrivalOrder() {
        let secondary = [
            "orders_total_idx", "orders_country_idx", "orders_created_idx", "orders_status_idx",
            "orders_customer_idx", "orders_shipped_idx", "orders_channel_idx", "orders_currency_idx"
        ]
        let rows = [row("PRIMARY", "id", isNonUnique: false)]
            + secondary.map { row($0, "total") }
            + [row("orders_total_idx", "country")]

        for _ in 0..<20 {
            #expect(MySQLIndexGrouping.group(rows)["orders"]?.map(\.name) == ["PRIMARY"] + secondary)
        }
    }

    /// `INFORMATION_SCHEMA.STATISTICS` is ordered by `INDEX_NAME` under a case-insensitive
    /// collation, so `PRIMARY` arrives between the other names rather than first.
    @Test("The primary key is listed first wherever its rows arrived")
    func primaryKeyLeads() {
        let rows = [
            row("orders_country_idx", "country"),
            row("PRIMARY", "id", isNonUnique: false),
            row("orders_total_idx", "total")
        ]

        #expect(
            MySQLIndexGrouping.group(rows)["orders"]?.map(\.name)
                == ["PRIMARY", "orders_country_idx", "orders_total_idx"]
        )
    }

    @Test("A composite index keeps its column order, prefixes and uniqueness")
    func compositeIndexKeepsItsShape() throws {
        let rows = [
            row("orders_note_idx", "region_id", isNonUnique: false),
            row("orders_note_idx", "note", isNonUnique: false, prefixLength: 32),
            row("regions_name_idx", "name", table: "regions")
        ]

        let grouped = MySQLIndexGrouping.group(rows)
        let index = try #require(grouped["orders"]?.first)
        #expect(index.columns == ["region_id", "note"])
        #expect(index.columnPrefixes == ["note": 32])
        #expect(index.isUnique)
        #expect(!index.isPrimary)
        #expect(grouped["regions"]?.map(\.name) == ["regions_name_idx"])
    }

    @Test("A functional key part is read from its expression, beside the plain columns")
    func functionalKeyPartsAreRead() throws {
        let indexes = grouped([
            catalogRow("PRIMARY", column: "id"),
            catalogRow("i_fn", column: nil, expression: "lower(`v`)", collation: "D"),
            catalogRow("i_mix", column: "id"),
            catalogRow("i_mix", column: nil, expression: "coalesce(`a`,`b`)")
        ])

        let function = try #require(indexes["i_fn"])
        #expect(function.columns == ["lower(`v`)"])
        #expect(function.expressions == ["lower(`v`)"])

        let mixed = try #require(indexes["i_mix"])
        #expect(mixed.columns == ["id", "coalesce(`a`,`b`)"])
        #expect(mixed.expressions == ["coalesce(`a`,`b`)"])
        #expect(mixed.ddlMethodAndKeys == nil)
    }

    @Test("The catalog's escaping is taken off an expression, which then reads as SHOW CREATE TABLE writes it")
    func catalogEscapingIsRemoved() throws {
        let raw = #"concat(`a`,_utf8mb4\'it\\\'s\',_utf8mb4\'\\\\n\',_utf8mb4\'x\\ny\')"#
        let index = try #require(grouped([catalogRow("i_q", column: nil, expression: raw)])["i_q"])
        #expect(index.expressions == [#"concat(`a`,_utf8mb4'it\'s',_utf8mb4'\\n',_utf8mb4'x\ny')"#])
    }

    @Test("A row with neither a column nor an expression is not a key part")
    func unreadableRowIsDropped() {
        #expect(catalogRow("i_fn", column: nil, expression: nil) == nil)
    }

    @Test("A descending key part is kept in the server's own key spelling")
    func descendingKeysAreSpelled() throws {
        let indexes = grouped([
            catalogRow("i_desc", column: "v", collation: "D"),
            catalogRow("i_desc", column: "id"),
            catalogRow("i_fn", column: nil, expression: "lower(`v`)", collation: "D"),
            catalogRow("i_ft", column: "body", collation: nil, type: "FULLTEXT")
        ])

        #expect(indexes["i_desc"]?.ddlMethodAndKeys == "(`v` DESC, `id`) USING BTREE")
        #expect(indexes["i_fn"]?.ddlMethodAndKeys == "((lower(`v`)) DESC) USING BTREE")
        #expect(indexes["i_ft"]?.ddlMethodAndKeys == nil)
    }
}
