//
//  JSONRowInspectorViewModel.swift
//  TablePro
//
//  Expansion, filtering and foreign key fetching for the JSON inspector.
//

import Combine
import Foundation
import os

/// The referenced-row lookup a foreign key expansion runs, held as a value so a test can drive the
/// model's cancellation and generation rules without a database behind it.
typealias JSONForeignKeyRowFetch = @MainActor (
    _ origin: DatabaseScope,
    _ databaseType: DatabaseType,
    _ reference: JSONForeignKeyRef,
    _ value: String
) async throws -> ForeignKeyRowFetcher.FetchedRow?

@MainActor
final class JSONRowInspectorViewModel: ObservableObject {
    @Published private(set) var root: JSONRowNode?
    @Published private(set) var states = JSONForeignKeyStates()
    /// Session state, not a setting. Following a key costs a query per key, so the tab opens with
    /// them closed however the reader left it last time, and turning it on is a deliberate act.
    @Published private(set) var alwaysExpandForeignKeys = false

    @Published var filterText: String = "" {
        didSet {
            guard filterText != oldValue, !closedUnderFilter.isEmpty else { return }
            closedUnderFilter = []
        }
    }

    @Published private var expanded: Set<JSONNodePath> = []
    /// What the reader shut under the current query. A filter opens everything it kept whatever
    /// `expanded` says, so a click made there is recorded here and lasts as long as the query does.
    @Published private var closedUnderFilter: Set<JSONNodePath> = []
    @Published private var chains: [JSONNodePath: [JSONForeignKeyVisit]] = [:]
    @Published private var fetches: [JSONNodePath: Task<Void, Never>] = [:]
    @Published private var lastSnapshot: JSONRowSnapshot?
    /// Bumped by every rebuild and every reset. A fetch that returns after one discards itself,
    /// because `Task.cancel()` cannot interrupt a query already in flight.
    @Published private var generation = 0
    @Published private var scope: DatabaseScope?
    @Published private var databaseType: DatabaseType?
    private let fetchRow: JSONForeignKeyRowFetch

    private static let logger = Logger(subsystem: "com.TablePro", category: "JSONRowInspector")

    init(fetchRow: @escaping JSONForeignKeyRowFetch = JSONRowInspectorViewModel.fetchThroughDatabase) {
        self.fetchRow = fetchRow
    }

    private static func fetchThroughDatabase(
        origin: DatabaseScope,
        databaseType: DatabaseType,
        reference: JSONForeignKeyRef,
        value: String
    ) async throws -> ForeignKeyRowFetcher.FetchedRow? {
        try await ForeignKeyRowFetcher.fetch(
            origin: origin,
            databaseType: databaseType,
            reference: reference,
            value: value,
            includeForeignKeys: true
        )
    }

    // MARK: - Lifecycle

    /// Drops the tree and every fetched row on disconnect, the way the chat and the edit state do.
    func releaseData() {
        reset()
        filterText = ""
        alwaysExpandForeignKeys = false
    }

    // MARK: - Input

    func update(snapshot: JSONRowSnapshot?) {
        guard let snapshot else {
            reset()
            return
        }
        scope = snapshot.scope
        databaseType = snapshot.databaseType

        guard snapshot != lastSnapshot else { return }
        let isSameRow = snapshot.rowIdentity == lastSnapshot?.rowIdentity
        lastSnapshot = snapshot

        /// A fetched row is held against the key node's path, and a rerun or a refresh keeps a row's
        /// identity while its values move under it. So any content change drops the fetched keys:
        /// leaving them would print the row `artist_id = 1` referenced under a cell that now holds
        /// `artist_id = 2`, which is a wrong row presented as this row's own.
        cancelFetches()
        states = JSONForeignKeyStates()
        chains = [:]
        generation += 1

        let rebuilt = JSONRowNodeBuilder.build(
            columns: snapshot.columns,
            values: snapshot.values,
            columnTypes: snapshot.columnTypes,
            foreignKeys: snapshot.foreignKeys
        )
        root = rebuilt
        if isSameRow {
            expanded.insert(rebuilt.path)
        } else {
            expanded = [rebuilt.path]
            closedUnderFilter = []
            expandContainers(in: rebuilt)
        }

        guard alwaysExpandForeignKeys else { return }
        autoExpandForeignKeys(in: rebuilt)
    }

    private func reset() {
        cancelFetches()
        generation += 1
        lastSnapshot = nil
        root = nil
        expanded = []
        closedUnderFilter = []
        chains = [:]
        states = JSONForeignKeyStates()
    }

    /// An embedded JSON document arrives expanded, the way the grid's own JSON preview shows it.
    /// Only foreign keys cost a round trip, so only they start closed.
    private func expandContainers(in node: JSONRowNode) {
        for child in node.children where child.isContainer {
            expanded.insert(child.path)
            expandContainers(in: child)
        }
    }

    // MARK: - Display

    var displayRows: [JSONDisplayRow] {
        guard let root else { return [] }
        switch JSONRowMatcher.make(query: filterText) {
        case .empty, .invalidRegex:
            return JSONRowFlattener.rows(root: root, expanded: expanded, states: states)
        case .matcher(let matcher):
            let visible = JSONRowFilter.visiblePaths(
                root: root,
                fetchedForeignKeys: states.fetched,
                matcher: matcher
            )
            return JSONRowFlattener.rows(
                root: root,
                expanded: expanded,
                states: states,
                visiblePaths: visible,
                closedUnderFilter: closedUnderFilter,
                matcher: matcher
            )
        }
    }

    var isFilterInvalid: Bool {
        if case .invalidRegex = JSONRowMatcher.make(query: filterText) { return true }
        return false
    }

    var isFiltering: Bool {
        if case .matcher = JSONRowMatcher.make(query: filterText) { return true }
        return false
    }

    // MARK: - Expansion

    /// A line that offers no control toggles nothing: under a filter that is what keeps a foreign
    /// key matched by its value from costing a query whose row the filter would hide again.
    func toggle(row: JSONDisplayRow) {
        guard let root, row.isExpandable else { return }
        if row.foreignKey != nil, states.fetched[row.path] == nil {
            expandForeignKey(at: row.path, in: root)
            return
        }
        guard isFiltering else {
            if expanded.contains(row.path) {
                expanded.remove(row.path)
            } else {
                expanded.insert(row.path)
            }
            return
        }
        if row.isExpanded {
            closedUnderFilter.insert(row.path)
        } else {
            closedUnderFilter.remove(row.path)
        }
    }

    /// Expands what is already in hand. A foreign key that has not been fetched is left alone:
    /// walking every key in a wide row would fire one query per column on a single click.
    func expandAll() {
        guard let root else { return }
        guard !isFiltering else {
            closedUnderFilter = []
            return
        }
        expanded = JSONRowFlattener.expandablePaths(root: root, states: states)
    }

    func collapseAll() {
        guard isFiltering, let root else {
            expanded = []
            return
        }
        closedUnderFilter = JSONRowFlattener.expandablePaths(root: root, states: states)
    }

    // MARK: - Preferences

    func setAlwaysExpandForeignKeys(_ expand: Bool) {
        alwaysExpandForeignKeys = expand
        guard expand, let root else { return }
        autoExpandForeignKeys(in: root)
    }

    // MARK: - Clipboard

    func copyVisible() {
        let text = JSONRowTextRenderer.render(rows: displayRows)
        guard !text.isEmpty else { return }
        ClipboardService.shared.writeText(text)
    }

    /// Each key drawn once, in the order it shows.
    var visibleKeys: [String] {
        Self.unique(displayRows.compactMap(\.key.text))
    }

    var visibleLinks: [String] {
        Self.unique(displayRows.compactMap { row in
            guard case .link(let url) = row.decoration else { return nil }
            return url.absoluteString
        })
    }

    private static func unique(_ texts: [String]) -> [String] {
        var seen: Set<String> = []
        return texts.filter { seen.insert($0).inserted }
    }

    // MARK: - Foreign Keys

    private func autoExpandForeignKeys(in root: JSONRowNode) {
        for child in root.children where child.foreignKey != nil {
            guard states.fetched[child.path] == nil, fetches[child.path] == nil else { continue }
            expandForeignKey(at: child.path, in: root)
        }
    }

    private func expandForeignKey(at path: JSONNodePath, in root: JSONRowNode) {
        guard fetches[path] == nil,
              let scope,
              let databaseType,
              let node = node(at: path, from: root),
              let reference = node.foreignKey,
              let scalar = node.scalar else { return }

        if case .null = scalar { return }
        startFetch(
            path: path,
            reference: reference,
            value: JSONScalarText.unquoted(scalar),
            origin: scope,
            databaseType: databaseType
        )
    }

    private func startFetch(
        path: JSONNodePath,
        reference: JSONForeignKeyRef,
        value: String,
        origin: DatabaseScope,
        databaseType: DatabaseType
    ) {
        let visit = JSONForeignKeyVisit(ref: reference, value: value)
        let chain = chain(endingAt: path)

        switch JSONForeignKeyExpansionPolicy.decide(chain: chain, next: visit) {
        case .cycle:
            states.failures[path] = .cycle
            return
        case .depthLimit:
            states.failures[path] = .depthLimit
            return
        case .allowed:
            break
        }

        states.failures.removeValue(forKey: path)
        states.loading.insert(path)

        let generation = generation
        fetches[path] = Task { [weak self] in
            defer { self?.finishFetch(at: path, generation: generation) }
            do {
                guard let fetch = self?.fetchRow else { return }
                let fetched = try await fetch(origin, databaseType, reference, value)
                guard let self, !Task.isCancelled, generation == self.generation else { return }
                guard let fetched else {
                    self.states.failures[path] = .notFound
                    return
                }
                self.adopt(fetched: fetched, at: path, reference: reference, chain: chain + [visit])
            } catch {
                Self.logger.error("Foreign key expansion failed: \(error.localizedDescription)")
                guard let self, !Task.isCancelled, generation == self.generation else { return }
                let unreadable = (error as? ForeignKeyRowFetcher.FetchFailure) == .unreadableKey
                self.states.failures[path] = .failed(
                    unreadable
                        ? ForeignKeyRowFetcher.FetchFailure.unreadableKeyMessage
                        : String(localized: "Failed to load referenced row")
                )
            }
        }
    }

    private func adopt(
        fetched: ForeignKeyRowFetcher.FetchedRow,
        at path: JSONNodePath,
        reference: JSONForeignKeyRef,
        chain: [JSONForeignKeyVisit]
    ) {
        let expansion = JSONRowNodeBuilder.build(
            path: path,
            key: .name(reference.column),
            columns: fetched.columns,
            values: fetched.values,
            columnTypes: fetched.columnTypes,
            foreignKeys: fetched.foreignKeys
        )
        states.fetched[path] = expansion
        chains[path] = chain
        expanded.insert(path)
        closedUnderFilter.remove(path)
        expandContainers(in: expansion)
    }

    /// A fetch from an earlier generation cleans up nothing.
    ///
    /// `cancelFetches()` already dropped its handle, and `Task.cancel()` cannot interrupt a query
    /// blocked in the driver, so a cancelled fetch still returns, late. Removing its path
    /// unconditionally deleted the handle of the fetch the rebuilt tree had started at the same
    /// path: that one could no longer be cancelled, and the next click on the key started a
    /// second query for it.
    private func finishFetch(at path: JSONNodePath, generation: Int) {
        guard generation == self.generation else { return }
        fetches.removeValue(forKey: path)
        states.loading.remove(path)
    }

    private func cancelFetches() {
        for task in fetches.values { task.cancel() }
        fetches = [:]
    }

    /// The keys already followed to reach `path`, nearest ancestor first, which is what the cycle
    /// check needs: the chain lives on the expansion that produced the subtree, not on the node.
    private func chain(endingAt path: JSONNodePath) -> [JSONForeignKeyVisit] {
        var components = path.components
        while !components.isEmpty {
            components.removeLast()
            if let chain = chains[JSONNodePath(components: components)] { return chain }
        }
        return []
    }

    private func node(at path: JSONNodePath, from root: JSONRowNode) -> JSONRowNode? {
        if path == root.path { return root }
        for child in JSONRowFilter.children(of: root, fetched: states.fetched) {
            if path.components.count >= child.path.components.count,
               Array(path.components.prefix(child.path.components.count)) == child.path.components,
               let found = node(at: path, from: child) {
                return found
            }
        }
        return nil
    }
}
