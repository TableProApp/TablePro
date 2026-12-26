//
//  RedisStatementGeneratorTests.swift
//  TableProTests
//
//  Tests for RedisStatementGenerator (compiled via symlink from RedisDriverPlugin).
//

import Foundation
import TableProPluginKit
import TableProRedisCore
import Testing

struct RedisStatementGeneratorTests {
    // MARK: - INSERT

    @Test("Basic insert generates a SET that refuses an existing key")
    func basicInsert() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "cache:",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .insert,
            cellChanges: [],
            originalRow: nil
        )

        let insertedData: [Int: [PluginCellValue]] = [
            0: ["cache:mykey", "hello", nil]
        ]

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: insertedData,
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "MUSTAPPLY SET cache:mykey hello NX")
    }

    @Test("Insert with TTL sets the expiry in the same SET, so a refused insert never touches the existing key's TTL")
    func insertWithTtl() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .insert,
            cellChanges: [],
            originalRow: nil
        )

        let insertedData: [Int: [PluginCellValue]] = [
            0: ["session:abc", "data", "3600"]
        ]

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: insertedData,
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "MUSTAPPLY SET session:abc data EX 3600 NX")
    }

    @Test("Insert with TTL=0 generates SET only")
    func insertWithZeroTtl() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .insert,
            cellChanges: [],
            originalRow: nil
        )

        let insertedData: [Int: [PluginCellValue]] = [
            0: ["mykey", "value", "0"]
        ]

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: insertedData,
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "MUSTAPPLY SET mykey value NX")
    }

    @Test("Insert with a negative TTL other than -1 is refused, not written without its expiry")
    func insertWithNegativeTtl() {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )
        let change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)

        #expect(throws: PluginRowWriteRefusal.self) {
            try gen.generateRowWrites(
                from: [change],
                insertedRowData: [0: ["mykey", "value", "-5"]],
                deletedRowIndices: [],
                insertedRowIndices: [0]
            )
        }
    }

    @Test("Insert with TTL -1 generates SET only")
    func insertWithNoExpiryTtl() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )
        let change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [0: ["mykey", "value", "-1"]],
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )

        #expect(results.map(\.statement) == ["MUSTAPPLY SET mykey value NX"])
    }

    @Test("Insert without key is refused")
    func insertWithoutKey() {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .insert,
            cellChanges: [],
            originalRow: nil
        )

        let insertedData: [Int: [PluginCellValue]] = [
            0: [nil, "value", nil]
        ]

        #expect(throws: PluginRowWriteRefusal(rowIndex: 0, reason: "A new key needs a name.")) {
            try gen.generateRowWrites(
                from: [change],
                insertedRowData: insertedData,
                deletedRowIndices: [],
                insertedRowIndices: [0]
            )
        }
    }

    @Test("Insert with empty key is refused")
    func insertEmptyKey() {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .insert,
            cellChanges: [],
            originalRow: nil
        )

        let insertedData: [Int: [PluginCellValue]] = [
            0: ["", "value", nil]
        ]

        #expect(throws: PluginRowWriteRefusal(rowIndex: 0, reason: "A new key needs a name.")) {
            try gen.generateRowWrites(
                from: [change],
                insertedRowData: insertedData,
                deletedRowIndices: [],
                insertedRowIndices: [0]
            )
        }
    }

    @Test("Insert with nil value uses empty string")
    func insertNilValueUsesEmpty() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .insert,
            cellChanges: [],
            originalRow: nil
        )

        let insertedData: [Int: [PluginCellValue]] = [
            0: ["mykey", nil, nil]
        ]

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: insertedData,
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "MUSTAPPLY SET mykey \"\" NX")
    }

    @Test("Insert uses cellChanges as fallback")
    func insertFallbackToCellChanges() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .insert,
            cellChanges: [
                (columnIndex: 0, columnName: "Key", oldValue: nil, newValue: "newkey"),
                (columnIndex: 1, columnName: "Value", oldValue: nil, newValue: "newval")
            ],
            originalRow: nil
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "MUSTAPPLY SET newkey newval NX")
    }

    @Test("Insert not in insertedRowIndices is skipped")
    func insertNotInIndices() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 5,
            type: .insert,
            cellChanges: [],
            originalRow: nil
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [5: ["key", "val", nil]],
            deletedRowIndices: [],
            insertedRowIndices: [0] // does not contain 5
        )

        #expect(results.isEmpty)
    }

    // MARK: - UPDATE

    @Test("Update value generates a SET that keeps the key's TTL")
    func updateValue() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 1, columnName: "Value", oldValue: "old", newValue: "new")
            ],
            originalRow: ["mykey", "old", "3600"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "SET mykey new KEEPTTL")
    }

    @Test("Update key writes the value to the old key, then renames only onto a free name")
    func updateKey() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 0, columnName: "Key", oldValue: "oldkey", newValue: "newkey"),
                (columnIndex: 1, columnName: "Value", oldValue: "val", newValue: "val2")
            ],
            originalRow: ["oldkey", "val", "-1"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 2)
        #expect(results[0].statement == "SET oldkey val2 KEEPTTL")
        #expect(results[1].statement == "MUSTAPPLY RENAMENX oldkey newkey")
    }

    @Test("Update key only (no value change) generates just the guarded rename")
    func updateKeyOnly() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 0, columnName: "Key", oldValue: "oldkey", newValue: "newkey")
            ],
            originalRow: ["oldkey", "val", "-1"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "MUSTAPPLY RENAMENX oldkey newkey")
    }

    @Test("Update TTL generates EXPIRE")
    func updateTtl() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 2, columnName: "TTL", oldValue: "3600", newValue: "7200")
            ],
            originalRow: ["mykey", "value", "3600"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "EXPIRE mykey 7200")
    }

    @Test("Remove TTL (set to nil) generates PERSIST")
    func removeTtlNil() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 2, columnName: "TTL", oldValue: "3600", newValue: nil)
            ],
            originalRow: ["mykey", "value", "3600"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "PERSIST mykey")
    }

    @Test("Remove TTL (set to -1) generates PERSIST")
    func removeTtlMinusOne() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 2, columnName: "TTL", oldValue: "3600", newValue: "-1")
            ],
            originalRow: ["mykey", "value", "3600"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "PERSIST mykey")
    }

    @Test("Update with empty cellChanges produces no statements")
    func updateEmptyCellChanges() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [],
            originalRow: ["mykey", "value", "-1"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.isEmpty)
    }

    @Test("Update without original row key is refused")
    func updateNoKey() {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 1, columnName: "Value", oldValue: "a", newValue: "b")
            ],
            originalRow: nil
        )

        let refusal = PluginRowWriteRefusal(
            rowIndex: 0, reason: "This key's name is not text, so it cannot be addressed from the grid."
        )
        #expect(throws: refusal) {
            try gen.generateRowWrites(
                from: [change],
                insertedRowData: [:],
                deletedRowIndices: [],
                insertedRowIndices: []
            )
        }
    }

    // MARK: - DELETE

    @Test("Single delete generates DEL command")
    func singleDelete() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .delete,
            cellChanges: [],
            originalRow: ["mykey", "value", "-1"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [0],
            insertedRowIndices: []
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "DEL mykey")
    }

    @Test("A deleted key with a semicolon or an edge blank is quoted, so a history replay deletes that key", arguments: [
        "a;b", "user\u{A0}", "hello\u{3000}", "k\u{200B}"
    ])
    func deleteQuotesSeparatorsAndBlanks(key: String) throws {
        let gen = RedisStatementGenerator(namespaceName: "", columns: ["Key", "Value", "TTL"])
        let change = PluginRowChange(rowIndex: 0, type: .delete, cellChanges: [], originalRow: [.text(key), "v", "-1"])
        let results = try gen.generateRowWrites(
            from: [change], insertedRowData: [:], deletedRowIndices: [0], insertedRowIndices: []
        )
        let statement = try #require(results.first?.statement)
        #expect(RedisCommandSplitter.commands(in: statement + ";").count == 1)
        let op = try RedisCommandParser.parse(statement + ";")
        guard case .del(let keys) = op else {
            Issue.record("Expected .del, got \(op)")
            return
        }
        #expect(keys == [key])
    }

    @Test("Bulk delete batches keys into single DEL command")
    func bulkDelete() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let changes = [
            PluginRowChange(rowIndex: 0, type: .delete, cellChanges: [], originalRow: ["key1", "v1", "-1"]),
            PluginRowChange(rowIndex: 1, type: .delete, cellChanges: [], originalRow: ["key2", "v2", "-1"]),
            PluginRowChange(rowIndex: 2, type: .delete, cellChanges: [], originalRow: ["key3", "v3", "-1"])
        ]

        let results = try gen.generateRowWrites(
            from: changes,
            insertedRowData: [:],
            deletedRowIndices: [0, 1, 2],
            insertedRowIndices: []
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "DEL key1 key2 key3")
    }

    /// A cluster splits a DEL by slot, and one slot can refuse after another ran. Deleting a slot
    /// per statement makes each one all or nothing, so a save can say how many went through.
    @Test("On a partitioned keyspace each hash slot gets its own DEL")
    func deletePerHashSlot() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"],
            deleteBatching: .perHashSlot
        )
        let changes = ["allowed:1", "forbidden:1", "{u}a", "{u}b"].enumerated().map { index, key in
            PluginRowChange(rowIndex: index, type: .delete, cellChanges: [], originalRow: [.text(key), "v", "-1"])
        }

        let results = try gen.generateRowWrites(
            from: changes,
            insertedRowData: [:],
            deletedRowIndices: [0, 1, 2, 3],
            insertedRowIndices: []
        )

        #expect(results.map(\.statement) == ["DEL allowed:1", "DEL forbidden:1", "DEL {u}a {u}b"])
    }

    @Test("Per-slot deletes quote each key the way a single DEL does")
    func deletePerHashSlotQuotes() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"],
            deleteBatching: .perHashSlot
        )
        let changes = ["{s} one", "{s}\"two\""].enumerated().map { index, key in
            PluginRowChange(rowIndex: index, type: .delete, cellChanges: [], originalRow: [.text(key), "v", "-1"])
        }

        let results = try gen.generateRowWrites(
            from: changes,
            insertedRowData: [:],
            deletedRowIndices: [0, 1],
            insertedRowIndices: []
        )

        #expect(results.map(\.statement) == ["DEL \"{s} one\" \"{s}\\\"two\\\"\""])
    }

    @Test("Delete not in deletedRowIndices is skipped")
    func deleteNotInIndices() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 5,
            type: .delete,
            cellChanges: [],
            originalRow: ["mykey", "val", "-1"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [0], // does not contain 5
            insertedRowIndices: []
        )

        #expect(results.isEmpty)
    }

    @Test("Delete without original row key is refused")
    func deleteNoOriginalRow() {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .delete,
            cellChanges: [],
            originalRow: nil
        )

        let refusal = PluginRowWriteRefusal(
            rowIndex: 0, reason: "This key's name is not text, so it cannot be addressed from the grid."
        )
        #expect(throws: refusal) {
            try gen.generateRowWrites(
                from: [change],
                insertedRowData: [:],
                deletedRowIndices: [0],
                insertedRowIndices: []
            )
        }
    }

    // MARK: - Values with Spaces

    @Test("Values with spaces are quoted")
    func valuesWithSpacesQuoted() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .insert,
            cellChanges: [],
            originalRow: nil
        )

        let insertedData: [Int: [PluginCellValue]] = [
            0: ["my key", "hello world", nil]
        ]

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: insertedData,
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "MUSTAPPLY SET \"my key\" \"hello world\" NX")
    }

    @Test("Values with quotes are escaped")
    func valuesWithQuotesEscaped() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .insert,
            cellChanges: [],
            originalRow: nil
        )

        let insertedData: [Int: [PluginCellValue]] = [
            0: ["key", "say \"hello\"", nil]
        ]

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: insertedData,
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "MUSTAPPLY SET key \"say \\\"hello\\\"\" NX")
    }

    // MARK: - Mixed Operations

    @Test("Mixed insert, update, and delete in one batch")
    func mixedOperations() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let changes = [
            PluginRowChange(
                rowIndex: 0,
                type: .insert,
                cellChanges: [],
                originalRow: nil
            ),
            PluginRowChange(
                rowIndex: 1,
                type: .update,
                cellChanges: [
                    (columnIndex: 1, columnName: "Value", oldValue: "old", newValue: "new")
                ],
                originalRow: ["existingkey", "old", "-1"]
            ),
            PluginRowChange(
                rowIndex: 2,
                type: .delete,
                cellChanges: [],
                originalRow: ["delkey", "val", "-1"]
            )
        ]

        let insertedData: [Int: [PluginCellValue]] = [
            0: ["newkey", "newval", nil]
        ]

        let results = try gen.generateRowWrites(
            from: changes,
            insertedRowData: insertedData,
            deletedRowIndices: [2],
            insertedRowIndices: [0]
        )

        #expect(results.count == 3)
        #expect(results[0].statement == "MUSTAPPLY SET newkey newval NX")
        #expect(results[1].statement == "SET existingkey new KEEPTTL")
        #expect(results[2].statement == "DEL delkey")
    }

    @Test("Update value and TTL together")
    func updateValueAndTtl() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 1, columnName: "Value", oldValue: "old", newValue: "new"),
                (columnIndex: 2, columnName: "TTL", oldValue: "-1", newValue: "300")
            ],
            originalRow: ["mykey", "old", "-1"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 2)
        #expect(results[0].statement == "SET mykey new KEEPTTL")
        #expect(results[1].statement == "EXPIRE mykey 300")
    }

    @Test("Update key, value, and TTL together")
    func updateKeyValueAndTtl() throws {
        let gen = RedisStatementGenerator(
            namespaceName: "",
            columns: ["Key", "Value", "TTL"]
        )

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 0, columnName: "Key", oldValue: "oldkey", newValue: "newkey"),
                (columnIndex: 1, columnName: "Value", oldValue: "old", newValue: "new"),
                (columnIndex: 2, columnName: "TTL", oldValue: "-1", newValue: "600")
            ],
            originalRow: ["oldkey", "old", "-1"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 3)
        #expect(results[0].statement == "SET oldkey new KEEPTTL")
        #expect(results[1].statement == "EXPIRE oldkey 600")
        #expect(results[2].statement == "MUSTAPPLY RENAMENX oldkey newkey")
    }
}

struct RedisStatementGeneratorBrowseColumnTests {
    private static let browseColumns = ["Key", "Type", "TTL", "Length", "Value"]

    @Test("A string value update still resolves with the Length column present")
    func valueUpdateWithLengthColumn() throws {
        let gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns)

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 4, columnName: "Value", oldValue: "old", newValue: "new")
            ],
            originalRow: ["mykey", "STRING", "-1", "3", "old"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "SET mykey new KEEPTTL")
    }

    @Test("A whole string value is written back, however long it is")
    func longValueIsWrittenWhole() throws {
        let gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns)
        let long = String(repeating: "a", count: 5_000)

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 4, columnName: "Value", oldValue: "old", newValue: PluginCellValue.text(long))
            ],
            originalRow: ["mykey", "STRING", "-1", "3", "old"]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "SET mykey \(long) KEEPTTL")
    }

    @Test("A collection value update is refused so the structure survives")
    func collectionValueUpdateRefused() {
        let gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns)

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 4, columnName: "Value", oldValue: "[\"a\"]", newValue: "[\"b\"]")
            ],
            originalRow: ["mylist", "LIST", "-1", "1", "[\"a\"]"]
        )

        let refusal = PluginRowWriteRefusal(
            rowIndex: 0,
            reason: "The value of a list key cannot be edited in the grid. Change it with a command in the query editor."
        )
        #expect(throws: refusal) {
            try gen.generateRowWrites(
                from: [change],
                insertedRowData: [:],
                deletedRowIndices: [],
                insertedRowIndices: []
            )
        }
    }

    /// The Type cell is NULL when the server would not say, and `SET` over a hash the user cannot
    /// see replaces the hash.
    @Test("A value update on a key of unknown type is refused")
    func unknownTypeValueUpdateRefused() {
        let gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns)

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 4, columnName: "Value", oldValue: nil, newValue: "new")
            ],
            originalRow: ["other:h", nil, nil, nil, nil]
        )

        let refusal = PluginRowWriteRefusal(
            rowIndex: 0, reason: "The key's type is unknown, so its value cannot be written safely."
        )
        #expect(throws: refusal) {
            try gen.generateRowWrites(
                from: [change],
                insertedRowData: [:],
                deletedRowIndices: [],
                insertedRowIndices: []
            )
        }
    }

    @Test("A key of unknown type still takes a TTL change")
    func unknownTypeTtlUpdateApplies() throws {
        let gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns)

        let change = PluginRowChange(
            rowIndex: 0,
            type: .update,
            cellChanges: [
                (columnIndex: 2, columnName: "TTL", oldValue: nil, newValue: "60")
            ],
            originalRow: ["other:h", nil, nil, nil, nil]
        )

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [:],
            deletedRowIndices: [],
            insertedRowIndices: []
        )

        #expect(results.map(\.statement) == ["EXPIRE other:h 60"])
    }

    @Test("An insert reads its cells by name, not by position")
    func insertResolvesColumnsByName() throws {
        let gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns)

        let change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        let insertedData: [Int: [PluginCellValue]] = [
            0: ["mykey", "STRING", "600", nil, "hello"]
        ]

        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: insertedData,
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )

        #expect(results.count == 1)
        #expect(results[0].statement == "MUSTAPPLY SET mykey hello EX 600 NX")
    }

    @Test("A new hash stores each JSON field value as the text it was written as")
    func hashInsertKeepsJSONValues() throws {
        var gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns)
        gen.stagingToken = { "t" }
        let change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        let value = #"{"s": "t", "n": 2, "on": true, "none": null, "nested": {"x": 1}, "list": [1, 2]}"#
        let results = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [0: ["h", "hash", nil, nil, .text(value)]],
            deletedRowIndices: [],
            insertedRowIndices: [0]
        )
        #expect(results.first?.statement
            == #"HSET h:tablepro-staging:t list [1,2] n 2 nested "{\"x\":1}" none null on true s t"#)
    }
}

// HSET, RPUSH, SADD and ZADD write into a key that already exists, so a new collection row is
// built under a staging key and moved onto its name only when the name is free.
struct RedisCollectionInsertTests {
    private static let browseColumns = ["Key", "Type", "TTL", "Length", "Value"]

    private func statements(key: String, type: String, ttl: PluginCellValue = nil, value: PluginCellValue) throws -> [String] {
        var gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns)
        gen.stagingToken = { "t" }
        let change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        return try gen.generateRowWrites(
            from: [change],
            insertedRowData: [0: [.text(key), .text(type), ttl, nil, value]],
            deletedRowIndices: [],
            insertedRowIndices: [0]
        ).map { $0.statement }
    }

    @Test("Each collection type is built under a staging key and renamed only onto a free name", arguments: [
        ("list", "RPUSH queue:tablepro-staging:t job"),
        ("set", "SADD queue:tablepro-staging:t job"),
        ("zset", "ZADD queue:tablepro-staging:t 0 job"),
        ("hash", "HSET queue:tablepro-staging:t value job")
    ])
    func collectionInsertIsStaged(type: String, write: String) throws {
        #expect(try statements(key: "queue", type: type, value: "job") == [
            write,
            "MUSTAPPLY RENAMENX queue:tablepro-staging:t queue",
            "DEL queue:tablepro-staging:t"
        ])
    }

    @Test("A copied collection is written entry by entry from the JSON the grid shows", arguments: [
        ("list", #"["a","b c","a"]"#, #"RPUSH copy:tablepro-staging:t a "b c" a"#),
        ("set", #"["a","b"]"#, "SADD copy:tablepro-staging:t a b"),
        ("zset", #"[["m","3"],["n o","-1.5"],["z","inf"]]"#, #"ZADD copy:tablepro-staging:t 3 m -1.5 "n o" inf z"#),
        ("list", #"["[1,2]","{\"id\":7}"]"#, #"RPUSH copy:tablepro-staging:t [1,2] "{\"id\":7}""#),
        ("list", #"["", "\u0000"]"#, #"RPUSH copy:tablepro-staging:t "" "\x00""#),
        ("list", #"[1, true, {"id": 7}]"#, #"RPUSH copy:tablepro-staging:t 1 true "{\"id\":7}""#),
        ("zset", #"[["m", 3]]"#, "ZADD copy:tablepro-staging:t 3 m")
    ])
    func copiedCollectionKeepsItsEntries(type: String, value: String, write: String) throws {
        #expect(try statements(key: "copy", type: type, value: .text(value)).first == write)
    }

    @Test("Text that is not the JSON the grid shows stays one entry", arguments: [
        ("list", "[draft", #"RPUSH copy:tablepro-staging:t [draft"#),
        ("set", #"{"id":7}"#, #"SADD copy:tablepro-staging:t "{\"id\":7}""#),
        ("zset", #"["m"]"#, #"ZADD copy:tablepro-staging:t 0 "[\"m\"]""#),
        ("zset", #"[["m","high"]]"#, #"ZADD copy:tablepro-staging:t 0 "[[\"m\",\"high\"]]""#)
    ])
    func otherTextIsOneEntry(type: String, value: String, write: String) throws {
        #expect(try statements(key: "copy", type: type, value: .text(value)).first == write)
    }

    @Test("The expiry is set on the staging key, which the rename carries over")
    func stagedInsertCarriesItsTTL() throws {
        #expect(try statements(key: "queue", type: "list", ttl: "60", value: "job") == [
            "RPUSH queue:tablepro-staging:t job",
            "EXPIRE queue:tablepro-staging:t 60",
            "MUSTAPPLY RENAMENX queue:tablepro-staging:t queue",
            "DEL queue:tablepro-staging:t"
        ])
    }

    @Test("A string insert keeps its single SET NX")
    func stringInsertIsNotStaged() throws {
        #expect(try statements(key: "queue", type: "string", value: "job") == ["MUSTAPPLY SET queue job NX"])
    }

    @Test("Every statement of a staged insert names the row it writes")
    func stagedStatementsNameTheRow() throws {
        var gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns)
        gen.stagingToken = { "t" }
        let change = PluginRowChange(rowIndex: 3, type: .insert, cellChanges: [], originalRow: nil)
        let writes = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [3: ["queue", "list", nil, nil, "job"]],
            deletedRowIndices: [],
            insertedRowIndices: [3]
        )
        #expect(writes.count == 3)
        #expect(writes.allSatisfy { $0.rowIndices == [3] })
    }

    // An ACL key pattern such as `~app:*` admits the staging key only when it starts with the key.
    @Test("On a cluster a staging key starts with its key and hashes to the key's slot", arguments: [
        "queue", "app:1", "user:{42}:profile", "{tenant}", "a}b", "{}x}", "x{", "}{", "user:{}{7}"
    ])
    func clusterStagingKeySharesTheSlot(key: String) throws {
        let staging = try #require(RedisConditionalWrite.stagingKey(for: key, token: "t", partitioned: true))
        #expect(staging.hasPrefix(key + RedisConditionalWrite.stagingMarker + "t"))
        #expect(RedisKeySlot.slot(for: staging) == RedisKeySlot.slot(for: key))
        #expect(RedisConditionalWrite.stagingToken(in: staging) == "t")
    }

    @Test("A tagged key keeps its tag, so its staging key needs no counter")
    func taggedKeyNeedsNoCounter() {
        #expect(RedisConditionalWrite.stagingKey(for: "user:{42}:profile", token: "t", partitioned: true)
            == "user:{42}:profile:tablepro-staging:t")
    }

    @Test("Without a cluster the staging key is the key and the marker, with no braces")
    func standaloneStagingKeyIsTheKeyWithASuffix() {
        #expect(RedisConditionalWrite.stagingKey(for: "app:1", token: "t", partitioned: false) == "app:1:tablepro-staging:t")
    }

    @Test("The grid on a cluster stages a key in its own slot")
    func clusterGridInsertIsStagedInTheKeysSlot() throws {
        var gen = RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns, partitionsKeyspace: true)
        gen.stagingToken = { "t" }
        let change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        let statements = try gen.generateRowWrites(
            from: [change],
            insertedRowData: [0: ["app:1", "list", nil, nil, "job"]],
            deletedRowIndices: [],
            insertedRowIndices: [0]
        ).map { $0.statement }
        let staging = try #require(statements.first?.split(separator: " ").dropFirst().first.map(String.init))
        #expect(staging.hasPrefix("app:1:tablepro-staging:t"))
        #expect(RedisKeySlot.slot(for: staging) == RedisKeySlot.slot(for: "app:1"))
        #expect(statements.last == "DEL \(staging)")
    }

    @Test("The staging token is read past the last marker, without the slot counter")
    func stagingTokenIsReadPastTheLastMarker() {
        #expect(RedisConditionalWrite.stagingToken(in: "a:tablepro-staging:old:tablepro-staging:t.42") == "t")
        #expect(RedisConditionalWrite.stagingToken(in: "queue") == nil)
    }
}

struct RedisStatementGeneratorRefusalTests {
    private static let browseColumns = ["Key", "Type", "TTL", "Length", "Value"]
    private static let stringRow: [PluginCellValue] = ["mykey", "string", "-1", "3", "old"]
    private static let invalidTTL = "TTL has to be a whole number of seconds above 0, or -1 or NULL for no expiry."

    private func generator(batching: RedisDeleteBatching = .singleCommand) -> RedisStatementGenerator {
        RedisStatementGenerator(namespaceName: "", columns: Self.browseColumns, deleteBatching: batching)
    }

    private func edit(
        _ cells: [(columnIndex: Int, columnName: String, oldValue: PluginCellValue, newValue: PluginCellValue)],
        original: [PluginCellValue] = RedisStatementGeneratorRefusalTests.stringRow
    ) -> PluginRowChange {
        PluginRowChange(rowIndex: 0, type: .update, cellChanges: cells, originalRow: original)
    }

    private func writes(for changes: [PluginRowChange], deleting: Set<Int> = []) throws -> [PluginRowWrite] {
        try generator().generateRowWrites(
            from: changes, insertedRowData: [:], deletedRowIndices: deleting, insertedRowIndices: []
        )
    }

    @Test("A Value edit on a list key refuses the row even beside a TTL edit it could write")
    func collectionValueBesideTtlRefusesTheRow() {
        let change = edit(
            [
                (columnIndex: 4, columnName: "Value", oldValue: "[\"a\"]", newValue: "[\"b\"]"),
                (columnIndex: 2, columnName: "TTL", oldValue: "-1", newValue: "60"),
            ],
            original: ["mylist", "list", "-1", "1", "[\"a\"]"]
        )
        let refusal = PluginRowWriteRefusal(
            rowIndex: 0,
            reason: "The value of a list key cannot be edited in the grid. Change it with a command in the query editor."
        )
        #expect(throws: refusal) { try writes(for: [change]) }
    }

    @Test("A Value set to NULL is refused")
    func nullValueRefused() {
        let change = edit([(columnIndex: 4, columnName: "Value", oldValue: "old", newValue: .null)])
        let refusal = PluginRowWriteRefusal(
            rowIndex: 0, reason: "Redis cannot store NULL as a value. Enter an empty value instead."
        )
        #expect(throws: refusal) { try writes(for: [change]) }
    }

    @Test("A TTL that is not a number of seconds above 0 is refused", arguments: ["0", "-5", "abc", ""])
    func invalidTtlUpdateRefused(ttl: String) {
        let change = edit([(columnIndex: 2, columnName: "TTL", oldValue: "-1", newValue: .text(ttl))])
        #expect(throws: PluginRowWriteRefusal(rowIndex: 0, reason: Self.invalidTTL)) { try writes(for: [change]) }
    }

    @Test("A new key whose TTL is not a number is refused")
    func invalidTtlInsertRefused() {
        let change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        #expect(throws: PluginRowWriteRefusal(rowIndex: 0, reason: Self.invalidTTL)) {
            try generator().generateRowWrites(
                from: [change],
                insertedRowData: [0: ["k", "string", "soon", .null, "v"]],
                deletedRowIndices: [],
                insertedRowIndices: [0]
            )
        }
    }

    @Test("A new key of a type the grid cannot build is refused")
    func unsupportedInsertTypeRefused() {
        let change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        let refusal = PluginRowWriteRefusal(
            rowIndex: 0,
            reason: "A stream key cannot be added from the grid. Add it with a command in the query editor."
        )
        #expect(throws: refusal) {
            try generator().generateRowWrites(
                from: [change],
                insertedRowData: [0: ["events", "STREAM", .null, .null, "x"]],
                deletedRowIndices: [],
                insertedRowIndices: [0]
            )
        }
    }

    @Test("A Type edit on an existing key is refused")
    func typeEditRefused() {
        let change = edit([
            (columnIndex: 4, columnName: "Value", oldValue: "old", newValue: "new"),
            (columnIndex: 1, columnName: "Type", oldValue: "string", newValue: "hash"),
        ])
        let refusal = PluginRowWriteRefusal(rowIndex: 0, reason: "“Type” cannot be changed from the grid.")
        #expect(throws: refusal) { try writes(for: [change]) }
    }

    @Test("A key renamed to NULL is refused")
    func keyRenamedToNullRefused() {
        let change = edit([
            (columnIndex: 0, columnName: "Key", oldValue: "mykey", newValue: .null),
            (columnIndex: 4, columnName: "Value", oldValue: "old", newValue: "new"),
        ])
        let refusal = PluginRowWriteRefusal(rowIndex: 0, reason: "A key can only be renamed to text.")
        #expect(throws: refusal) { try writes(for: [change]) }
    }

    @Test("Every command names the change it writes, and a per-slot DEL names the rows in its slot")
    func writesNameTheirChanges() throws {
        let row: (String) -> [PluginCellValue] = { [.text($0), "string", "-1", "1", "v"] }
        let changes = [
            edit([(columnIndex: 2, columnName: "TTL", oldValue: "-1", newValue: "60")]),
            PluginRowChange(rowIndex: 1, type: .delete, cellChanges: [], originalRow: row("{u}a")),
            PluginRowChange(rowIndex: 2, type: .delete, cellChanges: [], originalRow: row("x")),
            PluginRowChange(rowIndex: 3, type: .delete, cellChanges: [], originalRow: row("{u}b")),
        ]
        let written = try generator(batching: .perHashSlot).generateRowWrites(
            from: changes, insertedRowData: [:], deletedRowIndices: [1, 2, 3], insertedRowIndices: []
        )
        #expect(written.map(\.statement) == ["EXPIRE mykey 60", "DEL {u}a {u}b", "DEL x"])
        #expect(written.map(\.rowIndices) == [[0], [1, 3], [2]])
    }

    private static let shownInPart = PluginRowWriteRefusal(
        rowIndex: 0,
        reason: "The grid shows only the start of this value, so it cannot be edited here. "
            + "Change it with a command in the query editor."
    )

    @Test("A Value edit of a string longer than the grid reads is refused")
    func valueShownInPartRefused() {
        let change = edit(
            [(columnIndex: 4, columnName: "Value", oldValue: "start...", newValue: "start")],
            original: ["page:1", "string", "-1", .text(String(RedisStringPreview.byteLimit + 1)), "start..."]
        )
        #expect(throws: Self.shownInPart) { try writes(for: [change]) }
    }

    @Test("A string exactly as long as the grid reads is written")
    func valueAtTheLimitWritten() throws {
        let change = edit(
            [(columnIndex: 4, columnName: "Value", oldValue: "old", newValue: "new")],
            original: ["page:1", "string", "-1", .text(String(RedisStringPreview.byteLimit)), "old"]
        )
        #expect(try writes(for: [change]).map(\.statement) == ["SET page:1 new KEEPTTL"])
    }

    @Test("A TTL edit and a rename of a string shown in part still write")
    func otherEditsOfAShortenedRowWrite() throws {
        let change = edit(
            [
                (columnIndex: 2, columnName: "TTL", oldValue: "-1", newValue: "60"),
                (columnIndex: 0, columnName: "Key", oldValue: "page:1", newValue: "page:2"),
            ],
            original: ["page:1", "string", "-1", "900000", "start..."]
        )
        #expect(try writes(for: [change]).map(\.statement) == ["EXPIRE page:1 60", "MUSTAPPLY RENAMENX page:1 page:2"])
    }

    @Test("Without a length, a Value cell that filled the read range is refused")
    func unknownLengthFilledRangeRefused() throws {
        let filled = String(repeating: "a", count: RedisStringPreview.byteLimit - 3) + RedisStringPreview.marker
        let refused = edit(
            [(columnIndex: 4, columnName: "Value", oldValue: .text(filled), newValue: "b")],
            original: ["page:1", "string", "-1", .null, .text(filled)]
        )
        #expect(throws: Self.shownInPart) { try writes(for: [refused]) }

        let short = edit(
            [(columnIndex: 4, columnName: "Value", oldValue: "old", newValue: "new")],
            original: ["page:1", "string", "-1", .null, "old"]
        )
        #expect(try writes(for: [short]).map(\.statement) == ["SET page:1 new KEEPTTL"])
    }
}

// The app sends a new row with its Length left to a default, and a copied one with the row it was filled from.
struct RedisCopiedRowInsertTests {
    private static let columns = RedisPluginDriver.keyBrowseColumns

    private static let partRefusal = PluginRowWriteRefusal(
        rowIndex: 0,
        reason: "This row holds only the part of a value the grid shows, so adding it would store that part. "
            + "Add the key with a command in the query editor."
    )
    private static let binaryRefusal = PluginRowWriteRefusal(
        rowIndex: 0,
        reason: "This row holds binary entries the grid shows as Base64, so adding it would store that text. "
            + "Copy the key with a command in the query editor."
    )

    private var driver: RedisPluginDriver {
        RedisPluginDriver(config: DriverConnectionConfig(
            host: "127.0.0.1", port: 6_379, username: "", password: "", database: "0"
        ))
    }

    private func insert(
        type: String, value: PluginCellValue, defaults: Set<Int> = [3], copiedFrom source: [PluginCellValue]? = nil
    ) throws -> [String] {
        var change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: source)
        change.defaultColumns = defaults
        return try driver.generateRowWrites(
            table: "", schema: nil, columns: Self.columns, primaryKeyColumns: ["Key"], changes: [change],
            insertedRowData: [0: ["copy", .text(type), nil, "__DEFAULT__", value]],
            deletedRowIndices: [], insertedRowIndices: [0]
        )?.map(\.statement) ?? []
    }

    // Browses one key, then has a driver connected later add a copy of the row, its type and value edited or as shown.
    private func duplicate(
        type: String,
        length: RedisReply,
        preview: RedisReply,
        editedType: String? = nil,
        editedValue: PluginCellValue? = nil
    ) async throws -> [String] {
        let channel = StubRedisChannel([
            .array([.string("0"), .array([.string("k")])]), .status(type), .integer(-1), length, preview,
        ])
        let result = try await driver.executeOperation(
            try RedisCommandParser.parse("KEYBROWSE LIMIT 100 OFFSET 0"), connection: channel, startTime: Date()
        )
        let row = try #require(result.rows.first)
        return try insert(
            type: try editedType ?? #require(row[1].asText), value: editedValue ?? row[4], copiedFrom: row
        )
    }

    private static func scan(_ entries: [RedisReply]) -> RedisReply {
        .array([.string("0"), .array(entries)])
    }

    @Test("A new row is added although its Length is left to the server")
    func newRowIsAdded() throws {
        #expect(try insert(type: "string", value: "hello") == ["MUSTAPPLY SET copy hello NX"])
    }

    @Test("Any other cell of a new row left to a default is still refused")
    func otherDefaultsRefused() {
        #expect(throws: PluginRowWriteRefusal.self) { try insert(type: "string", value: "hello", defaults: [3, 4]) }
    }

    @Test("A string the grid showed in part is refused, as text and as bytes")
    func shortenedStringRefused() async {
        let limit = RedisStringPreview.byteLimit
        let shown: [RedisReply] = [
            .string(String(repeating: "a", count: limit)), .data(Data(repeating: 0xFF, count: limit)),
        ]
        for preview in shown {
            await #expect(throws: Self.partRefusal) {
                try await duplicate(type: "string", length: .integer(Int64(limit + 10)), preview: preview)
            }
        }
    }

    @Test("Editing the copy of a hash shown in part does not save the shown fields")
    func editedPartialHashRefused() async {
        let entries = (0..<100).flatMap { [RedisReply.string("f\($0)"), .string("v\($0)")] }
        await #expect(throws: Self.partRefusal) {
            try await duplicate(
                type: "hash", length: .integer(250), preview: Self.scan(entries), editedValue: #"{"f0":"edited"}"#
            )
        }
    }

    @Test("Editing the copy of a string over 64 KB does not save its start")
    func editedShortenedStringRefused() async {
        let limit = RedisStringPreview.byteLimit
        await #expect(throws: Self.partRefusal) {
            try await duplicate(
                type: "string", length: .integer(Int64(limit + 10)),
                preview: .string(String(repeating: "e", count: limit)), editedValue: "edited..."
            )
        }
    }

    @Test("Editing the copy of a set with a binary entry does not save the entry's Base64")
    func editedBinarySetRefused() async {
        await #expect(throws: Self.binaryRefusal) {
            try await duplicate(
                type: "set", length: .integer(2), preview: Self.scan([.data(Data([0xFE])), .string("a")]),
                editedValue: #"["/g==","b"]"#
            )
        }
    }

    @Test("Changing the type of the copy does not save a value shown in part")
    func retypedPartialCopyRefused() async {
        await #expect(throws: Self.partRefusal) {
            try await duplicate(
                type: "list", length: .integer(250), preview: .array([.string("r1"), .string("r2")]), editedType: "set"
            )
        }
    }

    @Test("A copy is judged by its own row's length when another key shows the same text whole")
    func sameTextShownWholeElsewhere() async throws {
        let text: PluginCellValue = #"["s1","s2"]"#
        #expect(try await duplicate(
            type: "list", length: .integer(2), preview: .array([.string("s1"), .string("s2")])
        ).count == 3)
        #expect(throws: Self.partRefusal) {
            try insert(type: "list", value: text, copiedFrom: ["k", "list", "-1", "250", text])
        }
    }

    @Test("An edit to a pasted row that lacks its length is judged by the value it was pasted with")
    func editedPasteRefused() async throws {
        let preview = RedisReply.array([.string("p1"), .string("p2")])
        await #expect(throws: Self.partRefusal) {
            try await duplicate(type: "list", length: .integer(250), preview: preview)
        }
        let pasted: [PluginCellValue] = ["k", "list", "-1", "DEFAULT", #"["p1","p2"]"#]
        #expect(throws: Self.partRefusal) {
            try insert(type: "list", value: #"["p1","edited"]"#, copiedFrom: pasted)
        }
    }

    @Test("A long string pasted whole with its length is added")
    func wholeLongStringPasted() throws {
        let long = String(repeating: "z", count: RedisStringPreview.byteLimit + 10)
        let pasted: [PluginCellValue] = ["k", "string", "-1", .text(String(long.count)), .text(long)]
        #expect(try insert(type: "string", value: .text(long), copiedFrom: pasted) == ["MUSTAPPLY SET copy \(long) NX"])
    }

    @Test("The copy of a key shown whole is saved with its edit")
    func editedWholeCopyWritten() async throws {
        let list = try await duplicate(
            type: "list", length: .integer(2), preview: .array([.string("w1"), .string("w2")]),
            editedValue: #"["w1","edited"]"#
        )
        #expect(list.first?.hasSuffix(" w1 edited") == true)
        let string = try await duplicate(
            type: "string", length: .integer(5), preview: .string("whole"), editedValue: "edited"
        )
        #expect(string == ["MUSTAPPLY SET copy edited NX"])
    }

    @Test("A string shown whole is copied")
    func wholeStringCopied() async throws {
        let statements = try await duplicate(type: "string", length: .integer(5), preview: .string("hello"))
        #expect(statements == ["MUSTAPPLY SET copy hello NX"])
    }

    @Test("A collection the grid showed in part is refused")
    func partialCollectionRefused() async {
        await #expect(throws: Self.partRefusal) {
            try await duplicate(type: "list", length: .integer(250), preview: .array([.string("a"), .string("b")]))
        }
        await #expect(throws: Self.partRefusal) {
            try await duplicate(type: "hash", length: .integer(3), preview: Self.scan([.string("f"), .string("v")]))
        }
    }

    @Test("A collection with a binary entry is refused, since the grid holds only its Base64")
    func binaryEntriesRefused() async {
        let blob = RedisReply.data(Data([0xFF]))
        await #expect(throws: Self.binaryRefusal) {
            try await duplicate(type: "set", length: .integer(2), preview: Self.scan([blob, .string("/w==")]))
        }
        await #expect(throws: Self.binaryRefusal) {
            try await duplicate(type: "zset", length: .integer(1), preview: .array([blob, .string("3")]))
        }
    }

    @Test("A list trimmed to the entries its preview held can be copied")
    func trimmedListCopied() async throws {
        let preview = RedisReply.array([.string("t1"), .string("t2")])
        await #expect(throws: Self.partRefusal) {
            try await duplicate(type: "list", length: .integer(250), preview: preview)
        }
        #expect(try await duplicate(type: "list", length: .integer(2), preview: preview).count == 3)
    }

    @Test("Hash fields that differ only in Unicode form are both copied")
    func unicodeFieldsKeptApart() async throws {
        let entries: [RedisReply] = [.string("e\u{301}"), .string("1"), .string("\u{E9}"), .string("2")]
        let statements = try await duplicate(type: "hash", length: .integer(2), preview: Self.scan(entries))
        let written = try #require(statements.first)
        let expected = Array(" e\u{301} 1 \u{E9} 2".utf8)
        #expect(Array(written.utf8.suffix(expected.count)) == expected)
    }

    @Test("The latest losses survive a store that has filled up")
    func fullStoreKeepsTheLatest() {
        let store = RedisShownValues(limit: 2)
        for value in ["a", "b", "c"] { store.remember(.part, showing: .text(value), of: .list) }
        #expect(["a", "b", "c", "d"].map { store.loss(of: .text($0), typeName: "list") } == [.part, .part, .part, nil])
    }

    @Test("A collection shown whole is copied entry by entry")
    func wholeCollectionCopied() async throws {
        let list = try await duplicate(
            type: "list", length: .integer(2), preview: .array([.string("a"), .string("b c")])
        )
        #expect(list.first?.hasSuffix(#" a "b c""#) == true)
        let sortedSet = try await duplicate(type: "zset", length: .integer(1), preview: .array([.string("m"), .string("3")]))
        #expect(sortedSet.first?.hasSuffix(" 3 m") == true)
    }
}
