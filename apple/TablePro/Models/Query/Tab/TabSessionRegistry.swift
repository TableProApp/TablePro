//
//  TabSessionRegistry.swift
//  TablePro
//

import Foundation

@MainActor
final class TabSessionRegistry {
    private var sessions: [UUID: TabSession] = [:]
    private let reaper: ResultReaper

    init(reaper: ResultReaper = .offMain) {
        self.reaper = reaper
    }

    func session(for id: UUID) -> TabSession? {
        sessions[id]
    }

    func register(_ session: TabSession) {
        sessions[session.id] = session
    }

    func unregister(id: UUID) {
        let outgoing = sessions[id]?.tableRows
        sessions.removeValue(forKey: id)
        if let outgoing { reaper.reap(consume outgoing) }
    }

    func removeAll() {
        let outgoing = sessions.values.map(\.tableRows)
        sessions.removeAll()
        for rows in outgoing { reaper.reap(rows) }
    }

    func catalogPage(for tabId: UUID) -> CatalogPage? {
        sessions[tabId]?.catalogPage
    }

    func setCatalogPage(_ page: CatalogPage?, for tabId: UUID) {
        guard let page else {
            sessions[tabId]?.catalogPage = nil
            return
        }
        ensureSession(for: tabId).catalogPage = page
    }

    // MARK: - Row data access

    func tableRows(for tabId: UUID) -> TableRows {
        sessions[tabId]?.tableRows ?? TableRows()
    }

    func existingTableRows(for tabId: UUID) -> TableRows? {
        guard let session = sessions[tabId] else { return nil }
        guard !session.tableRows.rows.isEmpty || !session.tableRows.columns.isEmpty else { return nil }
        return session.tableRows
    }

    func setTableRows(_ rows: TableRows, for tabId: UUID) {
        let session = ensureSession(for: tabId)
        let outgoing = session.tableRows
        // A committed result holds every row; sealing its store lets the off-screen budget spill it (#4556).
        rows.store?.markComplete()
        session.tableRows = rows
        reaper.reap(consume outgoing)
        session.dataRevision &+= 1
        session.bufferEpoch &+= 1
        session.rowSetRevision &+= 1
    }

    // `mutate` must not read this tab's rows back from the registry: they are out of the session while it runs.
    @discardableResult
    func updateTableRows(for tabId: UUID, _ mutate: (inout TableRows) -> Delta) -> Delta {
        let session = ensureSession(for: tabId)
        var rows = session.tableRows
        // A buffer the session still held would be copied whole by the first write, once per edit.
        session.tableRows = TableRows()
        let delta = mutate(&rows)
        // Fetch All installs a new complete store through this path; seal it so the budget may spill it (#4556).
        rows.store?.markComplete()
        session.tableRows = rows
        session.dataRevision &+= 1
        if delta.changesRowSet {
            session.rowSetRevision &+= 1
        }
        return delta
    }

    func removeTableRows(for tabId: UUID) {
        guard let session = sessions[tabId] else { return }
        let outgoing = session.tableRows
        session.tableRows = TableRows()
        reaper.reap(consume outgoing)
        session.dataRevision &+= 1
        session.bufferEpoch &+= 1
        session.rowSetRevision &+= 1
    }

    func isStale(_ tabId: UUID) -> Bool {
        sessions[tabId]?.freshness.isStale ?? false
    }

    /// Whether the next load has to fetch the table's definition rather than reuse the metadata the
    /// tab holds.
    func needsDefinition(_ tabId: UUID) -> Bool {
        sessions[tabId]?.freshness.needsDefinition ?? false
    }

    /// Records that the tab's table changed. Nothing is discarded, and a tab holding no rows is
    /// marked all the same: an empty collection can gain its first document.
    func recordChange(_ change: TableFreshness.Change, for tabId: UUID) {
        ensureSession(for: tabId).freshness.record(change)
    }

    /// For a tab pointed at another table. Its marks describe the table it showed before, and a
    /// definition mark makes the next table's first page wait for a schema fetch it does not need.
    func forgetFreshness(for tabId: UUID) {
        sessions[tabId]?.freshness = TableFreshness()
    }

    func pendingChange(for tabId: UUID) -> TableFreshness.Change? {
        sessions[tabId]?.freshness.pendingChange
    }

    func definitionIsCurrent(asOf startedAt: ContinuousClock.Instant, for tabId: UUID) -> Bool {
        sessions[tabId]?.freshness.definitionIsCurrent(asOf: startedAt) ?? true
    }

    /// Called only where a fetched result is committed. `setTableRows` also installs rows the tab
    /// already held, a result set switch or a re-sort, and those answer nothing about the change.
    /// Answers whether the read covered a change to the table's rows.
    @discardableResult
    func recordRead(_ read: TableFreshness.Read, for tabId: UUID) -> Bool {
        sessions[tabId]?.freshness.record(read) ?? false
    }

    func stageViewportPlacement(_ placement: GridViewportPlacement, for tabId: UUID) {
        guard let session = sessions[tabId] else { return }
        session.viewportStage = GridViewportStage(bufferEpoch: session.bufferEpoch, placement: placement)
    }

    func takeViewportPlacement(for tabId: UUID) -> GridViewportPlacement? {
        guard let session = sessions[tabId], let stage = session.viewportStage else { return nil }
        session.viewportStage = nil
        guard stage.bufferEpoch == session.bufferEpoch else { return nil }
        return stage.placement
    }

    private func ensureSession(for tabId: UUID) -> TabSession {
        if let existing = sessions[tabId] {
            return existing
        }
        let session = TabSession(id: tabId)
        sessions[tabId] = session
        return session
    }
}

private let reaperQueue = DispatchQueue(label: "com.TablePro.result-reaper", qos: .utility)

// Drops a discarded result's last reference off the main actor. A store-backed result holds the core's columnar buffer
// (ADR 0063); freeing it on the main actor hitches the grid, so the registry hands the outgoing result here when a tab
// reloads, clears or closes. Injectable so a test can watch what gets reaped.
struct ResultReaper: Sendable {
    let reap: @Sendable (consuming TableRows) -> Void

    static let offMain = ResultReaper { (rows: consuming TableRows) in
        guard rows.store != nil else { return }
        let held = consume rows
        reaperQueue.async { withExtendedLifetime(held) {} }
    }

    // Blocks until the queue has run every reap enqueued so far; a serial queue drains in order.
    // A no-leak test closes a tab, then flushes before it asserts the registry is the last holder.
    static func flushForTesting() {
        reaperQueue.sync {}
    }
}
