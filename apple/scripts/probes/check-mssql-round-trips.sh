#!/usr/bin/env bash
#
# Check what the SQL Server driver leaves out to save a round trip, and count what a page turn and a connect still send.
#
# FreeTDSConnection.switchDatabase sends no USE while db-lib's dbname() already gives the database asked for. That is
# only right while the server announces every change of the session's database, and no unit test can see it. So after
# each batch below, which moves the session one way or another, the driver is asked for one database and DB_NAME() must
# answer it: USE in a batch, inside EXEC and sp_executesql, before an error, behind a read that stopped at its cap,
# and a rename of the session's own database with another one taking its name.
#
# It counts the requests of a page turn (the pin to the tab's database, the read, the transaction state the app asks
# for afterwards) from sys.dm_exec_connections.num_reads, and times a page turn and a connect. Point host and port at a
# relay that adds a delay to see what a far server costs. Verified against Azure SQL Edge 15.0 with FreeTDS 1.4.22.
#
# Usage:
#   MSSQL_SA_PASSWORD=secret scripts/probes/check-mssql-round-trips.sh [host] [port] [user]
#
# It drops and creates the databases tablepro_round_trip_check, tablepro_round_trip_check_b and
# tablepro_round_trip_check_old. Exits 1 when a check fails, 3 when it cannot run.

set -uo pipefail

HOST="${1:-127.0.0.1}"
PORT="${2:-1433}"
USER_NAME="${3:-sa}"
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
    name: "MSSQLRoundTripCheck",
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
import TableProPluginKit

@main
enum Check {
    nonisolated(unsafe) static var failures = 0

    static let database = "tablepro_round_trip_check"
    static let other = "\(database)_b"
    static let renamed = "\(database)_old"
    static let page = "SELECT * FROM dbo.rt_t ORDER BY id OFFSET 0 ROWS FETCH NEXT 50 ROWS ONLY"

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

    static func text(_ query: String, on driver: MSSQLPluginDriver) async throws -> String? {
        try await driver.execute(query: query).rows.first?.first?.asText
    }

    static func dropDatabases(_ admin: MSSQLPluginDriver) async throws {
        for name in [database, other, renamed] {
            _ = try await admin.execute(query: """
                IF DB_ID(N'\(name)') IS NOT NULL
                BEGIN ALTER DATABASE [\(name)] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE [\(name)] END
                """)
        }
    }

    // Each batch, whether it stops at a row cap, and what it does to the session's database.
    static let moves: [(label: String, batch: String, rowCap: Int?)] = [
        ("a plain read", "SELECT 1", nil),
        ("USE", "USE [\(other)]", nil),
        ("USE inside EXEC", "EXEC('USE [\(other)]')", nil),
        ("USE inside sp_executesql", "EXEC sp_executesql N'USE [\(other)]; SELECT 1'", nil),
        ("USE, then EXEC USE back", "USE [\(other)]; EXEC('USE [\(database)]')", nil),
        ("USE there and back", "USE [\(other)]; USE [\(database)]", nil),
        ("USE, then an error", "USE [\(other)]; SELECT * FROM dbo.no_such_table", nil),
        ("USE, then an error that ends the batch", "USE [\(other)]; SELECT CAST('x' AS INT)", nil),
        ("a batch that does not parse", "USE [\(other)]; SELEC 1", nil),
        ("a USE of no database", "USE [tablepro_no_such_database]", nil),
        ("a capped read behind USE", "USE [\(other)]; SELECT TOP 100000 a.object_id FROM sys.all_columns a, sys.all_columns b", 5),
        ("a USE behind a small capped read", "SELECT TOP 20 object_id FROM sys.all_columns; USE [\(other)]", 5),
        ("a USE behind a large capped read", "SELECT TOP 100000 a.object_id FROM sys.all_columns a, sys.all_columns b; USE [\(other)]", 5),
        ("USE inside a transaction rolled back", "BEGIN TRANSACTION; USE [\(other)]; ROLLBACK TRANSACTION", nil),
        ("impersonation", "EXECUTE AS USER = 'dbo'; SELECT 1; REVERT", nil),
    ]

    static func checkAnnouncedDatabase(_ driver: MSSQLPluginDriver) async throws {
        for move in moves {
            try await driver.switchDatabase(to: database)
            if let cap = move.rowCap {
                _ = try? await driver.executeBoundedQuery(query: move.batch, rowCap: cap)
            } else {
                _ = try? await driver.execute(query: move.batch)
            }
            try await driver.switchDatabase(to: database)
            let now = try await text("SELECT DB_NAME()", on: driver)
            expect(now == database, "after \(move.label), a switch lands in the database it names", "in \(now ?? "nil")")
        }

        let slow = Task {
            try await driver.execute(query: "USE [\(other)]; WAITFOR DELAY '00:00:20'; USE [\(database)]")
        }
        try await Task.sleep(for: .milliseconds(500))
        slow.cancel()
        _ = await slow.result
        try await driver.switchDatabase(to: database)
        let stopped = try await text("SELECT DB_NAME()", on: driver)
        expect(stopped == database, "after a stopped batch, a switch lands in the database it names", "in \(stopped ?? "nil")")

        var refused = false
        do { try await driver.switchDatabase(to: "tablepro_no_such_database") } catch { refused = true }
        expect(refused, "a switch to a missing database still fails")
        try await driver.switchDatabase(to: database.uppercased())
        let folded = try await text("SELECT DB_NAME()", on: driver)
        expect(folded == database, "a name in another case still switches", "in \(folded ?? "nil")")

        _ = try await driver.execute(query: "ALTER DATABASE [\(database)] MODIFY NAME = [\(renamed)]")
        refused = false
        do { try await driver.switchDatabase(to: database) } catch { refused = true }
        expect(refused, "a renamed database is not taken for its old name")
        try await driver.switchDatabase(to: renamed)
        _ = try await driver.execute(query: "ALTER DATABASE [\(renamed)] MODIFY NAME = [\(database)]")
        try await driver.switchDatabase(to: database)

        _ = try await driver.execute(query: "SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3")
        try await driver.switchDatabase(to: database)
        let count = try await text("SELECT @@ROWCOUNT", on: driver)
        expect(count == "3", "a switch that stays put leaves @@ROWCOUNT alone", "got \(count ?? "nil")")
    }

    static func reads(of session: String, seenBy watcher: MSSQLPluginDriver) async throws -> Int {
        let sql = "SELECT CAST(num_reads AS VARCHAR(20)) FROM sys.dm_exec_connections WHERE session_id = \(session)"
        return try await text(sql, on: watcher).flatMap { Int($0) } ?? 0
    }

    static func turnPage(_ driver: MSSQLPluginDriver) async throws {
        try await driver.switchDatabase(to: database)
        _ = try await driver.execute(query: page)
        _ = await driver.sessionTransactionState()
    }

    static func median(_ runs: Int, _ work: () async throws -> Void) async throws -> String {
        var times: [Double] = []
        for _ in 0..<runs {
            let start = ContinuousClock.now
            try await work()
            times.append((ContinuousClock.now - start) / .milliseconds(1))
        }
        times.sort()
        return String(format: "%.1f ms (%.1f to %.1f)", times[runs / 2], times[0], times[runs - 1])
    }

    static func measure(_ driver: MSSQLPluginDriver, watcher: MSSQLPluginDriver) async throws {
        let session = try await text("SELECT CAST(@@SPID AS VARCHAR(9))", on: driver) ?? "0"
        try await turnPage(driver)
        let before = try await reads(of: session, seenBy: watcher)
        for _ in 0..<10 { try await turnPage(driver) }
        let after = try await reads(of: session, seenBy: watcher)
        expect(after - before == 20, "a page turn sends 2 requests", "10 page turns sent \(after - before)")
        print("page turn, median of 40: \(try await median(40) { try await turnPage(driver) })")

        let opened = try await connect(database)
        let openedSession = try await text("SELECT CAST(@@SPID AS VARCHAR(9))", on: opened) ?? "0"
        print("requests a connect and one read sent: \(try await reads(of: openedSession, seenBy: watcher))")
        opened.disconnect()
        print("connect, median of 40: \(try await median(40) { try await connect(database).disconnect() })")
    }

    static func main() async {
        setvbuf(stdout, nil, _IOLBF, 0)
        do {
            let admin = try await connect("master")
            try await dropDatabases(admin)
            _ = try await admin.execute(query: "CREATE DATABASE [\(database)]")
            _ = try await admin.execute(query: "CREATE DATABASE [\(other)]")
            let driver = try await connect(database)
            _ = try await driver.execute(query: "CREATE TABLE dbo.rt_t (id INT PRIMARY KEY, a NVARCHAR(50))")
            _ = try await driver.execute(query: """
                INSERT INTO dbo.rt_t SELECT TOP 500 ROW_NUMBER() OVER (ORDER BY object_id), N'row' FROM sys.all_columns
                """)
            try await checkAnnouncedDatabase(driver)
            try await measure(driver, watcher: admin)
            driver.disconnect()
            try await dropDatabases(admin)
            admin.disconnect()
        } catch {
            failures += 1
            print("FAIL: unexpected error \(error)")
        }
        print(failures == 0 ? "OK: every check passed" : "\(failures) check(s) failed")
        exit(failures == 0 ? 0 : 1)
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
    "$WORK/.build/debug/Check"
