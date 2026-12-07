//
//  ClickHouseDashboardProvider.swift
//  TablePro
//

import Foundation
import TableProPluginKit

struct ClickHouseDashboardProvider: ServerDashboardQueryProvider {
    private static let firstReleaseWithQueryIDFunction = [21, 9]

    let supportedPanels: Set<DashboardPanel> = [.activeSessions, .serverMetrics, .slowQueries]
    private let canNameItsOwnQuery: Bool

    init(serverVersion: String?) {
        canNameItsOwnQuery = Self.hasQueryIDFunction(serverVersion: serverVersion)
    }

    func fetchSessions(execute: (String) async throws -> QueryResult) async throws -> [DashboardSession] {
        let result = try await execute(sessionsQuery)
        let col = columnIndex(from: result.columns)
        return result.rows.map { row in
            let elapsed = Double(value(row, at: col["elapsed"])) ?? 0
            let readRows = value(row, at: col["read_rows"])
            let memUsage = value(row, at: col["memory_usage"])
            let stateDescription = "rows: \(readRows), mem: \(formatBytes(memUsage))"
            let secs = SaturatingArithmetic.int(elapsed)
            return DashboardSession(
                id: value(row, at: col["query_id"]),
                user: value(row, at: col["user"]),
                database: value(row, at: col["current_database"]),
                state: stateDescription,
                durationSeconds: secs,
                duration: formatDuration(seconds: secs),
                query: value(row, at: col["query"]),
                canCancel: false,
                activity: .running
            )
        }
    }

    func fetchMetrics(execute: (String) async throws -> QueryResult) async throws -> [DashboardMetric] {
        var metrics: [DashboardMetric] = []

        let metricsResult = try await execute("""
            SELECT metric, value FROM system.metrics
            WHERE metric IN ('Query', 'Merge', 'PartMutation')
            """)
        let col = columnIndex(from: metricsResult.columns)
        for row in metricsResult.rows {
            let metric = value(row, at: col["metric"])
            let val = value(row, at: col["value"])
            let (label, icon) = metricDisplay(for: metric)
            metrics.append(DashboardMetric(
                id: metric.lowercased(),
                label: label,
                value: val,
                unit: "",
                icon: icon
            ))
        }

        let diskResult = try await execute("""
            SELECT formatReadableSize(sum(bytes_on_disk)) AS disk_usage
            FROM system.parts WHERE active
            """)
        if let row = diskResult.rows.first {
            metrics.append(DashboardMetric(
                id: "disk_usage",
                label: String(localized: "Disk Usage"),
                value: value(row, at: 0),
                unit: "",
                icon: "internaldrive"
            ))
        }

        return metrics
    }

    func fetchSlowQueries(execute: (String) async throws -> QueryResult) async throws -> [DashboardSlowQuery] {
        let sql = """
            SELECT user, query_duration_ms / 1000 AS duration_secs,
                   left(query, 1000) AS query
            FROM system.query_log
            WHERE type = 'QueryFinish' AND query_duration_ms > 1000
            ORDER BY event_time DESC
            LIMIT 20
            """
        let result = try await execute(sql)
        let col = columnIndex(from: result.columns)
        return result.rows.map { row in
            // ClickHouse's `/` returns a Float64, such as "1.5".
            let secs = SaturatingArithmetic.int(Double(value(row, at: col["duration_secs"])) ?? 0)
            return DashboardSlowQuery(
                duration: formatDuration(seconds: secs),
                query: value(row, at: col["query"]),
                user: value(row, at: col["user"]),
                database: ""
            )
        }
    }

    func killSessionSQL(processId: String) -> String? {
        guard acceptsProcessId(processId) else { return nil }
        return "KILL QUERY WHERE query_id = '\(processId)'"
    }

    func acceptsProcessId(_ processId: String) -> Bool {
        processId.range(of: Self.queryIdPattern, options: [.regularExpression, .caseInsensitive]) != nil
    }

    private static let queryIdPattern = #"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"#
}

// MARK: - Helpers

private extension ClickHouseDashboardProvider {
    static func hasQueryIDFunction(serverVersion: String?) -> Bool {
        let release = (serverVersion ?? "").split(separator: ".").prefix(2).compactMap { Int($0) }
        guard release.count == firstReleaseWithQueryIDFunction.count else { return false }
        return !release.lexicographicallyPrecedes(firstReleaseWithQueryIDFunction)
    }

    var sessionsQuery: String {
        let ownQueryExclusion = canNameItsOwnQuery ? "\nWHERE query_id != queryID()" : ""
        return """
            SELECT query_id, user, current_database, elapsed, read_rows,
                   memory_usage, left(query, 1000) AS query
            FROM system.processes\(ownQueryExclusion)
            ORDER BY elapsed DESC
            """
    }

    func columnIndex(from columns: [String]) -> [String: Int] {
        var map: [String: Int] = [:]
        for (index, name) in columns.enumerated() {
            map[name.lowercased()] = index
        }
        return map
    }

    func value(_ row: [PluginCellValue], at index: Int?) -> String {
        guard let index, index < row.count else { return "" }
        return row[index].asText ?? ""
    }

    func formatDuration(seconds: Int) -> String {
        DurationFormatting.string(seconds: seconds)
    }

    func formatBytes(_ string: String) -> String {
        ByteSizeFormatting.string(byteString: string)
    }

    func metricDisplay(for metric: String) -> (String, String) {
        switch metric {
        case "Query":
            return (String(localized: "Active Queries"), "bolt.horizontal")
        case "Merge":
            return (String(localized: "Active Merges"), "arrow.triangle.merge")
        case "PartMutation":
            return (String(localized: "Part Mutations"), "gearshape.2")
        default:
            return (metric, "chart.bar")
        }
    }
}
