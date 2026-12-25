// A read under a byte limit returns the leading rows of the same read without one, up to and with the row that crosses
// the limit, and says it was cut only when it was. Runs against any driver bundle and a live server described by a JSON file:
// {"bundle": "$PRODUCTS/RedisDriverPlugin.tableplugin", "host": "127.0.0.1", "port": 6379, "username": "",
//  "password": "", "database": "", "fields": {}, "byteLimit": 262144,
//  "setup": ["DEL big", "..."], "reads": [{"query": "LRANGE big 0 -1"}, {"query": "SMEMBERS s", "unordered": true},
//  {"browse": "orders", "limit": 5000}]}
// swiftc -F "$PRODUCTS" -framework TableProPluginKit -Xlinker -rpath -Xlinker "$PRODUCTS" driver-read-bounds.swift -o /tmp/read-bounds
// /tmp/read-bounds redis.json

import Foundation
import TableProPluginKit

private struct ProbeFailure: Error, CustomStringConvertible {
    let description: String
}

// A read names its statement, or a table to browse the way the grid does, with a page size.
struct Read: Decodable {
    let query: String?
    let browse: String?
    let limit: Int?
    let unordered: Bool?
}

struct Probe: Decodable {
    let bundle: String
    let host: String
    let port: Int
    let username: String?
    let password: String?
    let database: String?
    let fields: [String: String]?
    let byteLimit: Int
    let setup: [String]?
    let reads: [Read]
}

private func bytes(_ rows: some Sequence<PluginRow>) -> Int {
    rows.reduce(0) { total, row in
        total + row.reduce(0) { sum, cell in
            switch cell {
            case .null: sum
            case .text(let text): sum + text.utf8.count
            case .bytes(let data): sum + data.count
            }
        }
    }
}

guard CommandLine.arguments.count == 2 else {
    throw ProbeFailure(description: "Expected the path of a probe JSON file")
}
let probe = try JSONDecoder().decode(Probe.self, from: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[1])))
guard let bundle = Bundle(url: URL(fileURLWithPath: probe.bundle)) else {
    throw ProbeFailure(description: "Missing plugin bundle")
}
try bundle.loadAndReturnError()
guard let plugin = bundle.principalClass as? any DriverPlugin.Type else {
    throw ProbeFailure(description: "Missing driver plugin")
}
let config = DriverConnectionConfig(
    host: probe.host,
    port: probe.port,
    username: probe.username ?? "",
    password: probe.password ?? "",
    database: probe.database ?? "",
    additionalFields: probe.fields ?? [:]
)
let driver = plugin.init().createDriver(config: config)
try await driver.connect()
defer { driver.disconnect() }
for statement in probe.setup ?? [] {
    _ = try await driver.execute(query: statement)
}

var failures: [String] = []
for read in probe.reads {
    let statement = try read.query ?? read.browse.flatMap {
        driver.buildBrowseQuery(table: $0, schema: nil, sortColumns: [], columns: [], limit: read.limit ?? 1_000, offset: 0)
    } ?? { throw ProbeFailure(description: "A read needs a query or a table to browse") }()
    let whole = try await driver.executeUserQuery(
        query: statement, rowCap: nil, parameters: nil, context: PluginStatementContext()
    )
    let started = Date()
    let bounded = try await driver.executeUserQuery(
        query: statement, rowCap: nil, parameters: nil, context: PluginStatementContext(resultByteLimit: probe.byteLimit)
    )
    let seconds = String(format: "%.3f", Date().timeIntervalSince(started))
    let kept = bounded.rows.count
    let leading: Bool
    if read.unordered == true {
        var left = whole.rows.map { $0.description }
        leading = bounded.rows.allSatisfy { row in
            guard let index = left.firstIndex(of: row.description) else { return false }
            left.remove(at: index)
            return true
        }
    } else {
        leading = kept <= whole.rows.count && Array(whole.rows.prefix(kept)) == bounded.rows
    }
    // The row that crosses the limit marks a read cut even when it is the last one.
    let crossed = bytes(bounded.rows) > probe.byteLimit
    let cut = kept < whole.rows.count || whole.isTruncated || crossed
    let label = statement.count > 60 ? String(statement.prefix(60)) + "..." : statement
    var line = "\(label): \(kept) of \(whole.rows.count) rows, \(bytes(bounded.rows)) bytes kept"
    line += ", \(bytes(bounded.rows.dropLast())) before the last, truncated \(bounded.isTruncated), \(seconds) s"
    print(line)
    if !leading {
        failures.append("\(label): the cut read is not the leading rows of the whole one")
        let differs = zip(whole.rows, bounded.rows).enumerated().first { $0.element.0 != $0.element.1 }?.offset ?? min(kept, whole.rows.count)
        print("  columns \(whole.columns) and \(bounded.columns), first difference at row \(differs)")
        if differs < kept, differs < whole.rows.count {
            print("  whole \(whole.rows[differs])\n  cut   \(bounded.rows[differs])")
        }
    }
    if bounded.isTruncated != cut { failures.append("\(label): truncated is \(bounded.isTruncated), want \(cut)") }
    if kept < whole.rows.count, !crossed {
        failures.append("\(label): stopped at \(bytes(bounded.rows)) bytes, before the limit")
    }
    if bytes(bounded.rows.dropLast()) > probe.byteLimit {
        failures.append("\(label): kept rows past the one that crossed the limit")
    }
}
guard failures.isEmpty else { throw ProbeFailure(description: failures.joined(separator: "\n")) }
print("PASS: \(probe.reads.count) reads")
