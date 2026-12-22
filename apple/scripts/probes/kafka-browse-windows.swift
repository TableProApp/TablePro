// Two grid tabs on one topic keep their own windows, and a read under a byte limit keeps the newest rows it reaches.
// Run it on a new, empty topic of one partition, on a broker from 2.8 on and on one before it, which sends no topic id.
// kafka-topics.sh --bootstrap-server 127.0.0.1:9092 --create --topic probe-windows --partitions 1
// swiftc -F "$PRODUCTS" -framework TableProPluginKit -Xlinker -rpath -Xlinker "$PRODUCTS" kafka-browse-windows.swift -o /tmp/kafka-windows
// /tmp/kafka-windows "$PRODUCTS/KafkaDriverPlugin.tableplugin" 127.0.0.1 9092 probe-windows

import Foundation
import TableProPluginKit

private struct ProbeFailure: Error, CustomStringConvertible {
    let description: String
}

private func offsets(_ result: PluginQueryResult) -> [Int] {
    let column = result.columns.firstIndex(of: "offset") ?? 1
    return result.rows.compactMap { row in
        guard case .text(let offset) = row[column] else { return nil }
        return Int(offset)
    }
}

guard CommandLine.arguments.count == 5, let port = Int(CommandLine.arguments[3]) else {
    throw ProbeFailure(description: "Expected the plugin bundle path, the broker host, its port and an empty topic")
}
guard let bundle = Bundle(url: URL(fileURLWithPath: CommandLine.arguments[1])) else {
    throw ProbeFailure(description: "Missing plugin bundle")
}
try bundle.loadAndReturnError()
guard let plugin = bundle.principalClass as? any DriverPlugin.Type else {
    throw ProbeFailure(description: "Missing driver plugin")
}
let config = DriverConnectionConfig(host: CommandLine.arguments[2], port: port, username: "", password: "", database: "")
let driver = plugin.init().createDriver(config: config)
try await driver.connect()
defer { driver.disconnect() }

let topic = CommandLine.arguments[4]
let body = String(repeating: "x", count: 64 * 1_024)
func produce(_ count: Int) async throws {
    for index in 0 ..< count {
        _ = try await driver.execute(query: "PRODUCE \"\(topic)\" KEY k\(index) VALUE \"\(body)\" PARTITION 0")
    }
}
try await produce(40)

func page(_ tab: UUID, offset: Int) async throws -> [Int] {
    guard let statement = driver.buildBrowseQuery(
        table: topic, schema: nil, sortColumns: [], columns: [], limit: 10, offset: offset, browse: tab
    ) else { throw ProbeFailure(description: "The driver built no browse statement") }
    return offsets(try await driver.execute(query: statement))
}

let tabA = UUID()
let tabB = UUID()
let firstA = try await page(tabA, offset: 0)
try await produce(5)
let firstB = try await page(tabB, offset: 0)
let secondA = try await page(tabA, offset: 10)
let secondB = try await page(tabB, offset: 10)
guard firstA == Array(30 ..< 40), secondA == Array(20 ..< 30) else {
    throw ProbeFailure(description: "Tab A read \(firstA) then \(secondA)")
}
guard firstB == Array(35 ..< 45), secondB == Array(25 ..< 35) else {
    throw ProbeFailure(description: "Tab B read \(firstB) then \(secondB)")
}
print("PASS: tab A pages \(firstA.first!)...\(secondA.first!), tab B pages \(firstB.first!)...\(secondB.first!)")

let limited = try await driver.executeUserQuery(
    query: "CONSUME \"\(topic)\" FROM NEWEST LIMIT 40",
    rowCap: nil,
    parameters: nil,
    context: PluginStatementContext(resultByteLimit: 256 * 1_024)
)
guard offsets(limited) == [44, 43, 42, 41], limited.isTruncated else {
    throw ProbeFailure(description: "The byte-limited read kept \(offsets(limited))")
}
let deep = try await driver.executeUserQuery(
    query: "CONSUME \"\(topic)\" FROM NEWEST LIMIT 10 SKIP 10",
    rowCap: nil,
    parameters: nil,
    context: PluginStatementContext(resultByteLimit: 128 * 1_024)
)
guard offsets(deep) == [34, 33], deep.isTruncated else {
    throw ProbeFailure(description: "The byte-limited deep read kept \(offsets(deep))")
}
let forward = try await driver.executeUserQuery(
    query: "CONSUME \"\(topic)\" FROM OLDEST LIMIT 40 SKIP 2",
    rowCap: nil,
    parameters: nil,
    context: PluginStatementContext(resultByteLimit: 128 * 1_024)
)
guard offsets(forward) == [2, 3], forward.isTruncated else {
    throw ProbeFailure(description: "The byte-limited forward read kept \(offsets(forward))")
}
print("PASS: byte-limited reads kept \(offsets(limited)), \(offsets(deep)) and \(offsets(forward))")
