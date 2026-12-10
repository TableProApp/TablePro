//
//  DatabaseSearchSession.swift
//  TablePro
//

import Combine
import Foundation
import os

internal enum DatabaseSearchStep: Equatable {
    case configuring
    case searching
    case finished
}

internal enum DatabaseSearchCatalogState: Equatable {
    case idle
    case loading
    case loaded
    case failed(String)
}

// What the Search navigator's scope menu names: a choice that matches the ticked tables, or the tables picked by hand.
internal enum DatabaseSearchScope: Hashable {
    case allTables
    case schema(String)
    case chosenTables
}

internal struct DatabaseSearchSchemaGroup: Identifiable, Equatable {
    internal let schema: String?
    internal let targets: [DatabaseSearchTarget]

    internal var id: String { schema ?? "" }
}

@MainActor
internal final class DatabaseSearchSession: ObservableObject, Identifiable {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "DatabaseSearch")

    internal let id = UUID()
    internal let launch: DatabaseSearchLaunchRequest
    internal let scopeDescription: String
    internal let caseMatching: FilterCaseMatching
    private let reader: any DatabaseSearchReading

    @Published internal var options = DatabaseSearchOptions()
    @Published internal var tableFilter = ""
    @Published internal private(set) var catalogState: DatabaseSearchCatalogState = .idle
    @Published internal private(set) var targets: [DatabaseSearchTarget] = []
    @Published internal private(set) var selectedTargetIds: Set<String> = []

    @Published internal private(set) var step: DatabaseSearchStep = .configuring
    @Published internal private(set) var searchedOptions: DatabaseSearchOptions?
    @Published internal private(set) var totalCount = 0
    @Published internal private(set) var completedCount = 0
    @Published internal private(set) var currentTarget: DatabaseSearchTarget?
    @Published internal private(set) var results: [DatabaseSearchTableResult] = []
    @Published internal private(set) var wasStopped = false
    @Published internal var selectedResultId: String?
    @Published internal private(set) var retryingResultIds: Set<String> = []

    internal private(set) var runTask: Task<Void, Never>?
    internal private(set) var retryTasks: [String: Task<Void, Never>] = [:]
    private var runGeneration = 0

    internal init(
        launch: DatabaseSearchLaunchRequest,
        scopeDescription: String,
        caseMatching: FilterCaseMatching,
        reader: any DatabaseSearchReading
    ) {
        self.launch = launch
        self.scopeDescription = scopeDescription
        self.caseMatching = caseMatching
        self.reader = reader
    }


    internal func loadTablesIfNeeded() async {
        switch catalogState {
        case .loaded, .loading:
            return
        case .idle, .failed:
            break
        }
        catalogState = .loading
        do {
            let found = try await reader.tables()
            targets = found
            selectedTargetIds = Set(found.filter(isPreselected).map(\.id))
            catalogState = .loaded
        } catch is CancellationError {
            catalogState = .idle
        } catch {
            Self.logger.warning("Search catalog unreadable: \(error.publicLogShape, privacy: .public)")
            catalogState = .failed(error.localizedDescription)
        }
    }

    private func isPreselected(_ target: DatabaseSearchTarget) -> Bool {
        guard let schema = launch.schema, !schema.isEmpty else { return true }
        return target.schema == schema
    }


    internal var filteredTargets: [DatabaseSearchTarget] {
        let query = tableFilter.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return targets }
        return targets.filter { $0.displayName.localizedCaseInsensitiveContains(query) }
    }

    internal var schemaGroups: [DatabaseSearchSchemaGroup] {
        var order: [String?] = []
        var grouped: [String: [DatabaseSearchTarget]] = [:]
        for target in filteredTargets {
            let key = target.schema ?? ""
            if grouped[key] == nil { order.append(target.schema) }
            grouped[key, default: []].append(target)
        }
        return order.map { DatabaseSearchSchemaGroup(schema: $0, targets: grouped[$0 ?? ""] ?? []) }
    }

    internal var showsSchemas: Bool {
        targets.contains { $0.schema != nil }
    }

    internal func isSelected(_ target: DatabaseSearchTarget) -> Bool {
        selectedTargetIds.contains(target.id)
    }

    internal func setSelected(_ target: DatabaseSearchTarget, _ isSelected: Bool) {
        if isSelected {
            selectedTargetIds.insert(target.id)
        } else {
            selectedTargetIds.remove(target.id)
        }
    }

    internal func selectAllFiltered() {
        selectedTargetIds.formUnion(filteredTargets.map(\.id))
    }

    internal func deselectAllFiltered() {
        selectedTargetIds.subtract(filteredTargets.map(\.id))
    }

    internal var canSelectAllFiltered: Bool {
        filteredTargets.contains { !selectedTargetIds.contains($0.id) }
    }

    internal var canDeselectAllFiltered: Bool {
        filteredTargets.contains { selectedTargetIds.contains($0.id) }
    }

    internal var schemas: [String] {
        var seen = Set<String>()
        return targets.compactMap(\.schema).filter { seen.insert($0).inserted }
    }

    internal var scope: DatabaseSearchScope {
        if !targets.isEmpty, selectedTargetIds.count == targets.count {
            return .allTables
        }
        for schema in schemas where selectedTargetIds == ids(inSchema: schema) {
            return .schema(schema)
        }
        return .chosenTables
    }

    internal func applyScope(_ scope: DatabaseSearchScope) {
        switch scope {
        case .allTables:
            selectedTargetIds = Set(targets.map(\.id))
        case .schema(let schema):
            selectedTargetIds = ids(inSchema: schema)
        case .chosenTables:
            break
        }
    }

    private func ids(inSchema schema: String) -> Set<String> {
        Set(targets.filter { $0.schema == schema }.map(\.id))
    }

    // Before the catalog answers, the launch alone says what will be searched.
    internal var scopeTitle: String {
        guard catalogState == .loaded else {
            return launch.schema ?? String(localized: "All Tables")
        }
        switch scope {
        case .allTables:
            return String(localized: "All Tables")
        case .schema(let schema):
            return schema
        case .chosenTables:
            return selectedTargetIds.count == 1
                ? String(localized: "1 Table")
                : String(
                    format: String(localized: "%@ Tables"),
                    selectedTargetIds.count.formatted(.number.grouping(.automatic))
                )
        }
    }

    internal var selectionSummary: String {
        String(
            format: String(localized: "%1$@ of %2$@ tables"),
            selectedTargetIds.count.formatted(.number.grouping(.automatic)),
            targets.count.formatted(.number.grouping(.automatic))
        )
    }

    internal var searchDisabledReason: String? {
        if options.trimmedTerm.isEmpty {
            return String(localized: "Enter the value to search for.")
        }
        guard catalogState == .loaded else { return nil }
        if selectedTargetIds.isEmpty {
            return String(localized: "Choose at least one table to search.")
        }
        return nil
    }

    internal var canSearch: Bool {
        catalogState == .loaded && searchDisabledReason == nil
    }


    // A new search replaces one still running: the generation fences the old run's late reads.
    internal func start() {
        guard canSearch else { return }
        let chosen = targets.filter { selectedTargetIds.contains($0.id) }
        let searched = options
        runTask?.cancel()
        cancelRetries()
        searchedOptions = searched
        results = []
        selectedResultId = nil
        wasStopped = false
        totalCount = chosen.count
        completedCount = 0
        currentTarget = nil
        step = .searching
        runGeneration += 1
        let generation = runGeneration
        runTask = Task { [weak self] in
            await self?.run(chosen, options: searched, generation: generation)
        }
    }

    private func run(
        _ chosen: [DatabaseSearchTarget],
        options searched: DatabaseSearchOptions,
        generation: Int
    ) async {
        for target in chosen {
            guard !Task.isCancelled else { break }
            currentTarget = target
            let outcome: DatabaseSearchTableResult.Outcome
            do {
                outcome = try await reader.search(target, options: searched)
            } catch {
                // A stopped search aborts the statement in flight, which reports as that table failing.
                guard !Task.isCancelled else { break }
                Self.logger.warning("Search of a table failed: \(error.publicLogShape, privacy: .public)")
                outcome = .failed(error.localizedDescription)
            }
            guard !Task.isCancelled else { break }
            results.append(DatabaseSearchTableResult(target: target, outcome: outcome))
            completedCount += 1
        }
        // Edit Search may have moved on from this run while its last read was still answering.
        guard generation == runGeneration, step == .searching else { return }
        wasStopped = completedCount < totalCount
        currentTarget = nil
        step = .finished
        if selectedResultId == nil {
            selectedResultId = matchedResults.first?.id
        }
    }

    internal func stop() {
        runTask?.cancel()
        cancelRetries()
    }

    // Searches one failed table again with the options of the search that listed it, in its place in the list.
    internal func retry(_ resultId: String) {
        retry(results.filter { $0.id == resultId })
    }

    // Every table that failed, one at a time as the search itself reads them.
    internal func retryFailures() {
        retry(failedResults)
    }

    private func retry(_ candidates: [DatabaseSearchTableResult]) {
        guard step == .finished, let searched = searchedOptions else { return }
        let failed = candidates.filter { $0.failure != nil && !retryingResultIds.contains($0.id) }
        guard !failed.isEmpty else { return }
        let generation = runGeneration
        failed.forEach { retryingResultIds.insert($0.id) }
        let task = Task { [weak self] in
            for result in failed {
                guard let self, !Task.isCancelled, generation == runGeneration else { return }
                let outcome: DatabaseSearchTableResult.Outcome
                do {
                    outcome = try await reader.search(result.target, options: searched)
                } catch {
                    Self.logger.warning("Search of a table failed again: \(error.publicLogShape, privacy: .public)")
                    outcome = .failed(error.localizedDescription)
                }
                guard !Task.isCancelled, generation == runGeneration else { return }
                retryingResultIds.remove(result.id)
                retryTasks[result.id] = nil
                guard let index = results.firstIndex(where: { $0.id == result.id }) else { continue }
                results[index] = DatabaseSearchTableResult(target: result.target, outcome: outcome)
            }
        }
        failed.forEach { retryTasks[$0.id] = task }
    }

    internal func isRetrying(_ resultId: String) -> Bool {
        retryingResultIds.contains(resultId)
    }

    private func cancelRetries() {
        retryTasks.values.forEach { $0.cancel() }
        retryTasks = [:]
        retryingResultIds = []
    }


    internal var matchedResults: [DatabaseSearchTableResult] {
        results.filter { $0.match != nil }
    }

    internal var failedResults: [DatabaseSearchTableResult] {
        results.filter { $0.failure != nil }
    }

    internal var listedResults: [DatabaseSearchTableResult] {
        matchedResults + failedResults
    }

    internal var selectedMatch: DatabaseSearchTableResult? {
        guard let selectedResultId else { return nil }
        return results.first { $0.id == selectedResultId && $0.match != nil }
    }

    internal var progressFraction: Double {
        guard totalCount > 0 else { return 0 }
        return Double(completedCount) / Double(totalCount)
    }
}
