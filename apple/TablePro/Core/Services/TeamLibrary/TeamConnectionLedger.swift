import Foundation

// The team connections opened on this Mac, each with its account and team. This Mac never saves them, so nothing else
// says after a relaunch whose filters, layouts and windows are kept under a row's id.
@MainActor
internal struct TeamConnectionLedger {
    internal struct Row: Codable, Equatable {
        let id: UUID
        let account: String
        let team: String
    }

    private let defaults: UserDefaults
    private let purge: @MainActor (Set<UUID>) -> Void

    init(
        defaults: UserDefaults = AppStorageEnvironment.shared.defaults,
        purge: @escaping @MainActor (Set<UUID>) -> Void = { ConnectionLocalState.purgeUnreachable($0) }
    ) {
        self.defaults = defaults
        self.purge = purge
    }

    var rows: [Row] {
        guard case .value(let rows) = defaults.read(PreferenceKeys.teamConnectionRows) else { return [] }
        return rows
    }

    func record(_ row: Row) {
        let recorded = rows
        guard !recorded.contains(row) else { return }
        write(recorded.filter { $0.id != row.id } + [row])
    }

    // A row leaves the ledger only after its purge ran, so a quit in between tries again.
    func forget(where isGone: (Row) -> Bool) {
        let recorded = rows
        let gone = Set(recorded.filter(isGone).map(\.id))
        guard !gone.isEmpty else { return }
        purge(gone)
        write(recorded.filter { !gone.contains($0.id) })
    }

    private func write(_ rows: [Row]) {
        guard !rows.isEmpty else {
            defaults.removeValue(for: PreferenceKeys.teamConnectionRows)
            return
        }
        try? defaults.write(rows, to: PreferenceKeys.teamConnectionRows)
    }
}
