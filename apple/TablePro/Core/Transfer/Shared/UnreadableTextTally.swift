import Foundation
import os
import TableProPluginKit

// SQL Server sends U+FFFD for a byte its code page cannot convert. An export writes the value as read, so the readable
// rest survives and a NOT NULL column still restores, and the run says how many values it wrote that way.
nonisolated final class UnreadableTextTally: Sendable {
    typealias Test = @Sendable (PluginCellValue) -> Bool
    typealias Rewrite = @Sendable (_ column: Int, _ value: PluginCellValue) -> PluginCellValue
    // The value a column's writer gets, for a source masked after the count.
    typealias RewriteForHeader = @Sendable (PluginStreamHeader) -> Rewrite?

    private let holdsUnreadableText: Test?
    private let counts = OSAllocatedUnfairLock<[(table: String, count: Int)]>(initialState: [])

    // Nil for an engine that never reads text that way: its streams pass through untouched.
    init(holdsUnreadableText: Test?) {
        self.holdsUnreadableText = holdsUnreadableText
    }

    // One line per table, or one for the whole run where the rows are a result with no table to name.
    func warnings(namingTables: Bool = true) -> [String] {
        let tables = counts.withLock { $0 }
        guard namingTables else {
            let total = tables.reduce(0) { $0 + $1.count }
            return total > 0 ? [Self.warning(count: total)] : []
        }
        return tables.map { Self.warning(count: $0.count, table: $0.table) }
    }

    func count(in rows: some Sequence<PluginRow>, rewrite: Rewrite? = nil) -> Int {
        guard let holdsUnreadableText else { return 0 }
        var found = 0
        for row in rows {
            for (column, value) in row.enumerated() where holdsUnreadableText(value) {
                if let rewrite, !holdsUnreadableText(rewrite(column, value)) { continue }
                found += 1
            }
        }
        return found
    }

    func record(_ rows: some Sequence<PluginRow>, table: String, rewrite: Rewrite? = nil) {
        let found = count(in: rows, rewrite: rewrite)
        guard found > 0 else { return }
        counts.withLock { tables in
            if let index = tables.firstIndex(where: { CatalogName.same($0.table, table) }) {
                tables[index].count += found
            } else {
                tables.append((table, found))
            }
        }
    }

    func counting(
        _ stream: AsyncThrowingStream<PluginStreamElement, Error>,
        table: String,
        rewriteFor: RewriteForHeader? = nil
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard holdsUnreadableText != nil else { return stream }
        let source = TallyingSource(stream)
        return AsyncThrowingStream(unfolding: { [self] in
            guard let element = try await source.next() else { return nil }
            switch element {
            case .header(let header): source.rewrite = rewriteFor?(header)
            case .rows(let rows): record(rows, table: table, rewrite: source.rewrite)
            }
            return element
        })
    }

    func counting(
        _ stream: AsyncThrowingStream<PluginExportStreamElement, Error>,
        table: String,
        rewriteFor: RewriteForHeader? = nil
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        guard holdsUnreadableText != nil else { return stream }
        let source = TallyingSource(stream)
        return AsyncThrowingStream(unfolding: { [self] in
            guard let element = try await source.next() else { return nil }
            if case .header(let header) = element {
                source.rewrite = rewriteFor?(header)
            } else if case .rows(let rows, _) = element {
                record(rows, table: table, rewrite: source.rewrite)
            }
            return element
        })
    }

    // A column the format leaves out of its file holds no value the file carries, so none of its values is counted.
    func counting(
        _ stream: AsyncThrowingStream<PluginExportStreamElement, Error>,
        of object: PluginExportTable,
        rewriteFor: RewriteForHeader? = nil
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        counting(
            stream,
            table: Self.tableName(of: object),
            rewriteFor: Self.leavingOut(object.unwrittenColumns, then: rewriteFor)
        )
    }

    // Matched by bytes, as the format matches the names it leaves out.
    static func leavingOut(_ unwritten: [String], then rewriteFor: RewriteForHeader?) -> RewriteForHeader? {
        guard !unwritten.isEmpty else { return rewriteFor }
        let names = Set(unwritten.map { Array($0.utf8) })
        return { header in
            let rewrite = rewriteFor?(header)
            let skipped = Set(header.columns.indices.filter { names.contains(Array(header.columns[$0].utf8)) })
            guard !skipped.isEmpty else { return rewrite }
            return { column, value in
                guard !skipped.contains(column) else { return .null }
                return rewrite?(column, value) ?? value
            }
        }
    }

    // Two schemas can each hold a table of one name, so a table is counted and named with the container it is in. A
    // part holding a dot is quoted, so `a.b` then `c` and `a` then `b.c` read, and count, as two tables.
    static func tableName(of table: PluginExportTable) -> String {
        let name = namePart(table.name)
        guard let container = [table.schema, table.databaseName].compactMap({ $0 }).first(where: { !$0.isEmpty }) else {
            return name
        }
        return "\(namePart(container)).\(name)"
    }

    private static func namePart(_ part: String) -> String {
        guard part.utf8.contains(where: { $0 == UInt8(ascii: ".") || $0 == UInt8(ascii: "\"") }) else { return part }
        return "\"" + part.replacingOccurrences(of: "\"", with: "\"\"", options: .literal) + "\""
    }

    // Explicit singular and plural keys: `String(localized:)` does not inflect.
    static func warning(count: Int, table: String? = nil) -> String {
        switch (table, count == 1) {
        case (let table?, true):
            String(
                format: String(localized: "%@: 1 value holds text the server sent in a form that could not be read. U+FFFD stands in for the unreadable part."),
                table
            )
        case (let table?, false):
            String.localizedStringWithFormat(
                String(localized: "%1$@: %2$lld values hold text the server sent in a form that could not be read. U+FFFD stands in for the unreadable part."),
                table,
                count
            )
        case (nil, true):
            String(localized: "1 value holds text the server sent in a form that could not be read. U+FFFD stands in for the unreadable part.")
        case (nil, false):
            String.localizedStringWithFormat(
                String(localized: "%lld values hold text the server sent in a form that could not be read. U+FFFD stands in for the unreadable part."),
                count
            )
        }
    }

    // A clipboard copy has no alert to carry the warning, so the SQL states it first.
    static func leadingComment(count: Int, before statements: String) -> String {
        guard count > 0, !statements.isEmpty else { return statements }
        return "-- \(warning(count: count))\n\(statements)"
    }
}

// One consumer reads an export stream, so one call at a time reaches the iterator.
nonisolated private final class TallyingSource<Element: Sendable>: @unchecked Sendable {
    private var iterator: AsyncThrowingStream<Element, Error>.AsyncIterator
    var rewrite: UnreadableTextTally.Rewrite?

    init(_ stream: AsyncThrowingStream<Element, Error>) {
        iterator = stream.makeAsyncIterator()
    }

    func next() async throws -> Element? {
        try await iterator.next()
    }
}
