//
//  ObjectCopySession.swift
//  TablePro
//
//  The state of one copy, from the sheet opening to the result.
//
//  It holds no driver and performs no I/O of its own: the catalog reads, the
//  planner resolves and the runner writes, the same split `CompareSyncSession`
//  keeps with `CompareRunner`.
//
//  There are two steps rather than one because the issue asks for the script to
//  be shown before anything runs, and a plan cannot be built without reaching
//  both databases. Configuring is free; reviewing costs one round of reads.
//

import Combine
import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

// Which of the sidebar's three commands opened the sheet.
internal enum ObjectCopyMode: Hashable, Sendable {
    // Copy the chosen objects into a database that already exists, anywhere.
    case copyTo
    // Copy a whole database into a new one on the same connection.
    case duplicateDatabase
}

internal enum ObjectCopyStep: Hashable {
    case configuring
    case reviewing
    case copying
    case finished
}

// What the sheet offers to copy. The table transfer runs the last one: it writes rows between any two engines, into
// tables that exist.
internal enum ObjectCopyChoice: Hashable, Sendable {
    case objects(ObjectCopyContent)
    case rowsIntoExistingTables
}

// Whether the destination's create-database options have arrived. A failure is kept as a failure:
// the request that follows needs the values, so "not loaded yet" and "cannot be loaded" are both
// reasons to hold Continue rather than to send an empty request.
internal enum ObjectCopyFormState: Hashable {
    case loading
    case ready
    case unsupported
    case failed(String)
}

@MainActor
internal final class ObjectCopySession: ObservableObject {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ObjectCopySession")

    // MARK: - Fixed at launch

    internal let mode: ObjectCopyMode
    internal let source: DatabaseEndpoint
    internal let sourceConnection: DatabaseConnection

    // MARK: - Choices

    // Pairs chosen for one destination's tables mean nothing for another's, so a new destination starts from the name match.
    @Published internal var target: DatabaseEndpoint? {
        didSet {
            if oldValue?.scope != target?.scope { columnMappings = [:] }
        }
    }
    @Published internal var newDatabaseName = ""
    @Published internal var newDatabaseValues: [String: String] = [:]
    @Published internal var createDatabaseForm: CreateDatabaseFormSpec?
    @Published internal var createDatabaseFormState: ObjectCopyFormState = .loading
    @Published internal var content: ObjectCopyContent = .structureAndData
    @Published internal private(set) var copiesRowsOnly: Bool
    @Published internal var existingPolicy: ObjectCopyExistingPolicy = .skip
    @Published internal var emptiesExistingTables = false
    // Source column to target column per table the copy adds rows to, set from the review step.
    @Published internal private(set) var columnMappings: [String: [String: String]] = [:]
    @Published internal var mappingStepId: String?
    @Published internal var errorHandling: ImportErrorHandling = .stopAndRollback
    @Published internal var searchText = ""
    // A `WHERE` and a row limit per table, keyed by the selection's own id so two overloads or two
    // same-named triggers cannot share one. Absent means every row, which is what a copy did
    // before this existed.
    @Published internal var rowScopes: [String: PluginExportRowScope] = [:]
    // The table whose filter popover is open, if any. Held here rather than in the row, because a
    // row is rebuilt whenever the search text changes and a popover anchored to `@State` inside
    // one closes as soon as the list diffs under a keystroke.
    @Published internal var rowFilterObjectId: String?

    // MARK: - Catalog

    @Published internal var availableObjects: [ObjectCopySelection] = []
    @Published internal var selectedObjectIds: Set<String> = []
    @Published internal var isLoadingObjects = true
    @Published internal var catalogError: String?

    // MARK: - Run

    @Published internal var step: ObjectCopyStep = .configuring
    @Published internal var plan: ObjectCopyPlan?
    @Published internal var progress: Progress?
    @Published internal var copiedRows = 0
    @Published internal var currentObject = ""
    @Published internal var result: ObjectCopyRunResult?
    @Published internal var errorMessage: String?
    internal var runTask: Task<Void, Never>?

    internal init(
        mode: ObjectCopyMode,
        source: DatabaseEndpoint,
        sourceConnection: DatabaseConnection,
        preselection: ObjectCopyPreselection
    ) {
        self.mode = mode
        self.source = source
        self.sourceConnection = sourceConnection
        self.preselection = preselection
        let speaksSQL = mode == .duplicateDatabase || ObjectCopyEligibility.supportsCopying(
            editorLanguage: PluginManager.shared.editorLanguage(for: source.databaseType)
        )
        copiesObjects = speaksSQL
        copiesRowsOnly = !speaksSQL
        if mode == .duplicateDatabase {
            self.newDatabaseName = Self.suggestedCopyName(for: source.databaseLabel)
        }
    }

    private let preselection: ObjectCopyPreselection
    // Whether the source speaks the SQL a copy of objects writes.
    internal let copiesObjects: Bool

    // MARK: - Naming

    // The Finder's own convention for a duplicate, which is what a user expects to see prefilled.
    internal static func suggestedCopyName(for name: String) -> String {
        guard !name.isEmpty else { return "" }
        return "\(name)_copy"
    }

    // MARK: - Derived

    internal var title: String {
        switch mode {
        case .copyTo: return String(localized: "Copy To")
        case .duplicateDatabase: return String(localized: "Duplicate Database")
        }
    }

    internal var choices: [ObjectCopyChoice] {
        let objects = copiesObjects ? ObjectCopyContent.allCases.map { ObjectCopyChoice.objects($0) } : []
        return mode == .copyTo ? objects + [.rowsIntoExistingTables] : objects
    }

    internal var choice: ObjectCopyChoice {
        get { copiesRowsOnly ? .rowsIntoExistingTables : .objects(content) }
        set {
            guard choices.contains(newValue) else { return }
            errorMessage = nil
            switch newValue {
            case .objects(let content):
                copiesRowsOnly = false
                self.content = content
            case .rowsIntoExistingTables:
                copiesRowsOnly = true
            }
        }
    }

    internal var selectedObjects: [ObjectCopySelection] {
        availableObjects.filter { selectedObjectIds.contains($0.id) }
    }

    internal var filteredObjects: [ObjectCopySelection] {
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !query.isEmpty else { return availableObjects }
        return availableObjects.filter { $0.name.lowercased().contains(query) }
    }

    internal var isBusy: Bool {
        step == .copying
    }

    // The two list buttons act on what the search is showing, so they are offered only while
    // there is something in that view left to tick or untick.
    internal var canSelectAllFiltered: Bool {
        filteredObjects.contains { !selectedObjectIds.contains($0.id) }
    }

    internal var canDeselectAllFiltered: Bool {
        filteredObjects.contains { selectedObjectIds.contains($0.id) }
    }

    // Counted against every object the source has, not against the filter, because the copy
    // carries the whole selection and a search hides how much of it is out of view.
    internal var selectionSummary: String {
        String(
            format: String(localized: "%1$@ of %2$@ selected"),
            selectedObjectIds.count.formatted(.number.grouping(.automatic)),
            availableObjects.count.formatted(.number.grouping(.automatic))
        )
    }

    // Why Copy is unavailable, or nil when it is. Spelled as a reason rather than a bool so the
    // sheet can say what is missing instead of leaving a dead button.
    internal var reviewDisabledReason: String? {
        if selectedObjectIds.isEmpty {
            return String(localized: "Choose at least one object to copy.")
        }
        if let object = rejectedFilterObject {
            return String(
                format: String(localized: "The filter on %@ is not one expression. Remove the semicolon."),
                object.displayName
            )
        }
        switch mode {
        case .copyTo:
            guard let target else { return String(localized: "Choose where to copy to.") }
            if let reason = ObjectCopyEligibility.targetRefusal(target) { return reason }
            if let reason = ObjectCopyEligibility.sameObjectRefusal(source: source, target: target) {
                return reason
            }
            if let reason = engineRefusal(to: target) { return reason }
        case .duplicateDatabase:
            let trimmed = newDatabaseName.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { return String(localized: "Name the new database.") }
            if trimmed.caseInsensitiveCompare(source.database) == .orderedSame {
                return String(localized: "Choose a name the source does not already have.")
            }
            switch createDatabaseFormState {
            case .loading:
                return String(localized: "Reading this connection's database options…")
            case .unsupported:
                return String(
                    format: String(localized: "%@ cannot create a database."), source.databaseType.rawValue
                )
            case .failed(let message):
                return message
            case .ready:
                break
            }
        }
        return nil
    }

    internal var request: ObjectCopyRequest? {
        guard reviewDisabledReason == nil else { return nil }
        let destination: ObjectCopyDestination
        switch mode {
        case .copyTo:
            guard let target else { return nil }
            destination = .existing(target)
        case .duplicateDatabase:
            // A field the form is hiding holds a stale answer rather than a chosen one, so it
            // never reaches `CREATE DATABASE`.
            let values = createDatabaseForm.map {
                CreateDatabaseFormRules.submissionValues(from: newDatabaseValues, spec: $0)
            } ?? newDatabaseValues
            destination = .newDatabase(
                base: source,
                name: newDatabaseName.trimmingCharacters(in: .whitespacesAndNewlines),
                values: values
            )
        }
        return ObjectCopyRequest(
            source: source,
            destination: destination,
            objects: selectedObjects,
            content: content,
            existingPolicy: existingPolicy,
            errorHandling: errorHandling,
            wrapEachTableInTransaction: true,
            rowScopes: activeRowScopes,
            columnMappings: activeColumnMappings,
            emptiesExistingTables: addsRows && emptiesExistingTables
        )
    }

    // MARK: - Column mappings

    private var addsRows: Bool {
        existingPolicy == .appendData && content.includesData
    }

    private var activeColumnMappings: [String: [String: String]] {
        guard addsRows else { return [:] }
        let selected = Set(selectedObjects.filter(\.kind.carriesRows).map(\.id))
        return columnMappings.filter { selected.contains($0.key) }
    }

    // The plan's columns, query and script all follow the mapping, so a change reads both databases again.
    internal func setColumnMapping(_ mapping: [String: String]?, for selection: ObjectCopySelection) {
        mappingStepId = nil
        guard columnMappings[selection.id] != mapping else { return }
        columnMappings[selection.id] = mapping
        review()
    }

    private static func rememberMappings(of plan: ObjectCopyPlan) {
        for step in plan.dataSteps {
            guard let choices = step.columnChoices, choices.isMappedByHand else { continue }
            ColumnMapping.remember(
                fields: choices.sourceColumns,
                columns: choices.targetColumns,
                columnMapping: choices.mapping,
                in: TableScope(table: step.targetTable, in: plan.request.target.scope)
            )
        }
    }

    // MARK: - Row filters

    // A filter narrows the rows a table contributes, so it means nothing for an object that has
    // none and nothing for a copy that is not carrying rows.
    internal func allowsRowFilter(for object: ObjectCopySelection) -> Bool {
        object.kind.carriesRows && content.includesData
    }

    internal func rowScope(for object: ObjectCopySelection) -> PluginExportRowScope {
        rowScopes[object.id] ?? .unrestricted
    }

    // Kept when refused too: `isUnrestricted` says yes to a filter the sanitizer threw out, which `rejectedFilterObject` must see.
    internal func setRowScope(_ scope: PluginExportRowScope, for object: ObjectCopySelection) {
        guard isNarrowing(scope) else {
            rowScopes.removeValue(forKey: object.id)
            return
        }
        rowScopes[object.id] = scope
    }

    // Whether this table's rows are narrowed, or an attempt at narrowing them is outstanding.
    // What the funnel is drawn from, so a refused filter is still findable.
    internal func hasRowFilter(for object: ObjectCopySelection) -> Bool {
        isNarrowing(rowScope(for: object))
    }

    private func isNarrowing(_ scope: PluginExportRowScope) -> Bool {
        !scope.isUnrestricted || scope.hasRejectedFilter
    }

    // Only the filters that belong to an object still selected, and only while rows are being
    // copied. A filter left behind by a deselected table would otherwise reach the planner, which
    // keys them by id and would silently narrow a different copy if that table were ticked again.
    private var activeRowScopes: [String: PluginExportRowScope] {
        guard content.includesData else { return [:] }
        var active: [String: PluginExportRowScope] = [:]
        for object in selectedObjects where object.kind.carriesRows {
            guard let scope = rowScopes[object.id], !scope.isUnrestricted else { continue }
            active[object.id] = scope
        }
        return active
    }

    // A refused filter holds a second statement, so the copy must not run. Only while rows are copied,
    // or Continue would be stuck over a filter nothing reads.
    internal var rejectedFilterObject: ObjectCopySelection? {
        guard content.includesData else { return nil }
        return selectedObjects.first { rowScopes[$0.id]?.hasRejectedFilter == true }
    }

    // MARK: - Catalog

    internal func loadObjects(catalog: ObjectCopyCatalog = ObjectCopyCatalog()) async {
        guard copiesObjects else { return }
        isLoadingObjects = true
        catalogError = nil
        defer { isLoadingObjects = false }
        do {
            let found = try await catalog.objects(in: source, connection: sourceConnection)
            availableObjects = found.sorted { lhs, rhs in
                guard lhs.kind == rhs.kind else { return lhs.kind.rawValue < rhs.kind.rawValue }
                return lhs.name.localizedStandardCompare(rhs.name) == .orderedAscending
            }
            applyPreselection()
        } catch {
            catalogError = error.localizedDescription
            availableObjects = []
        }
    }

    // Matched on kind and name, never falling back to the whole catalog, so Replace acts only on what the user chose.
    private func applyPreselection() {
        switch preselection {
        case .wholeScope:
            selectedObjectIds = Set(availableObjects.map(\.id))
        case .objects(let objects):
            let byKind = Dictionary(grouping: availableObjects, by: \.kind)
            let indexes = byKind.mapValues { NameIndex($0) }
            selectedObjectIds = Set(objects.flatMap { indexes[$0.kind]?.matches(for: $0.name) ?? [] }.map(\.id))
        }
    }

    // The sidebar knows the kind and the name; it does not know a routine's argument list. So the
    // match uses what both sides can agree on and leaves everything else unselected. The name's own
    // bytes first, and a case-folded match only while it names one spelling: PostgreSQL holds quoted
    // `K` and `\u{212A}` (Kelvin) side by side, and both fold to `k`. Indexed once, as a sidebar can
    // hand over thousands of tables.
    private struct NameIndex {
        let exact: [String: [ObjectCopySelection]]
        let folded: [String: [ObjectCopySelection]]

        init(_ objects: [ObjectCopySelection]) {
            exact = Dictionary(grouping: objects) { CatalogName($0.name).exactKey }
            // By String, which compares by canonical form, so CAFÉ and a decomposed café are both candidates.
            folded = Dictionary(grouping: objects) { $0.name.lowercased() }
        }

        func matches(for name: String) -> [ObjectCopySelection] {
            if let found = exact[CatalogName(name).exactKey] { return found }
            let candidates = folded[name.lowercased()] ?? []
            guard Set(candidates.map { CatalogName($0.name) }).count == 1,
                  let only = candidates.first, ObjectCopyPlanner.sameFolded(only.name, name) else { return [] }
            return candidates
        }
    }

    // With the reasons, as a refusal such as two schemas claiming one target table is otherwise only on the review
    // screen this message stands in for. The first few, so the message stays readable.
    nonisolated internal static func emptyPlanMessage(skipped: [ObjectCopySkip]) -> String {
        let lead = String(localized: "Nothing is left to copy once the target is taken into account.")
        let reasons = skipped.prefix(5).map(\.listed)
        return ([lead] + reasons).joined(separator: "\n")
    }

    // The catalog read is the only caller in the app, and it is the one thing a test cannot drive
    // without a live connection.
    internal func applyPreselectionForTesting() {
        applyPreselection()
    }

    // MySQL's createDatabase needs a character set, and a nil spec is how a driver says it can't create one at all.
    internal func loadCreateDatabaseForm(catalog: ObjectCopyCatalog = ObjectCopyCatalog()) async {
        guard mode == .duplicateDatabase, createDatabaseFormState == .loading else { return }
        do {
            guard let spec = try await catalog.createDatabaseForm(for: source, connection: sourceConnection)
            else {
                createDatabaseFormState = .unsupported
                return
            }
            createDatabaseForm = spec
            newDatabaseValues = CreateDatabaseFormRules.initialValues(for: spec)
            createDatabaseFormState = .ready
        } catch {
            createDatabaseFormState = .failed(error.localizedDescription)
        }
    }

    internal func toggle(_ selection: ObjectCopySelection) {
        setSelected(selection, !selectedObjectIds.contains(selection.id))
    }

    // What a checkbox writes. Stating the value rather than inverting the stored one is what keeps
    // a repeated write of the value already held from changing anything.
    internal func setSelected(_ selection: ObjectCopySelection, _ isSelected: Bool) {
        guard isSelected else {
            selectedObjectIds.remove(selection.id)
            return
        }
        selectedObjectIds.insert(selection.id)
    }

    // Adds what is on screen rather than replacing the whole selection, so a search that is hiding
    // already-ticked objects cannot silently untick them. None subtracts only the visible ones for
    // the same reason.
    internal func selectAll() {
        selectedObjectIds.formUnion(Set(filteredObjects.map(\.id)))
    }

    internal func selectNone() {
        selectedObjectIds.subtract(Set(filteredObjects.map(\.id)))
    }

    private func engineRefusal(to target: DatabaseEndpoint) -> String? {
        ObjectCopyEligibility.engineRefusal(
            from: source.databaseType,
            to: target.databaseType,
            sourceLanguage: PluginManager.shared.editorLanguage(for: source.databaseType),
            targetLanguage: PluginManager.shared.editorLanguage(for: target.databaseType),
            sourceSession: SQLLexicalResolver.sessionState(for: source.connectionId),
            targetSession: SQLLexicalResolver.sessionState(for: target.connectionId)
        )
    }

    // The transfer writes between any two engines, so a pair the object copy refuses is pointed at it.
    internal var suggestsRowsOnly: Bool {
        guard mode == .copyTo, !copiesRowsOnly, let target,
              ObjectCopyEligibility.targetRefusal(target) == nil,
              ObjectCopyEligibility.sameObjectRefusal(source: source, target: target) == nil else { return false }
        return engineRefusal(to: target) != nil
    }

    // Nil until rows only is chosen. The tables ticked for the object copy stay ticked, and before its list has loaded,
    // or for an engine it cannot list, the ones the sheet was opened on do.
    internal var tableTransfer: TableTransferInput? {
        guard copiesRowsOnly else { return nil }
        var seed = selectedObjects
        if availableObjects.isEmpty, case .objects(let objects) = preselection { seed = objects }
        return TableTransferInput(seed: seed.filter(\.kind.carriesRows), target: target)
    }

    // MARK: - Review

    // The step moves before the reads start, not after they finish. Leaving the sheet on its
    // configuring step while this ran let the user change the target and press Continue again,
    // and the plan that eventually arrived was the one built for the settings they had moved off.
    internal func review(planner: ObjectCopyPlanner = ObjectCopyPlanner()) {
        guard let request else { return }
        errorMessage = nil
        plan = nil
        runTask?.cancel()
        step = .reviewing
        runTask = Task { [weak self] in
            guard let self else { return }
            do {
                let built = try await planner.plan(request)
                guard !Task.isCancelled else { return }
                guard !built.isEmpty || built.awaitsColumnPairing else {
                    self.errorMessage = Self.emptyPlanMessage(skipped: built.skipped)
                    self.step = .configuring
                    return
                }
                self.plan = built
            } catch is CancellationError {
                return
            } catch {
                self.errorMessage = error.localizedDescription
                self.step = .configuring
            }
        }
    }

    // A copy that stopped part way has already created or replaced the objects before that point,
    // so every way out of a run reports the destination's catalog as changed.
    private static func announceCatalogChange(for destination: ObjectCopyDestination) {
        let scope = destination.endpoint.scope
        let change = destination.createsDatabase
            ? CatalogChange(connectionId: scope.connectionId, kinds: .everything)
            : CatalogChange(connectionId: scope.connectionId, database: scope.database, kinds: [.objects, .schemas])
        CatalogChangeService.post(.changed(change))
    }

    internal func backToConfiguring() {
        runTask?.cancel()
        runTask = nil
        plan = nil
        errorMessage = nil
        step = .configuring
    }

    // MARK: - Run

    internal func start(runner: ObjectCopyRunner = ObjectCopyRunner()) {
        guard let plan, !plan.isEmpty else { return }
        errorMessage = nil
        copiedRows = 0
        currentObject = ""
        let runProgress = Progress(totalUnitCount: Int64(max(plan.estimatedRowTotal, 0)))
        runProgress.isCancellable = true
        progress = runProgress
        step = .copying

        Self.rememberMappings(of: plan)
        let reporter = ObjectCopyProgress(progress: runProgress)
        let target = plan.request.target
        let workId = RunningWorkRegistry.shared.begin(
            .objectCopy,
            subject: target.databaseLabel.isEmpty ? target.connectionName : target.databaseLabel,
            connectionName: sourceConnection.name,
            connectionIds: [source.connectionId, target.connectionId]
        ) { [weak self] in
            self?.cancel()
        }
        runTask = Task { [weak self] in
            defer { RunningWorkRegistry.shared.end(workId) }
            guard let self else { return }
            let started = ContinuousClock.Instant.now
            do {
                let outcome = try await runner.run(plan, progress: reporter)
                self.result = outcome
                self.step = .finished
                self.report(outcome, plan: plan, startedAt: started)
            } catch is CancellationError {
                self.step = .reviewing
            } catch {
                self.errorMessage = error.localizedDescription
                self.step = .reviewing
            }
            self.progress = nil
            Self.announceCatalogChange(for: plan.request.destination)
        }

        observe(runProgress)
    }

    internal func cancel() {
        progress?.cancel()
        runTask?.cancel()
    }

    private var observations: [NSKeyValueObservation] = []

    private func observe(_ runProgress: Progress) {
        observations.forEach { $0.invalidate() }
        observations = [
            runProgress.observe(\.completedUnitCount) { [weak self] observed, _ in
                let count = Int(observed.completedUnitCount)
                Task { @MainActor [weak self] in self?.copiedRows = count }
            },
            runProgress.observe(\.localizedDescription) { [weak self] observed, _ in
                let name = observed.localizedDescription ?? ""
                Task { @MainActor [weak self] in self?.currentObject = name }
            }
        ]
    }

    deinit {
        observations.forEach { $0.invalidate() }
    }

    private func report(_ outcome: ObjectCopyRunResult, plan: ObjectCopyPlan, startedAt: ContinuousClock.Instant) {
        let result: OperationOutcome
        if outcome.cancelled {
            result = .cancelled
        } else if let failure = outcome.firstError {
            result = .failed(reason: failure)
        } else {
            // Rows only. `statementCount` reads out as "Ran N statements", and a copy's object
            // count is not a statement count: one table can be a DROP, a CREATE and a thousand
            // INSERTs.
            result = .succeeded(OperationSummary(rowsAffected: outcome.rowsCopied))
        }
        OperationCompletionReporter.shared.report(OperationCompletion(
            kind: .objectCopy,
            owner: .connection(plan.request.target.connectionId),
            connectionId: plan.request.target.connectionId,
            connectionName: plan.request.target.connectionName,
            databaseName: plan.request.target.database,
            elapsed: startedAt.duration(to: .now),
            outcome: result
        ))
    }
}
