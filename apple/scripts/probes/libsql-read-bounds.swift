// A read under a byte limit stops at the row that crosses it: a local file stops stepping, a server is asked for the
// leading rows, and again for more while they fall short.
// swiftc -F "$PRODUCTS" -framework TableProPluginKit -Xlinker -rpath -Xlinker "$PRODUCTS" libsql-read-bounds.swift -o /tmp/libsql-bounds
// /tmp/libsql-bounds "$PRODUCTS/LibSQLDriverPlugin.tableplugin" /tmp/bounds.db [http://127.0.0.1:8080]

import Foundation
import TableProPluginKit

private struct ProbeFailure: Error, CustomStringConvertible {
    let description: String
}

private func driver(_ plugin: any DriverPlugin.Type, fields: [String: String]) async throws -> any PluginDatabaseDriver {
    let config = DriverConnectionConfig(host: "", port: 0, username: "", password: "", database: "", additionalFields: fields)
    let driver = plugin.init().createDriver(config: config)
    try await driver.connect()
    return driver
}

private func boundedRead(_ driver: any PluginDatabaseDriver, _ query: String, byteLimit: Int) async throws -> (PluginQueryResult, TimeInterval) {
    let started = Date()
    let result = try await driver.executeUserQuery(
        query: query, rowCap: 1_000, parameters: nil, context: PluginStatementContext(resultByteLimit: byteLimit)
    )
    return (result, Date().timeIntervalSince(started))
}

guard (3 ... 4).contains(CommandLine.arguments.count) else {
    throw ProbeFailure(description: "Expected the plugin bundle path, a scratch database path and an optional sqld URL")
}
let bundleURL = URL(fileURLWithPath: CommandLine.arguments[1])
guard let bundle = Bundle(url: bundleURL) else { throw ProbeFailure(description: "Missing plugin bundle") }
try bundle.loadAndReturnError()
guard let plugin = bundle.principalClass as? any DriverPlugin.Type else {
    throw ProbeFailure(description: "Missing driver plugin")
}
let byteLimit = 256 * 1_024
let setup = [
    "DROP TABLE IF EXISTS attachments",
    "DROP TABLE IF EXISTS events",
    "CREATE TABLE attachments (id INTEGER PRIMARY KEY, payload BLOB)",
    "INSERT INTO attachments VALUES (1, zeroblob(300000))",
    "CREATE TABLE events (id INTEGER PRIMARY KEY)",
    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000) INSERT INTO events SELECT i FROM n",
    "DROP TABLE IF EXISTS wide",
    "CREATE TABLE wide (id INTEGER PRIMARY KEY, body TEXT)",
    "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400) INSERT INTO wide SELECT i, printf('%.4000c', 'x') FROM n",
]

// The first row spends the limit; the branch after it would count 400 million rows.
let crossJoin = "SELECT payload FROM attachments WHERE id = 1 UNION ALL SELECT count(*) FROM events a CROSS JOIN events b"
let local = try await driver(plugin, fields: ["libsqlMode": "local", "libsqlFilePath": CommandLine.arguments[2]])
for statement in setup { _ = try await local.execute(query: statement) }
let (cut, elapsed) = try await boundedRead(local, crossJoin, byteLimit: byteLimit)
guard cut.rows.count == 1, cut.isTruncated, elapsed < 5 else {
    throw ProbeFailure(description: "Local read kept \(cut.rows.count) rows in \(elapsed) s")
}
print("PASS: local read stopped at the crossing row in \(String(format: "%.3f", elapsed)) s")
let (wide, _) = try await boundedRead(local, "SELECT * FROM wide", byteLimit: byteLimit)
guard wide.rows.count == 66, wide.isTruncated else {
    throw ProbeFailure(description: "Local wide read kept \(wide.rows.count) rows")
}
print("PASS: local wide read kept \(wide.rows.count) rows")
local.disconnect()

if CommandLine.arguments.count == 4 {
    let remote = try await driver(plugin, fields: ["libsqlMode": "remote", "databaseUrl": CommandLine.arguments[3]])
    for statement in setup { _ = try await remote.execute(query: statement) }
    let (paged, pagedTime) = try await boundedRead(remote, "SELECT * FROM wide ORDER BY id", byteLimit: byteLimit)
    let ids = paged.rows.compactMap { row -> Int? in
        guard case .text(let id) = row.first else { return nil }
        return Int(id)
    }
    guard ids == Array(1 ... 66), paged.isTruncated else {
        throw ProbeFailure(description: "Remote paged read kept \(ids.count) rows: \(ids.prefix(5))")
    }
    let (whole, _) = try await boundedRead(remote, "SELECT * FROM wide WHERE id <= 10", byteLimit: byteLimit)
    guard whole.rows.count == 10, !whole.isTruncated else {
        throw ProbeFailure(description: "Remote short read kept \(whole.rows.count) rows")
    }
    // Each run of a random order differs, so rows taken from two runs would repeat some and miss others.
    let (shuffled, _) = try await boundedRead(remote, "SELECT id FROM events ORDER BY random()", byteLimit: byteLimit)
    let drawn = shuffled.rows.compactMap { row -> String? in
        guard case .text(let id) = row.first else { return nil }
        return id
    }
    guard drawn.count == 1_000, Set(drawn).count == drawn.count, shuffled.isTruncated else {
        throw ProbeFailure(description: "Remote random read kept \(drawn.count) rows, \(Set(drawn).count) distinct")
    }
    print("PASS: remote read kept the leading \(ids.count) rows in \(String(format: "%.3f", pagedTime)) s")
    remote.disconnect()
}
