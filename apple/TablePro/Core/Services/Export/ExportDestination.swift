import Foundation

// A format that writes several files leaves the chosen name alone, and an older file may already sit there.
nonisolated struct ExportDestination {
    private struct Stamp: Equatable {
        let fileNumber: Int?
        let modified: Date?
        let size: Int?

        init?(_ url: URL) {
            guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path) else { return nil }
            fileNumber = attributes[.systemFileNumber] as? Int
            modified = attributes[.modificationDate] as? Date
            size = attributes[.size] as? Int
        }
    }

    private let url: URL
    private let before: Stamp?

    init(_ url: URL) {
        self.url = url
        before = Stamp(url)
    }

    var writtenFile: URL? {
        let now = Stamp(url)
        return now == nil || now == before ? nil : url
    }
}
