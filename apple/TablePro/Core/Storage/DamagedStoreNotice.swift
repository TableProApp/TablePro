import AppKit
import Combine

// A store the app could not read was set aside and replaced. Nothing is left to decide, so it is a notice on Welcome,
// never an alert at launch (HIG Alerts: "Avoid showing an alert when your app starts").
@MainActor
final class DamagedStoreNotice: ObservableObject {
    static let shared = DamagedStoreNotice()

    struct Entry: Equatable {
        let title: String
        let detail: String
        let setAsideURL: URL
    }

    @Published private(set) var entries: [Entry] = []

    nonisolated static func queryHistorySetAside(_ setAside: SetAsideDamagedStore) {
        let detail = String(
            format: String(localized: "A new history was started. The old file was kept as “%@”."),
            setAside.setAsideURL.lastPathComponent
        )
        let url = setAside.setAsideURL
        Task { @MainActor in
            shared.add(Entry(title: String(localized: "Query History Couldn't Be Read"), detail: detail, setAsideURL: url))
        }
    }

    nonisolated static func savedQueriesSetAside(_ setAside: SetAsideDamagedStore) {
        let detail = String(
            format: String(localized: "An empty list was started. Nothing was deleted: the old file was kept as “%@”."),
            setAside.setAsideURL.lastPathComponent
        )
        let url = setAside.setAsideURL
        Task { @MainActor in
            shared.add(Entry(title: String(localized: "Saved Queries Couldn't Be Read"), detail: detail, setAsideURL: url))
        }
    }

    func add(_ entry: Entry) {
        guard !entries.contains(entry) else { return }
        entries.append(entry)
    }

    func dismiss(_ entry: Entry) {
        entries.removeAll { $0 == entry }
    }

    func showInFinder(_ entry: Entry) {
        NSWorkspace.shared.activateFileViewerSelecting([entry.setAsideURL])
    }
}
