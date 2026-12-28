#!/usr/bin/env bash
#
# Check that the count SQL Server reports for a grid save's UPDATE and DELETE is the rows the statement matched.
#
# MSSQLStatementGenerator tells the host each update and delete matches one row (PluginRowWrite.expectedRowCount), and
# the host then fails a save whose count is higher, or lower for an UPDATE. That is only right while these hold, and
# no unit test can see them because each depends on what the server sends and how db-lib reads it:
#
#   - An UPDATE that writes the value a row already holds still counts the row.
#   - An UPDATE or DELETE that matches nothing counts 0.
#   - A session left at SET NOCOUNT ON still reports the count, through the SET NOCOUNT OFF the statement carries.
#   - Rows an AFTER trigger writes are not added, with or without SET NOCOUNT ON inside the trigger, and an
#     INSTEAD OF trigger leaves the statement's own count.
#   - A keyless write's lookup finds both of two rows that read as the same text and hold different bytes, so the
#     host refuses the change: code page 932 reads 0xEEEF and 0xFA40 as U+2170. It finds both on a session left at
#     SET ROWCOUNT 1 too, and the session is still at 1 afterwards. On a session at SET IMPLICIT_TRANSACTIONS ON the
#     lookup opens no transaction, and the session is still at ON afterwards.
#   - A keyless write counts the rows its own match finds and writes only when it finds one, so with two rows alike
#     and no lookup ahead of it the update and the delete count 0 and change nothing. Inside an open transaction it
#     holds back no insert from another session (MSSQLSingleRowWrite).
#   - An update of a sql_variant counts 1 too, though its batch reads the row's type first (MSSQLVariantEdit). The new
#     value keeps that type, with a length, precision or scale that grew to hold it, or is nvarchar when the type does
#     not hold it whole. The literal an SQL export writes for each value restores the same type (MSSQLVariantType).
#   - A query's result names the type each sql_variant value holds, the same one on every way the app reads rows, and a
#     row copied with it stores that type. db-lib does not tell char, varchar, nchar and nvarchar apart, nor binary from
#     varbinary, so those are copied as nvarchar and varbinary.
#   - Every type comes back whole from MSSQLPluginDriver.valueTypeExpression, which a copy between connections and a
#     restore read it with, and an UPDATE that carries that type puts it back (PluginRowChange.valueTypes).
#   - Values bound for a sql_variant column go in beside NULLs, bytes and typed literals in one INSERT, and text of
#     4,001 to 8,000 ASCII characters goes in as varchar. Bound with no column type, the server refuses them.
#
# So this builds a harness from the real Plugins/MSSQLDriverPlugin sources, the TableProCore package and the shipped
# Libs/libsybdb.a, writes each statement with MSSQLStatementGenerator, runs it through MSSQLPluginDriver, and fails
# when a count differs. Verified against SQL Server 2022 CU14 with FreeTDS 1.4.22.
#
# Usage:
#   MSSQL_SA_PASSWORD=secret scripts/probes/check-mssql-keyed-row-counts.sh [host] [port] [user] [database]
#
# The database defaults to tablepro_row_count_check and is created when missing. Exits 1 when a check fails, 3 when it
# cannot run.

set -uo pipefail

HOST="${1:-127.0.0.1}"
PORT="${2:-1433}"
USER_NAME="${3:-sa}"
DATABASE="${4:-tablepro_row_count_check}"
PASSWORD="${MSSQL_SA_PASSWORD:-}"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

[ -f "$ROOT/Libs/libsybdb.a" ] || {
    echo "not found: Libs/libsybdb.a (run scripts/download-libs.sh)" >&2
    exit 3
}
[ -n "$PASSWORD" ] || {
    echo "no password: set MSSQL_SA_PASSWORD for the server at $HOST:$PORT" >&2
    exit 3
}
nc -z "$HOST" "$PORT" > /dev/null 2>&1 || {
    echo "no SQL Server listening at $HOST:$PORT" >&2
    exit 3
}

mkdir -p "$WORK/Sources/Check"
ln -s "$ROOT/Plugins/MSSQLDriverPlugin/CFreeTDS" "$WORK/CFreeTDS"
# The plugin target's sources: its folder plus the shared files the DriverPlugin template in project.yml adds.
for source in "$ROOT"/Plugins/MSSQLDriverPlugin/*.swift "$ROOT"/Plugins/Shared/PluginConnectTimeout.swift \
    "$ROOT"/Plugins/Shared/PluginQueryTimeout.swift "$ROOT"/Plugins/Shared/PluginURLSessionTaskBox.swift \
    "$ROOT"/Plugins/Shared/PluginRedirectRefusingDelegate.swift "$ROOT"/Plugins/Shared/PluginNameSpellings.swift; do
    [ -f "$source" ] && ln -s "$source" "$WORK/Sources/Check/$(basename "$source")"
done

cat > "$WORK/Package.swift" << MANIFEST
// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "MSSQLRowCountCheck",
    platforms: [.macOS(.v14)],
    dependencies: [.package(path: "$ROOT/Packages/TableProCore")],
    targets: [
        .systemLibrary(name: "CFreeTDS", path: "CFreeTDS"),
        .executableTarget(
            name: "Check",
            dependencies: [
                "CFreeTDS",
                .product(name: "TableProPluginKit", package: "TableProCore"),
                .product(name: "TableProCoreTypes", package: "TableProCore"),
                .product(name: "TableProMSSQLCore", package: "TableProCore"),
                .product(name: "TableProLogRedaction", package: "TableProCore"),
                .product(name: "TableProKerberos", package: "TableProCore"),
                .product(name: "TableProSQLQuoting", package: "TableProCore"),
                .product(name: "TableProSQLVocabulary", package: "TableProCore"),
            ],
            path: "Sources/Check",
            swiftSettings: [.swiftLanguageMode(.v6)],
            linkerSettings: [.unsafeFlags([
                "-L$ROOT/Libs", "-L$ROOT/Libs/dylibs", "-lsybdb", "-lssl.3", "-lcrypto.3", "-liconv",
                "-framework", "GSS", "-lcom_err", "-Xlinker", "-rpath", "-Xlinker", "$ROOT/Libs/dylibs",
            ])]
        ),
    ]
)
MANIFEST

cat > "$WORK/Sources/Check/Check.swift" << 'SWIFT'
import Foundation
import TableProMSSQLCore
import TableProPluginKit

@main
enum Check {
    nonisolated(unsafe) static var failures = 0

    static let database = ProcessInfo.processInfo.environment["TP_CHECK_DATABASE"] ?? "tablepro_row_count_check"
    static let columns = ["id", "a"]

    static func expect(_ condition: Bool, _ label: String, _ detail: @autoclosure () -> String = "") {
        if condition {
            print("PASS: \(label)")
        } else {
            failures += 1
            print("FAIL: \(label) \(detail())")
        }
    }

    static func connect(_ database: String) async throws -> MSSQLPluginDriver {
        let environment = ProcessInfo.processInfo.environment
        let config = DriverConnectionConfig(
            host: environment["TP_CHECK_HOST"] ?? "127.0.0.1",
            port: Int(environment["TP_CHECK_PORT"] ?? "") ?? 1433,
            username: environment["TP_CHECK_USER"] ?? "sa",
            password: environment["TP_CHECK_PASSWORD"] ?? "",
            database: database
        )
        let driver = MSSQLPluginDriver(config: config)
        try await driver.connect()
        return driver
    }

    static func main() async {
        setvbuf(stdout, nil, _IOLBF, 0)
        let driver: MSSQLPluginDriver
        do {
            let admin = try await connect("master")
            _ = try await admin.execute(query: "IF DB_ID(N'\(database)') IS NULL CREATE DATABASE [\(database)]")
            admin.disconnect()
            driver = try await connect(database)
        } catch {
            print("cannot connect: \(error)")
            exit(3)
        }
        do {
            try await run(driver)
        } catch {
            failures += 1
            print("FAIL: unexpected error \(error)")
        }
        print(failures == 0 ? "OK: every check passed" : "\(failures) check(s) failed")
        exit(failures == 0 ? 0 : 1)
    }

    static func update(id: String, to value: String) -> PluginRowChange {
        PluginRowChange(
            rowIndex: 0, type: .update,
            cellChanges: [(columnIndex: 1, columnName: "a", oldValue: .text(value), newValue: .text(value))],
            originalRow: [.text(id), .text(value)]
        )
    }

    static func delete(id: String) -> PluginRowChange {
        PluginRowChange(rowIndex: 0, type: .delete, cellChanges: [], originalRow: [.text(id), .text("1")])
    }

    static func write(_ change: PluginRowChange, keyed: Bool) throws -> PluginRowWrite {
        let generator = MSSQLStatementGenerator(
            qualifiedTable: "[dbo].[rc_t]", columns: columns, primaryKeyColumns: keyed ? ["id"] : []
        )
        let writes = try generator.rowWrites(
            for: [change], insertedRowData: [:],
            deletedRowIndices: change.type == .delete ? [0] : [], insertedRowIndices: []
        )
        guard let write = writes.first else { throw CocoaError(.featureUnsupported) }
        return write
    }

    static func count(_ write: PluginRowWrite, on driver: MSSQLPluginDriver) async throws -> Int {
        try await driver.executeParameterized(query: write.statement, parameters: write.parameters).rowsAffected
    }

    static func reset(_ driver: MSSQLPluginDriver, trigger: String?) async throws {
        _ = try await driver.execute(query: "IF OBJECT_ID(N'dbo.rc_t') IS NOT NULL DROP TABLE dbo.rc_t")
        _ = try await driver.execute(query: "IF OBJECT_ID(N'dbo.rc_audit') IS NOT NULL DROP TABLE dbo.rc_audit")
        _ = try await driver.execute(query: "CREATE TABLE dbo.rc_t (id INT PRIMARY KEY, a INT)")
        _ = try await driver.execute(query: "CREATE TABLE dbo.rc_audit (n INT)")
        _ = try await driver.execute(query: "INSERT INTO dbo.rc_t VALUES (1, 1), (2, 1), (3, 1)")
        if let trigger { _ = try await driver.execute(query: trigger) }
    }

    static func checkCounts(_ driver: MSSQLPluginDriver, _ label: String) async throws {
        let same = try write(update(id: "1", to: "1"), keyed: true)
        expect(same.expectedRowCount == 1, "\(label): a keyed update says it matches one row")
        let sameCount = try await count(same, on: driver)
        expect(sameCount == 1, "\(label): a keyed update writing the value the row holds counts 1", "got \(sameCount)")
        let missCount = try await count(try write(update(id: "99", to: "1"), keyed: true), on: driver)
        expect(missCount == 0, "\(label): a keyed update that matches nothing counts 0", "got \(missCount)")
        let deleteCount = try await count(try write(delete(id: "2"), keyed: true), on: driver)
        expect(deleteCount == 1, "\(label): a keyed delete counts 1", "got \(deleteCount)")
        let goneCount = try await count(try write(delete(id: "2"), keyed: true), on: driver)
        expect(goneCount == 0, "\(label): a keyed delete of a row already gone counts 0", "got \(goneCount)")
        let keylessCount = try await count(try write(update(id: "3", to: "1"), keyed: false), on: driver)
        expect(keylessCount == 1, "\(label): a keyless update writing the value the row holds counts 1", "got \(keylessCount)")
    }

    static func checkRowsReadAlike(_ driver: MSSQLPluginDriver) async throws {
        _ = try await driver.execute(query: "IF OBJECT_ID(N'dbo.rc_j') IS NOT NULL DROP TABLE dbo.rc_j")
        _ = try await driver.execute(query: "CREATE TABLE dbo.rc_j (id INT NULL, a VARCHAR(10) COLLATE Japanese_BIN2 NULL)")
        _ = try await driver.execute(query: "INSERT INTO dbo.rc_j VALUES (1, 0xEEEF), (1, 0xFA40), (2, 0xEEEF)")
        var generator = MSSQLStatementGenerator(qualifiedTable: "[dbo].[rc_j]", columns: columns, primaryKeyColumns: [])
        generator.context.columnTypeNames = ["id": "int", "a": "varchar"]
        for (id, expected) in [("1", 2), ("2", 1)] {
            let read = try await driver.execute(query: "SELECT TOP (1) a FROM dbo.rc_j WHERE id = \(id)")
            let text = read.rows.first?.first ?? .null
            expect(text.asText == "\u{2170}", "id \(id) reads as U+2170", "got \(String(describing: text.asText))")
            let change = PluginRowChange(
                rowIndex: 0, type: .update,
                cellChanges: [(columnIndex: 1, columnName: "a", oldValue: text, newValue: .text("x"))],
                originalRow: [.text(id), text]
            )
            let writes = try generator.rowWrites(
                for: [change], insertedRowData: [:], deletedRowIndices: [], insertedRowIndices: []
            )
            guard let lookup = writes.first?.lookup else {
                expect(false, "a keyless update carries a lookup")
                continue
            }
            let found = try await driver.execute(query: lookup.query).rows
            expect(lookup.rowCount == 1 && lookup.parameters.isEmpty && found.count == expected,
                   "keyless rows reading alike: the lookup for id \(id) finds \(expected)", "found \(found.count)")
            _ = try await driver.execute(query: "SET ROWCOUNT 1")
            let limited = try await driver.execute(query: lookup.query).rows
            let after = try await driver.execute(query: "SELECT id FROM dbo.rc_j").rows
            _ = try await driver.execute(query: "SET ROWCOUNT 0")
            expect(limited.count == expected,
                   "keyless rows reading alike at SET ROWCOUNT 1: the lookup for id \(id) finds \(expected)",
                   "found \(limited.count)")
            expect(after.count == 1, "the session is still at SET ROWCOUNT 1 after the lookup", "read \(after.count)")
            _ = try await driver.execute(query: "SET IMPLICIT_TRANSACTIONS ON")
            _ = try await driver.execute(query: lookup.query)
            let state = try await driver.execute(query: "SELECT @@TRANCOUNT, @@OPTIONS & 2").rows.first?.map(\.asText)
            _ = try await driver.execute(query: "IF @@TRANCOUNT > 0 ROLLBACK; SET IMPLICIT_TRANSACTIONS OFF")
            expect(state == ["0", "2"], "the lookup opens no implicit transaction for id \(id)",
                   "read \(String(describing: state))")
        }
        _ = try await driver.execute(query: "DROP TABLE dbo.rc_j")
    }

    // The statements run without their lookups, as a row stored after a lookup would meet them.
    static func checkSingleRowWrite(_ driver: MSSQLPluginDriver) async throws {
        _ = try await driver.execute(query: "IF OBJECT_ID(N'dbo.rc_s') IS NOT NULL DROP TABLE dbo.rc_s")
        _ = try await driver.execute(query: "CREATE TABLE dbo.rc_s (id INT NULL, a INT NULL)")
        _ = try await driver.execute(query: "INSERT INTO dbo.rc_s VALUES (1, 1), (1, 1), (2, 1)")
        let generator = MSSQLStatementGenerator(qualifiedTable: "[dbo].[rc_s]", columns: columns, primaryKeyColumns: [])
        func keyless(_ change: PluginRowChange) throws -> PluginRowWrite {
            let writes = try generator.rowWrites(
                for: [change], insertedRowData: [:],
                deletedRowIndices: change.type == .delete ? [0] : [], insertedRowIndices: []
            )
            guard let write = writes.first else { throw CocoaError(.featureUnsupported) }
            return write
        }
        func toNine(id: String) -> PluginRowChange {
            PluginRowChange(
                rowIndex: 0, type: .update,
                cellChanges: [(columnIndex: 1, columnName: "a", oldValue: .text("1"), newValue: .text("9"))],
                originalRow: [.text(id), .text("1")]
            )
        }
        let twinsUpdated = try await count(try keyless(toNine(id: "1")), on: driver)
        let twinsDeleted = try await count(try keyless(delete(id: "1")), on: driver)
        let twins = try await driver.execute(query: "SELECT COUNT(*) FROM dbo.rc_s WHERE id = 1 AND a = 1")
        expect(twinsUpdated == 0 && twinsDeleted == 0 && twins.rows.first?.first?.asText == "2",
               "a keyless write over two rows alike counts 0 and changes nothing",
               "updated \(twinsUpdated), deleted \(twinsDeleted)")

        let other = try await connect(database)
        _ = try await driver.execute(query: "BEGIN TRANSACTION")
        let singleCount = try await count(try keyless(toNine(id: "2")), on: driver)
        var inserted = true
        do {
            _ = try await other.execute(query: "SET LOCK_TIMEOUT 5000; INSERT INTO dbo.rc_s VALUES (3, 1)")
        } catch {
            inserted = false
        }
        _ = try await driver.execute(query: "ROLLBACK TRANSACTION")
        other.disconnect()
        expect(singleCount == 1, "a keyless update of the one row its match finds counts 1", "got \(singleCount)")
        expect(inserted, "another session inserts while a keyless write's transaction is open")
        let gone = try await count(
            try keyless(PluginRowChange(rowIndex: 0, type: .delete, cellChanges: [], originalRow: [.text("2"), .text("1")])),
            on: driver
        )
        expect(gone == 1, "a keyless delete of the one row its match finds counts 1", "got \(gone)")
        _ = try await driver.execute(query: "DROP TABLE dbo.rc_s")
    }

    // What the row holds, the text typed over it, then the type and the text it holds after the save. A type with no
    // collation here takes the database's, and a time reads with as many fraction digits as its scale.
    static let variantEdits: [(held: String, typed: String, type: String, text: String)] = [
        ("CAST(1 AS INT)", "42", "int|10|0|4|", "42"),
        ("CAST(1 AS INT)", "abc", "nvarchar|0|0|8000|", "abc"),
        ("CAST(1 AS INT)", "00123", "nvarchar|0|0|8000|", "00123"),
        ("CAST(1 AS INT)", "", "nvarchar|0|0|8000|", ""),
        ("CAST(1 AS TINYINT)", "300", "nvarchar|0|0|8000|", "300"),
        ("CAST(1 AS BIT)", "0", "bit|1|0|1|", "0"),
        ("CAST(1.5 AS DECIMAL(5,2))", "2.5", "decimal|5|2|5|", "2.50"),
        ("CAST(1.5 AS DECIMAL(5,2))", "1234.567", "decimal|7|3|5|", "1234.567"),
        ("CAST(1 AS MONEY)", "5.25", "money|19|4|8|", "5.2500"),
        ("CAST(0.5 AS REAL)", "16777217", "nvarchar|0|0|8000|", "16777217"),
        ("CAST(0.5 AS FLOAT)", "1e5", "float|53|0|8|", "100000"),
        ("CAST('2026-10-20' AS DATE)", "2000-02-29", "date|10|0|3|", "2000-02-29"),
        ("CONVERT(DATETIME, '2026-10-20 15:22:20.123', 121)", "1999-02-01 23:59:59", "datetime|23|3|8|", "1999-02-01 23:59:59.000"),
        ("CONVERT(DATETIME, '2026-10-20', 121)", "2026-10-20T23:59:59.9970000", "datetime|23|3|8|", "2026-10-20 23:59:59.997"),
        ("CONVERT(DATETIME, '2026-10-20', 121)", "2026-10-20 23:59:59.999", "nvarchar|0|0|8000|", "2026-10-20 23:59:59.999"),
        ("CONVERT(SMALLDATETIME, '2026-10-20 15:22:00', 121)", "2000-01-12 12:30:00.000", "smalldatetime|16|0|4|", "2000-01-12 12:30:00.000"),
        ("CAST('2026-10-20 15:22:20.123' AS DATETIME2(3))", "2000-01-01 00:00:00.5", "datetime2|23|3|7|", "2000-01-01 00:00:00.500"),
        ("CAST('2026-10-20 15:22:20 +05:30' AS DATETIMEOFFSET(0))", "2000-01-01T00:00:00-08:00", "datetimeoffset|26|0|8|", "2000-01-01T00:00:00-08:00"),
        ("CAST('12:00' AS TIME(2))", "23:59:59", "time|11|2|3|", "23:59:59.00"),
        ("CAST('a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11' AS UNIQUEIDENTIFIER)", "A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A12",
         "uniqueidentifier|0|0|16|", "A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A12"),
        ("CAST(N'text' AS NVARCHAR(4))", "longer", "nvarchar|0|0|12|", "longer"),
        ("CAST('ab' AS CHAR(5))", "xyz", "char|0|0|5|", "xyz  "),
        ("CAST(N'价格' COLLATE Chinese_PRC_CI_AS AS VARCHAR(20))", "€", "varchar|0|0|20|Chinese_PRC_CI_AS", "€"),
        ("CAST(N'price' COLLATE Greek_CI_AS AS VARCHAR(20))", "价格", "nvarchar|0|0|8000|", "价格"),
    ]

    static func variant(_ id: Int, _ driver: MSSQLPluginDriver) async throws -> (type: String?, value: PluginCellValue) {
        let type = MSSQLVariantType.propertiesExpression(ofColumn: "[a]")
        let row = try await driver.execute(query: "SELECT \(type), [a] FROM dbo.rc_v WHERE id = \(id)").rows.first
        return (row?.first?.asText, row?.last ?? .null)
    }

    static func checkVariantTypes(_ driver: MSSQLPluginDriver) async throws {
        _ = try await driver.execute(query: "IF OBJECT_ID(N'dbo.rc_v') IS NOT NULL DROP TABLE dbo.rc_v")
        _ = try await driver.execute(query: "CREATE TABLE dbo.rc_v (id INT PRIMARY KEY, a SQL_VARIANT)")
        var generator = MSSQLStatementGenerator(qualifiedTable: "[dbo].[rc_v]", columns: columns, primaryKeyColumns: ["id"])
        generator.context.columnTypeNames = ["id": "int", "a": "sql_variant"]
        for (id, edit) in variantEdits.enumerated() {
            _ = try await driver.execute(query: "INSERT INTO dbo.rc_v VALUES (\(id), \(edit.held))")
            let held = try await variant(id, driver)
            let literal = held.type.flatMap(MSSQLVariantType.init(properties:))?.literal(for: held.value.asText ?? "")
            _ = try await driver.execute(query: "UPDATE dbo.rc_v SET a = \(literal ?? "NULL") WHERE id = \(id)")
            let restored = try await variant(id, driver)
            expect(literal != nil && restored == held, "\(edit.held) restores from an export's literal",
                   "\(literal ?? "no literal"): \(restored), was \(held)")

            let change = PluginRowChange(
                rowIndex: 0, type: .update,
                cellChanges: [(columnIndex: 1, columnName: "a", oldValue: held.value, newValue: .text(edit.typed))],
                originalRow: [.text(String(id)), held.value]
            )
            let writes = try generator.rowWrites(
                for: [change], insertedRowData: [:], deletedRowIndices: [], insertedRowIndices: []
            )
            guard let write = writes.first else { throw CocoaError(.featureUnsupported) }
            let counted = try await count(write, on: driver)
            let saved = try await variant(id, driver)
            expect(counted == 1, "\(edit.typed) over \(edit.held) counts 1", "got \(counted)")
            expect(saved.type?.hasPrefix(edit.type) == true && saved.value.asText == edit.text,
                   "\(edit.typed) over \(edit.held) is stored as \(edit.type)", "got \(saved)")
        }
        _ = try await driver.execute(query: "DROP TABLE dbo.rc_v")
    }

    // Values an edit's row above does not hold, each with the type a copy of it stores.
    static let copiedVariants: [(held: String, stored: String?)] = variantEdits.map { edit in
        let isText = edit.held.contains("CHAR(")
        return (edit.held, isText ? "nvarchar|" : nil)
    } + [
        ("CAST(-7 AS SMALLINT)", nil), ("CAST(9223372036854775807 AS BIGINT)", nil),
        ("CAST(12345678901234567890.123456789012345678 AS NUMERIC(38,18))", nil), ("CAST(0 AS DECIMAL(1,0))", nil),
        ("CAST(-1.23 AS SMALLMONEY)", nil), ("CAST(1.7976931348623157E+308 AS FLOAT)", nil), ("CAST(3.4E38 AS REAL)", nil),
        ("CAST('0001-01-01 00:00:00.1234567' AS DATETIME2(7))", nil), ("CAST('9999-12-31 23:59:59' AS DATETIME2(0))", nil),
        ("CAST('23:59:59.1234567' AS TIME(7))", nil), ("CAST('12:00' AS TIME(0))", nil),
        ("CAST('2026-10-20 15:22:20.1234567 -14:00' AS DATETIMEOFFSET(7))", nil),
        ("CAST(0x00FF AS VARBINARY(10))", "varbinary|"), ("CAST(0x00FF AS BINARY(4))", "varbinary|"), ("NULL", nil),
    ]

    final class DiscardingSink: PluginColumnBatchSink, @unchecked Sendable {
        func begin(columns: [String], columnTypeNames: [String], columnKinds: [PluginColumnValueKind]?) {}
        func appendNull(column: Int) {}
        func appendText(column: Int, _ bytes: UnsafeRawBufferPointer) {}
        func appendBytes(column: Int, _ bytes: UnsafeRawBufferPointer) {}
        func appendDecimal(column: Int, _ bytes: UnsafeRawBufferPointer) {}
        func appendWideInt(column: Int, _ bytes: UnsafeRawBufferPointer) {}
        func appendBool(column: Int, _ value: Bool) {}
        func appendInt(column: Int, _ value: Int64) {}
        func appendInt32(column: Int, _ value: Int32) {}
        func appendUInt(column: Int, _ value: UInt64) {}
        func appendDouble(column: Int, _ value: Double) {}
        func appendDate(column: Int, days: Int64) {}
        func appendTimestamp(column: Int, micros: Int64) {}
        func endRow() -> Bool { true }
        func endBatch() -> Bool { true }
    }

    static func checkCopiedVariants(_ driver: MSSQLPluginDriver) async throws {
        _ = try await driver.execute(query: "IF OBJECT_ID(N'dbo.rc_v') IS NOT NULL DROP TABLE dbo.rc_v")
        _ = try await driver.execute(query: "CREATE TABLE dbo.rc_v (id INT PRIMARY KEY, a SQL_VARIANT NULL)")
        for (id, entry) in copiedVariants.enumerated() {
            _ = try await driver.execute(query: "INSERT INTO dbo.rc_v VALUES (\(id), \(entry.held))")
        }
        let query = "SELECT id, a FROM dbo.rc_v ORDER BY id"
        let result = try await driver.execute(query: query)
        let types = result.valueTypes?[1] ?? []
        expect(types.count == copiedVariants.count && result.valueTypes?.count == 1, "a result names one type per row",
               "\(String(describing: result.valueTypes))")
        guard types.count == copiedVariants.count else { return }

        let context = PluginStatementContext()
        let sinked = try await driver.executeUserQuery(
            query: query, rowCap: nil, parameters: nil, context: context, into: DiscardingSink()
        )
        expect(sinked.valueTypes == result.valueTypes, "the column sink names the same types")
        let capped = try await driver.executeUserQuery(query: query, rowCap: 5, parameters: nil, context: context)
        expect(capped.valueTypes?[1] == Array(types.prefix(5)), "a capped read names the types of the rows it kept",
               "\(String(describing: capped.valueTypes))")
        let cappedSink = try await driver.executeUserQuery(
            query: query, rowCap: 5, parameters: nil, context: context, into: DiscardingSink()
        )
        expect(cappedSink.valueTypes?[1] == Array(types.prefix(5)), "a capped sink names the types of the rows it kept",
               "\(String(describing: cappedSink.valueTypes))")
        let batch = try await driver.executeBatch(query: "SELECT 1; \(query)", rowCap: nil, parameters: nil)
        expect(batch?.resultSets.last?.valueTypes == result.valueTypes, "a batch names the same types")

        var typed = PluginStatementContext()
        typed.addsValueTypeColumns = true
        for (label, context, adds) in [("a stream", context, false), ("a stream asked for types", typed, true)] {
            var header: PluginStreamHeader?
            var rows: [PluginRow] = []
            for try await element in driver.streamRows(query: query, context: context) {
                switch element {
                case .header(let read): header = read
                case .rows(let batch): rows += batch
                }
            }
            expect(header?.columns.count == (adds ? 3 : 2) && header?.valueTypeColumns == (adds ? [1: 2] : nil),
                   "\(label) names \(adds ? "its added column" : "no added column")", "\(String(describing: header))")
            expect(rows.map { Array($0.prefix(2)) } == result.rows, "\(label) sends the same values")
            if adds { expect(rows.map { $0.last?.asText } == types, "\(label) sends the same types") }
        }

        var generator = MSSQLStatementGenerator(qualifiedTable: "[dbo].[rc_v]", columns: columns, primaryKeyColumns: ["id"])
        generator.context.columnTypeNames = ["id": "int", "a": "sql_variant"]
        for (id, entry) in copiedVariants.enumerated() {
            let held = try await variant(id, driver)
            func check(_ copy: Int, _ label: String) async throws {
                let stored = try await variant(copy, driver)
                let keepsType = entry.stored.map { stored.type?.hasPrefix($0) == true } ?? (stored.type == held.type)
                expect(keepsType && stored.value == held.value, "\(entry.held) \(label)", "got \(stored), was \(held)")
            }
            let copy = id + 1_000
            var change = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
            change.valueTypes = types[id].map { [1: $0] }
            let writes = try generator.rowWrites(
                for: [change], insertedRowData: [0: [.text(String(copy)), held.value]], deletedRowIndices: [],
                insertedRowIndices: [0]
            )
            for write in writes { _ = try await count(write, on: driver) }
            try await check(copy, "is duplicated as \(entry.stored ?? "its own type")")

            guard let literal = types[id].flatMap({ driver.literal(for: held.value, valueType: $0) }) else {
                expect(entry.stored != nil || held.value.isNull, "\(entry.held) has a literal of its type")
                continue
            }
            _ = try await driver.execute(query: "INSERT INTO dbo.rc_v VALUES (\(id + 2_000), \(literal)), (\(id + 3_000), N'a')")
            try await check(id + 2_000, "is copied as an INSERT of its own type")
        }
        _ = try await driver.execute(query: "DROP TABLE dbo.rc_v")
    }

    static func checkRestoredVariants(_ driver: MSSQLPluginDriver) async throws {
        _ = try await driver.execute(query: "IF OBJECT_ID(N'dbo.rc_v') IS NOT NULL DROP TABLE dbo.rc_v")
        _ = try await driver.execute(query: "CREATE TABLE dbo.rc_v (id INT PRIMARY KEY, a SQL_VARIANT NULL)")
        var generator = MSSQLStatementGenerator(qualifiedTable: "[dbo].[rc_v]", columns: columns, primaryKeyColumns: ["id"])
        generator.context.columnTypeNames = ["id": "int", "a": "sql_variant"]
        guard let expression = driver.valueTypeExpression(forColumn: "a", typeName: "sql_variant") else {
            expect(false, "the driver reads a sql_variant's type")
            return
        }
        expect(driver.valueTypeExpression(forColumn: "id", typeName: "int") == nil, "an int column needs no type read")
        for (id, held) in copiedVariants.map(\.held).enumerated() where held != "NULL" {
            _ = try await driver.execute(query: "INSERT INTO dbo.rc_v VALUES (\(id), \(held))")
            let before = try await variant(id, driver)
            let read = try await driver.execute(query: "SELECT [a], \(expression) FROM dbo.rc_v WHERE id = \(id)").rows
            guard let row = read.first, row.count == 2, let type = row[1].asText,
                  let literal = driver.literal(for: row[0], valueType: type) else {
                expect(false, "\(held) has a literal of the type read with it", "\(read)")
                continue
            }
            _ = try await driver.execute(query: "INSERT INTO dbo.rc_v VALUES (\(id + 1_000), \(literal)), (\(id + 2_000), N'a')")
            let copied = try await variant(id + 1_000, driver)
            expect(copied == before, "\(held) is copied whole", "got \(copied), was \(before)")

            _ = try await driver.execute(query: "UPDATE dbo.rc_v SET a = N'edited' WHERE id = \(id)")
            var change = PluginRowChange(
                rowIndex: 0, type: .update,
                cellChanges: [(columnIndex: 1, columnName: "a", oldValue: .text("edited"), newValue: row[0])],
                originalRow: [.text(String(id)), .text("edited")]
            )
            change.valueTypes = [1: type]
            let writes = try generator.rowWrites(
                for: [change], insertedRowData: [:], deletedRowIndices: [], insertedRowIndices: []
            )
            guard let write = writes.first else { throw CocoaError(.featureUnsupported) }
            let counted = try await count(write, on: driver)
            let restored = try await variant(id, driver)
            expect(counted == 1 && restored == before, "\(held) is put back by an update", "got \(restored), was \(before)")
        }
        _ = try await driver.execute(query: "DROP TABLE dbo.rc_v")
    }

    static func checkBoundVariants(_ driver: MSSQLPluginDriver) async throws {
        _ = try await driver.execute(query: "IF OBJECT_ID(N'dbo.rc_v') IS NOT NULL DROP TABLE dbo.rc_v")
        _ = try await driver.execute(query: "CREATE TABLE dbo.rc_v (id INT PRIMARY KEY, a SQL_VARIANT NULL)")
        let typed = driver.literal(for: .text("7"), valueType: "int|10|0|4|") ?? "NULL"
        let long = String(repeating: "x", count: 8_000)
        let sql = "INSERT INTO dbo.rc_v (id, a) VALUES (?, ?), (?, ?), (?, ?), (?, \(typed)), (?, ?)"
        let values: [PluginCellValue] = [
            .text("1"), .text("a"), .text("2"), .bytes(Data([1, 2])), .text("3"), .null, .text("4"), .text("5"), .text(long),
        ]
        var refused = false
        do {
            _ = try await driver.executeParameterized(query: sql, parameters: values)
        } catch {
            refused = true
        }
        expect(refused, "the server refuses values bound with no column type")
        var context = PluginStatementContext()
        context.parameterTypeNames = ["int", "sql_variant", "int", "sql_variant", "int", "sql_variant", "int", "int", "sql_variant"]
        _ = try await driver.executeParameterized(query: sql, parameters: values, context: context)
        for (id, type) in [(1, "nvarchar|"), (2, "varbinary|"), (4, "int|"), (5, "varchar|")] {
            let stored = try await variant(id, driver)
            expect(stored.type?.hasPrefix(type) == true, "row \(id) is bound as \(type)", "got \(stored.type ?? "NULL")")
        }
        let none = try await variant(3, driver)
        let full = try await variant(5, driver)
        expect(none.value.isNull, "a NULL is bound as NULL")
        expect(full.value.asText == long, "8,000 characters go in whole")

        var generator = MSSQLStatementGenerator(qualifiedTable: "[dbo].[rc_v]", columns: columns, primaryKeyColumns: ["id"])
        generator.context.columnTypeNames = ["id": "int", "a": "sql_variant"]
        let writes = try generator.rowWrites(
            for: [PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)],
            insertedRowData: [0: [.text("6"), .text(long)]], deletedRowIndices: [], insertedRowIndices: [0]
        )
        for write in writes { _ = try await count(write, on: driver) }
        let duplicated = try await variant(6, driver)
        expect(duplicated == full, "a new row takes 8,000 characters")
        _ = try await driver.execute(query: "DROP TABLE dbo.rc_v")
    }

    static func run(_ driver: MSSQLPluginDriver) async throws {
        try await reset(driver, trigger: nil)
        try await checkCounts(driver, "no trigger")

        try await reset(driver, trigger: nil)
        _ = try await driver.execute(query: "SET NOCOUNT ON")
        try await checkCounts(driver, "session at SET NOCOUNT ON")
        let options = try await driver.execute(query: "SELECT @@OPTIONS & 512")
        expect(options.rows.first?.first?.asText == "512", "the session is still at SET NOCOUNT ON afterwards")
        _ = try await driver.execute(query: "SET NOCOUNT OFF")

        // A keyless row of NULLs set to DEFAULT binds nothing, so the statement runs in its own sp_executesql.
        _ = try await driver.execute(query: "IF OBJECT_ID(N'dbo.rc_k') IS NOT NULL DROP TABLE dbo.rc_k")
        _ = try await driver.execute(query: "CREATE TABLE dbo.rc_k (id INT NULL, a INT NULL)")
        _ = try await driver.execute(query: "INSERT INTO dbo.rc_k VALUES (NULL, NULL)")
        var toDefault = PluginRowChange(
            rowIndex: 0, type: .update,
            cellChanges: [(columnIndex: 1, columnName: "a", oldValue: .null, newValue: .null)],
            originalRow: [.null, .null]
        )
        toDefault.defaultColumns = [1]
        let unbound = try MSSQLStatementGenerator(qualifiedTable: "[dbo].[rc_k]", columns: columns, primaryKeyColumns: [])
            .rowWrites(for: [toDefault], insertedRowData: [:], deletedRowIndices: [], insertedRowIndices: [])
        guard let unboundWrite = unbound.first else { throw CocoaError(.featureUnsupported) }
        expect(unboundWrite.parameters.isEmpty && unboundWrite.statement.hasPrefix("EXEC sp_executesql"),
               "a statement binding nothing runs in its own sp_executesql", unboundWrite.statement)
        _ = try await driver.execute(query: "SET NOCOUNT ON")
        let unboundCount = try await count(unboundWrite, on: driver)
        expect(unboundCount == 1, "a statement binding nothing counts 1 under SET NOCOUNT ON", "got \(unboundCount)")
        _ = try await driver.execute(query: "SET NOCOUNT OFF")
        _ = try await driver.execute(query: "DROP TABLE dbo.rc_k")

        try await checkRowsReadAlike(driver)
        try await checkSingleRowWrite(driver)
        try await checkVariantTypes(driver)
        try await checkCopiedVariants(driver)
        try await checkRestoredVariants(driver)
        try await checkBoundVariants(driver)

        let audit = "INSERT INTO dbo.rc_audit SELECT id FROM inserted UNION ALL SELECT id FROM deleted"
        try await reset(driver, trigger: "CREATE TRIGGER dbo.rc_trg ON dbo.rc_t AFTER UPDATE, DELETE AS \(audit)")
        try await checkCounts(driver, "AFTER trigger")
        let audited = try await driver.execute(query: "SELECT COUNT(*) FROM dbo.rc_audit")
        expect(audited.rows.first?.first?.asText != "0", "AFTER trigger: the trigger wrote its rows")

        try await reset(
            driver,
            trigger: "CREATE TRIGGER dbo.rc_trg ON dbo.rc_t AFTER UPDATE, DELETE AS BEGIN SET NOCOUNT ON; \(audit) END"
        )
        try await checkCounts(driver, "AFTER trigger at SET NOCOUNT ON")

        try await reset(driver, trigger: """
            CREATE TRIGGER dbo.rc_trg ON dbo.rc_t INSTEAD OF UPDATE AS \
            UPDATE t SET a = i.a FROM dbo.rc_t t JOIN inserted i ON i.id = t.id
            """)
        let insteadCount = try await count(try write(update(id: "1", to: "1"), keyed: true), on: driver)
        expect(insteadCount == 1, "INSTEAD OF trigger: a keyed update counts 1", "got \(insteadCount)")

        _ = try await driver.execute(query: "DROP TABLE dbo.rc_t")
        _ = try await driver.execute(query: "DROP TABLE dbo.rc_audit")
        driver.disconnect()
    }
}
SWIFT

export DEVELOPER_DIR="${DEVELOPER_DIR:-$(xcode-select -p)}"
swift build --package-path "$WORK" --scratch-path "$WORK/.build" > "$WORK/build.log" 2>&1 || {
    echo "the check failed to build" >&2
    grep -E "error:" "$WORK/build.log" >&2
    exit 3
}

TP_CHECK_HOST="$HOST" TP_CHECK_PORT="$PORT" TP_CHECK_USER="$USER_NAME" TP_CHECK_PASSWORD="$PASSWORD" \
    TP_CHECK_DATABASE="$DATABASE" "$WORK/.build/debug/Check"
