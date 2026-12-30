import Foundation
import TableProPluginKit

// Opens its rows on the first pull, for a read that needs an answer from the server before its statement runs.
// One consumer reads an export stream, so one call at a time reaches the iterator.
nonisolated final class DeferredExportRows: @unchecked Sendable {
    typealias Rows = AsyncThrowingStream<PluginExportStreamElement, Error>

    private var open: (@Sendable () async throws -> Rows)?
    private var iterator: Rows.AsyncIterator?

    private init(_ open: @escaping @Sendable () async throws -> Rows) {
        self.open = open
    }

    static func opening(_ open: @escaping @Sendable () async throws -> Rows) -> Rows {
        let deferred = DeferredExportRows(open)
        return AsyncThrowingStream(unfolding: { try await deferred.next() })
    }

    private func next() async throws -> PluginExportStreamElement? {
        if let open {
            self.open = nil
            iterator = try await open().makeAsyncIterator()
        }
        return try await iterator?.next()
    }
}
