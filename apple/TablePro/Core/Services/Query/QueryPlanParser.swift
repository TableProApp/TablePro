//
//  QueryPlanParser.swift
//  TablePro
//
//  Parses EXPLAIN output into QueryPlan tree for visualization.
//

import Foundation
import TableProFFI
import TableProPluginKit

// MARK: - Parser Protocol

protocol QueryPlanParser {
    func parse(rawText: String) -> QueryPlan?
}

// MARK: - Parsers in the core

// PostgreSQL's, MySQL's and SQLite's plans are read by the core's parsers (core ADR 0122).
struct CorePlanParser: QueryPlanParser {
    let format: ExplainPlanFormat

    func parse(rawText: String) -> QueryPlan? {
        let format = format.rawValue
        return Self.onDeepStack {
            parseQueryPlan(format: format, rawText: rawText).map(QueryPlan.init(core:))
        }
    }

    // A plan crosses the FFI as nested records, read one call per level, and the core reads a plan 255 levels deep.
    // A 512 KiB worker stack runs out about 240 levels down in a Debug build.
    private static func onDeepStack(_ body: @escaping @Sendable () -> QueryPlan?) -> QueryPlan? {
        nonisolated(unsafe) var value: QueryPlan?
        let finished = DispatchSemaphore(value: 0)
        let thread = Thread {
            value = body()
            finished.signal()
        }
        thread.stackSize = 8 << 20
        thread.start()
        finished.wait()
        return value
    }
}

struct PostgreSQLPlanParser: QueryPlanParser {
    func parse(rawText: String) -> QueryPlan? {
        CorePlanParser(format: .postgresJson).parse(rawText: rawText)
    }
}

struct MySQLPlanParser: QueryPlanParser {
    func parse(rawText: String) -> QueryPlan? {
        CorePlanParser(format: .mysqlComposite).parse(rawText: rawText)
    }
}

struct SQLitePlanParser: QueryPlanParser {
    func parse(rawText: String) -> QueryPlan? {
        CorePlanParser(format: .sqliteQueryPlan).parse(rawText: rawText)
    }
}

extension QueryPlan {
    init(core plan: QueryPlanInfo) {
        self.init(
            rootNode: QueryPlanNode(core: plan.root),
            planningTime: plan.planningTime,
            executionTime: plan.executionTime,
            rawText: plan.rawText
        )
    }
}

extension QueryPlanNode {
    init(core node: QueryPlanNodeInfo) {
        self.init(
            operation: node.operation,
            relation: node.relation,
            schema: node.schema,
            alias: node.alias,
            estimatedStartupCost: node.estimatedStartupCost,
            estimatedTotalCost: node.estimatedTotalCost,
            estimatedRows: node.estimatedRows.map(Int.init),
            estimatedWidth: node.estimatedWidth.map(Int.init),
            actualStartupTime: node.actualStartupTime,
            actualTotalTime: node.actualTotalTime,
            actualRows: node.actualRows.map(Int.init),
            actualLoops: node.actualLoops.map(Int.init),
            properties: Self.worded(node.properties),
            children: node.children.map(QueryPlanNode.init(core:)),
            costFraction: node.costFraction,
            warnings: node.warnings,
            reportedTotalActualRows: node.reportedTotalActualRows.map(Int.init),
            missingIndexes: node.missingIndexes.map {
                QueryPlanMissingIndex(impact: $0.impact, createStatement: $0.createStatement)
            }
        )
    }

    // The core marks a MySQL node that never ran with an English value; the app words it.
    private static func worded(_ properties: [String: String]) -> [String: String] {
        guard properties["Execution"] == "Never executed" else { return properties }
        var worded = properties
        worded["Execution"] = String(localized: "Never executed")
        return worded
    }
}

// MARK: - Indented Text Parser (ClickHouse, DuckDB)

/// Parses indented text EXPLAIN output into a tree based on leading whitespace depth.
/// Works for ClickHouse EXPLAIN, DuckDB EXPLAIN, and any text plan with indentation hierarchy.
struct IndentedTextPlanParser: QueryPlanParser {
    func parse(rawText: String) -> QueryPlan? {
        let lines = rawText.components(separatedBy: "\n").filter { !$0.isEmpty }
        guard !lines.isEmpty else { return nil }

        struct ParsedLine {
            let indent: Int
            let text: String
        }
        let parsed: [ParsedLine] = lines.map { line in
            let trimmed = line.drop(while: { $0 == " " || $0 == "\t" })
            let indent = (line as NSString).length - (String(trimmed) as NSString).length
            return ParsedLine(indent: indent, text: String(trimmed))
        }

        // Build tree from indentation
        func buildNodes(from startIndex: Int, parentIndent: Int) -> (nodes: [QueryPlanNode], nextIndex: Int) {
            var nodes: [QueryPlanNode] = []
            var i = startIndex

            while i < parsed.count {
                let line = parsed[i]
                if line.indent <= parentIndent && i > startIndex {
                    break
                }

                let children: [QueryPlanNode]
                let nextI: Int
                if i + 1 < parsed.count && parsed[i + 1].indent > line.indent {
                    let result = buildNodes(from: i + 1, parentIndent: line.indent)
                    children = result.nodes
                    nextI = result.nextIndex
                } else {
                    children = []
                    nextI = i + 1
                }

                nodes.append(QueryPlanNode(
                    operation: line.text,
                    relation: nil, schema: nil, alias: nil,
                    estimatedStartupCost: nil, estimatedTotalCost: nil,
                    estimatedRows: nil, estimatedWidth: nil,
                    actualStartupTime: nil, actualTotalTime: nil,
                    actualRows: nil, actualLoops: nil,
                    properties: [:],
                    children: children
                ))
                i = nextI
            }
            return (nodes, i)
        }

        let result = buildNodes(from: 0, parentIndent: -1)
        guard let rootNode = QueryPlanTreeBuilder.root(from: result.nodes) else { return nil }

        return QueryPlan(rootNode: rootNode, planningTime: nil, executionTime: nil, rawText: rawText)
    }
}

// MARK: - Dameng Text Parser

/// Parses DM8 plans whose hierarchy is encoded by the column the `#` marker sits in.
struct DamengPlanParser: QueryPlanParser {
    private struct ParsedLine {
        let indent: Int
        let operation: String
        let details: String?
    }

    func parse(rawText: String) -> QueryPlan? {
        let lines = rawText.components(separatedBy: .newlines).compactMap(parseLine)
        guard !lines.isEmpty else { return nil }

        func buildNodes(from startIndex: Int, parentIndent: Int) -> (nodes: [QueryPlanNode], nextIndex: Int) {
            var nodes: [QueryPlanNode] = []
            var index = startIndex

            while index < lines.count {
                let line = lines[index]
                if line.indent <= parentIndent && index > startIndex {
                    break
                }

                let children: [QueryPlanNode]
                let nextIndex: Int
                if index + 1 < lines.count, lines[index + 1].indent > line.indent {
                    let nested = buildNodes(from: index + 1, parentIndent: line.indent)
                    children = nested.nodes
                    nextIndex = nested.nextIndex
                } else {
                    children = []
                    nextIndex = index + 1
                }

                nodes.append(QueryPlanNode(
                    operation: line.operation,
                    relation: nil,
                    schema: nil,
                    alias: nil,
                    estimatedStartupCost: nil,
                    estimatedTotalCost: nil,
                    estimatedRows: nil,
                    estimatedWidth: nil,
                    actualStartupTime: nil,
                    actualTotalTime: nil,
                    actualRows: nil,
                    actualLoops: nil,
                    properties: line.details.map { ["Details": $0] } ?? [:],
                    children: children
                ))
                index = nextIndex
            }

            return (nodes, index)
        }

        let result = buildNodes(from: 0, parentIndent: -1)
        guard let root = QueryPlanTreeBuilder.root(from: result.nodes) else { return nil }

        return QueryPlan(rootNode: root, planningTime: nil, executionTime: nil, rawText: rawText)
    }

    private func parseLine(_ line: String) -> ParsedLine? {
        let content = line.drop(while: { $0 == " " || $0 == "\t" })
        let numberEnd = content.prefix(while: { $0.isNumber }).endIndex
        guard numberEnd != content.startIndex else { return nil }

        let afterNumber = content[numberEnd...]
        let indentation = afterNumber.prefix(while: { $0 == " " || $0 == "\t" })
        let text = afterNumber.dropFirst(indentation.count)
        guard text.first == "#" else { return nil }

        let planText = text.dropFirst()
        let parts = planText.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
        let operation = parts[0].trimmingCharacters(in: .whitespaces)
        guard !operation.isEmpty else { return nil }
        let details = parts.count == 2 ? parts[1].trimmingCharacters(in: .whitespaces) : nil

        return ParsedLine(
            indent: line.distance(from: line.startIndex, to: text.startIndex),
            operation: operation,
            details: details?.isEmpty == false ? details : nil
        )
    }
}

// MARK: - CockroachDB Parser

/// Parses CockroachDB `EXPLAIN` and `EXPLAIN ANALYZE` text output. CockroachDB
/// renders plans as a tree using `•` node markers with `│ ├── └──` tree-drawing
/// characters, and `key: value` properties indented beneath each node.
struct CockroachDBPlanParser: QueryPlanParser {
    private struct RawNode {
        let depth: Int
        let operation: String
        var properties: [String: String]
    }

    private static let knownKeys: Set<String> = ["estimated row count", "actual row count", "table"]
    private static let treeDecoration = CharacterSet(charactersIn: " \t│├└─")

    func parse(rawText: String) -> QueryPlan? {
        let lines = rawText.components(separatedBy: "\n")

        var planningTime: Double?
        var executionTime: Double?
        var nodes: [RawNode] = []

        for line in lines {
            guard let bulletRange = line.range(of: "•") else {
                let trimmed = line.trimmingCharacters(in: Self.treeDecoration)
                guard !trimmed.isEmpty, let (key, value) = Self.keyValue(trimmed) else { continue }
                switch key {
                case "planning time":
                    planningTime = Self.milliseconds(from: value)
                case "execution time":
                    executionTime = Self.milliseconds(from: value)
                default:
                    if !nodes.isEmpty {
                        nodes[nodes.count - 1].properties[key] = value
                    }
                }
                continue
            }

            let depth = line.distance(from: line.startIndex, to: bulletRange.lowerBound)
            let operation = line[bulletRange.upperBound...].trimmingCharacters(in: .whitespaces)
            nodes.append(RawNode(depth: depth, operation: operation, properties: [:]))
        }

        let roots = QueryPlanTreeBuilder.forest(from: nodes, depth: \.depth) { raw, children in
            Self.makeNode(raw, children: children)
        }
        guard let rootNode = QueryPlanTreeBuilder.root(from: roots) else { return nil }

        return QueryPlan(
            rootNode: rootNode,
            planningTime: planningTime,
            executionTime: executionTime,
            rawText: rawText
        )
    }

    private static func makeNode(_ raw: RawNode, children: [QueryPlanNode]) -> QueryPlanNode {
        let relation = raw.properties["table"].map { value in
            String(value.split(separator: "@").first ?? Substring(value))
        }
        let properties = raw.properties.filter { !knownKeys.contains($0.key) }
        return QueryPlanNode(
            operation: raw.operation.isEmpty ? "Unknown" : raw.operation,
            relation: relation,
            schema: nil,
            alias: nil,
            estimatedStartupCost: nil,
            estimatedTotalCost: nil,
            estimatedRows: rowCount(from: raw.properties["estimated row count"]),
            estimatedWidth: nil,
            actualStartupTime: nil,
            actualTotalTime: nil,
            actualRows: rowCount(from: raw.properties["actual row count"]),
            actualLoops: nil,
            properties: properties,
            children: children
        )
    }

    private static func keyValue(_ line: String) -> (key: String, value: String)? {
        guard let separator = line.range(of: ": ") else { return nil }
        let key = String(line[..<separator.lowerBound])
            .trimmingCharacters(in: .whitespaces)
            .lowercased()
        let value = String(line[separator.upperBound...]).trimmingCharacters(in: .whitespaces)
        guard !key.isEmpty else { return nil }
        return (key, value)
    }

    private static func rowCount(from value: String?) -> Int? {
        guard let value else { return nil }
        let digits = value.prefix { $0.isNumber || $0 == "," }
            .filter { $0 != "," }
        return Int(digits)
    }

    private static func milliseconds(from value: String) -> Double? {
        let trimmed = value.trimmingCharacters(in: .whitespaces)
        let numberPart = trimmed.prefix { $0.isNumber || $0 == "." }
        guard let number = Double(numberPart) else { return nil }
        let unit = trimmed.dropFirst(numberPart.count).trimmingCharacters(in: .whitespaces).lowercased()
        switch unit {
        case "s": return number * 1_000
        case "µs", "us": return number / 1_000
        default: return number
        }
    }
}
