// Refreshing page one of a grid tab gets further through a run of aborted transactions above the newest messages,
// on a broker before 2.8 too, which sends no topic id. The probe writes 3 messages to the topic, so give it a new one.
// Topic: one partition holding committed messages, then over 256 MiB of one aborted transaction. One way to write it:
//   seq 0 19 | kafka-console-producer --bootstrap-server 127.0.0.1:9092 --topic probe-aborted
//   kafka-producer-perf-test --topic probe-aborted --num-records 100000 --record-size 100000 --throughput 300 \
//     --producer-props bootstrap.servers=127.0.0.1:9092 max.request.size=2000000 transaction.timeout.ms=10000 \
//     --transactional-id probe-aborted --transaction-duration-ms 3600000
// The broker expires the open transaction after about 10 s and aborts it; the producer then stops, fenced.
// swiftc -F "$PRODUCTS" -framework TableProPluginKit -Xlinker -rpath -Xlinker "$PRODUCTS" kafka-aborted-refresh.swift -o /tmp/kafka-aborted
// /tmp/kafka-aborted "$PRODUCTS/KafkaDriverPlugin.tableplugin" 127.0.0.1 9092 probe-aborted 20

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

guard CommandLine.arguments.count == 6, let port = Int(CommandLine.arguments[3]),
      let committed = Int(CommandLine.arguments[5]) else {
    throw ProbeFailure(description: "Expected the plugin bundle path, the broker host, its port, the topic and its committed count")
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
let tab = UUID()
guard let pageOne = driver.buildBrowseQuery(
    table: topic, schema: nil, sortColumns: [], columns: [], limit: 10, offset: 0, browse: tab
) else { throw ProbeFailure(description: "The driver built no browse statement") }

// Messages written while page one is cut short wait until it completes: a refresh reads back from the same end.
let wanted = Set((committed - 10) ..< committed)
var wroteDuringTheRead = false
for refresh in 0 ..< 6 {
    let started = Date()
    let read = try await driver.execute(query: pageOne)
    let seconds = String(format: "%.1f", Date().timeIntervalSince(started))
    print("read \(refresh): \(offsets(read).count) rows in \(seconds) s, status \(read.statusMessage ?? "none")")
    if Set(offsets(read)) == wanted {
        print("PASS: page one reached offsets \(committed - 10)...\(committed - 1) after \(refresh + 1) reads")
        guard wroteDuringTheRead else { exit(0) }
        // A broker without topic ids cannot show the topic was not recreated, so a new window reads the aborted run again.
        let next = try await driver.execute(query: pageOne)
        let late = offsets(next).filter { $0 >= committed }
        guard late.count == 3, offsets(next).count == 10 || next.statusMessage != nil else {
            throw ProbeFailure(description: "The read after page one completed kept \(offsets(next))")
        }
        print("PASS: the next refresh shows the 3 messages written meanwhile: \(late), \(offsets(next).count) rows in all")
        exit(0)
    }
    if !wroteDuringTheRead {
        for index in 0 ..< 3 {
            _ = try await driver.execute(query: "PRODUCE \"\(topic)\" KEY late\(index) VALUE \"late\" PARTITION 0")
        }
        wroteDuringTheRead = true
    }
}
throw ProbeFailure(description: "Six reads of page one never reached the committed messages")
