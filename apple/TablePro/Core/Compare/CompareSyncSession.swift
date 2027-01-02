//
//  CompareSyncSession.swift
//  TablePro
//
//  The state of one comparison. It holds no driver and performs no I/O: that is
//  `CompareRunner`'s job, the way `QueryExecutionCoordinator` holds a query tab's
//  state and `QueryExecutor` does the talking.
//
//  There are no steps. The window shows the setup, the results and the script at
//  once, and an action is available when its preconditions hold, so re-running a
//  comparison is one click rather than walking backwards through a wizard.
//

import Combine
import Foundation
import os

internal enum CompareSyncActivity: Equatable {
    case idle
    case connecting
    case comparing
    case buildingScript
    case applying
}

internal enum CompareSyncLastAction: Equatable {
    case none
    case compared(Date, differences: Int)
    case applied(Date, target: String, statements: Int)
}

internal enum CompareDetailPane: String, CaseIterable, Hashable {
    case definitions
    case rows
    case script

    internal var title: String {
        switch self {
        case .definitions: return String(localized: "Definitions")
        case .rows: return String(localized: "Rows")
        case .script: return String(localized: "Script")
        }
    }
}

@MainActor
internal final class CompareSyncSession: ObservableObject {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "CompareSyncSession")

    // MARK: - Setup

    @Published internal var mode: CompareSyncMode = .structure
    @Published internal var source: DatabaseEndpoint?
    @Published internal var target: DatabaseEndpoint?
    @Published internal var structureOptions = StructureCompareOptions.default
    @Published internal var dataOptions = DataCompareOptions.default
    @Published internal var executionSettings = CompareSyncExecutionSettings()
    @Published internal var includedKinds: Set<CompareObjectKind> = [.table]

    // MARK: - Results

    @Published internal var report: CompareReport?
    @Published internal var dataPlans: [DataComparePlan] = []

    /// True once the table list has been read for this pair, which an empty `dataPlans` cannot say
    /// on its own. Without it "not read yet" and "these two share no table" are the same state, and
    /// the pane claims the second whenever the first is true.
    @Published internal var hasLoadedDataPlans = false

    /// Tables that were listed on one side and whose metadata could not be read. An empty plan list
    /// with unreadable tables behind it is not "these two share no table", and saying so sent the
    /// reader looking for a naming difference that was not there.
    @Published internal var unreadableTableCount = 0
    @Published internal var actions: [String: TableSyncAction] = [:]
    @Published internal var statements: [SyncStatement] = []
    @Published internal var runResult: CompareSyncRunResult?
    @Published internal var sourceSnapshots: [String: TableStructureSnapshot] = [:]
    @Published internal var targetSnapshots: [String: TableStructureSnapshot] = [:]

    // MARK: - Presentation

    @Published internal var selectedObjectId: String?
    @Published internal var selectedPlanId: String?
    @Published internal var detailPane: CompareDetailPane = .definitions
    @Published internal var searchText = ""
    @Published internal var showsIdentical = false
    @Published internal var grouping: CompareGrouping = .byDifference

    // MARK: - Activity

    @Published internal var activity: CompareSyncActivity = .idle
    internal let workId = UUID()
    @Published internal var errorMessage: String? {
        didSet {
            guard errorMessage != nil else { return }
            failedWork = CompareFailedWork(activity)
        }
    }

    // Read from the activity when the error is set, because the activity is idle again by the time it is shown.
    internal private(set) var failedWork: CompareFailedWork = .comparison
    @Published internal var notice: CompareNotice?
    @Published internal var lastAction: CompareSyncLastAction = .none
    @Published internal var progress: Progress?
    @Published internal var hasWrittenToTarget = false

    /// True once a script has run against the target, until the next comparison.
    @Published internal var isStaleAfterApply = false
    internal var runTask: Task<Void, Never>?
    @Published internal var pendingSelection: Set<String> = []
    @Published internal var pendingTableScopes: [String: DataTableScope] = [:]
    @Published internal var pendingLegacyExcludedColumns: Set<String> = []

    /// Which setup the answers on screen belong to.
    ///
    /// `Task.cancel()` is cooperative, so work that has already reached a driver finishes whatever
    /// the window does next, and the setup it was started for can be gone by the time it has an
    /// answer. Publishing that answer puts one pair's plans, snapshots or statements behind another
    /// pair's Compare and Apply, which is the same trap `ConnectionAttemptRegistry` exists for on
    /// the connection side. Every async publisher captures this and drops its result if it moved.
    @Published private(set) var setupGeneration = 0

    /// Which set of choices the script on screen was built from.
    ///
    /// `setupGeneration` cannot answer this. Including an object, changing a key column, excluding
    /// a row or flipping a write policy all invalidate the script without changing the setup, and
    /// those controls stay live while a build is in flight. A build that finished after one of them
    /// would republish statements for an object the user had just excluded, and Apply would then
    /// open on them, because an ordinary INSERT or ALTER is not a hazard `runRefusalReason` catches.
    @Published private(set) var scriptRevision = 0

    /// Which question the answers on screen were computed for.
    ///
    /// A comparison invalidates the script it just made stale, so a run that fenced its own report
    /// on `scriptRevision` could never publish one: it had already advanced the revision itself.
    /// Ticking a table or excluding a row is the other half of the same distinction. It changes
    /// which statements come out of an answer that still stands, so it invalidates the script and
    /// must not throw away a comparison that has been streaming rows for minutes.
    @Published private(set) var answerRevision = 0

    /// A setup problem, which outlives the comparison it interrupted. `errorMessage` is cleared by
    /// the next reset, and a reset is exactly what changing the setup does, so a message about the
    /// setup itself cannot live there: loading a profile whose connection is gone reported the
    /// failure and had it wiped by the option change the same load caused.
    @Published internal var setupErrorMessage: String?

    /// The two things the setup needs from outside the session: where a saved comparison lives, and
    /// which connections a stored scope can resolve against. Injected rather than reached for, so
    /// the restore rules can be exercised without writing to the user's own defaults.
    internal let profileStorage: CompareSyncProfileStorage
    internal let connectionsProvider: @MainActor () -> [DatabaseConnection]

    internal init(
        profileStorage: CompareSyncProfileStorage = .shared,
        connectionsProvider: @escaping @MainActor () -> [DatabaseConnection] = {
            ConnectionStorage.shared.loadConnections()
        }
    ) {
        self.profileStorage = profileStorage
        self.connectionsProvider = connectionsProvider
    }

    internal func reportScriptFailure(_ error: any Error) {
        errorMessage = error.localizedDescription
        switch error as? CompareSyncError {
        case .rowsChangedSinceComparison, .objectsChangedSinceComparison: failedWork = .outdatedScript
        default: return
        }
    }

    // MARK: - Direction

    internal var directionSentence: String? {
        guard let source, let target else { return nil }
        return String(
            format: String(localized: "Compare %@ and write changes to %@."),
            source.qualifiedDescription, target.qualifiedDescription
        )
    }

    internal var canSwap: Bool {
        source != nil || target != nil
    }

    internal func swapEndpoints() {
        guard canChangeSetup else { return }
        let previousSource = source
        source = target
        target = previousSource
        resetComparison()
    }

    /// The setup message says an endpoint could not be resolved, so choosing one clears it.
    internal func clearSetupErrorIfResolved() {
        guard source != nil, target != nil else { return }
        setupErrorMessage = nil
    }

    // The side a restored setup could not resolve, source first as the toolbar lists them.
    internal var missingEndpointSide: DatabaseEndpointSide? {
        if source == nil { return .source }
        return target == nil ? .target : nil
    }

    internal var canCompare: Bool {
        compareDisabledReason == nil
    }

    internal var canGenerateStructureScript: Bool {
        guard mode == .structure, let source, let target else { return false }
        return CompareSyncEngineFamily.canGenerateStructureScript(
            from: source.databaseType,
            to: target.databaseType,
            sourceSession: SQLLexicalResolver.sessionState(for: source.connectionId),
            targetSession: SQLLexicalResolver.sessionState(for: target.connectionId)
        )
    }

    internal var crossEngineNotice: String? {
        guard let source, let target else { return nil }
        if mode == .structure, !canGenerateStructureScript {
            return CompareSyncEngineFamily.structureScriptRefusal(
                from: source.databaseType,
                to: target.databaseType,
                sourceSession: SQLLexicalResolver.sessionState(for: source.connectionId),
                targetSession: SQLLexicalResolver.sessionState(for: target.connectionId)
            )
        }
        return CompareSyncEngineFamily.crossEngineDataWarning(from: source.databaseType, to: target.databaseType)
    }

    internal var engineNotice: CompareNotice? {
        guard let detail = crossEngineNotice else { return nil }
        let title = mode == .structure && !canGenerateStructureScript
            ? String(localized: "No Script for This Pair")
            : String(localized: "Review the Script Before Applying")
        return CompareNotice(severity: .warning, title: title, detail: detail)
    }

    // MARK: - Banner

    internal var bannerText: String {
        switch activity {
        case .applying:
            return String(format: String(localized: "Applying to %@…"), target?.qualifiedDescription ?? "")
        case .comparing, .connecting, .buildingScript:
            return comparingOnlyText
        case .idle:
            return idleBannerText
        }
    }

    /// A write that already happened stays true whatever is compared next, so once one has, the
    /// strip stops promising that nothing was written.
    private var comparingOnlyText: String {
        hasWrittenToTarget
            ? String(localized: "Comparing only. Changes applied earlier stay in the target.")
            : String(localized: "Comparing only. Nothing has been written.")
    }

    private var idleBannerText: String {
        switch lastAction {
        case .none:
            return comparingOnlyText
        case .compared(let date, let differences):
            /// The count is not the first argument, so a plural variation on the format string
            /// cannot key on it; the singular is chosen here instead.
            let time = Self.timeFormatter.string(from: date)
            if hasWrittenToTarget {
                guard differences != 1 else {
                    return String(format: String(localized: "Compared %@. 1 difference."), time)
                }
                return String.localizedStringWithFormat(String(localized: "Compared %@. %d differences."), time, differences)
            }
            guard differences != 1 else {
                return String(
                    format: String(localized: "Compared %@. 1 difference. Nothing has been written."), time
                )
            }
            return String(
                format: String(localized: "Compared %@. %d differences. Nothing has been written."),
                time, differences
            )
        case .applied(let date, let name, let statements):
            let time = Self.timeFormatter.string(from: date)
            guard statements != 1 else {
                return String(format: String(localized: "Applied to %@ at %@. 1 statement."), name, time)
            }
            return String.localizedStringWithFormat(
                String(localized: "Applied to %@ at %@. %d statements."), name, time, statements
            )
        }
    }

    // MARK: - Selection

    internal func action(for result: CompareObjectResult) -> TableSyncAction {
        actions[result.id] ?? .skip
    }

    internal func isIncluded(_ result: CompareObjectResult) -> Bool {
        action(for: result) != .skip
    }

    internal func setAction(_ action: TableSyncAction, for result: CompareObjectResult) {
        guard canChangeSetup else { return }
        actions[result.id] = action
        invalidateScript()
    }

    internal func setIncluded(_ included: Bool, for result: CompareObjectResult) {
        setAction(included ? result.suggestedAction : .skip, for: result)
    }

    internal func setIncluded(_ included: Bool, forIds ids: [String]) {
        guard canChangeSetup, let report else { return }
        let byId = Dictionary(report.comparable.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        for id in ids {
            guard let result = byId[id] else { continue }
            actions[result.id] = included ? result.suggestedAction : .skip
        }
        invalidateScript()
    }

    /// In data mode this counts the tables that would put a statement in the script, not the tables
    /// that differ. A table whose only differences are deletes, with Delete switched off, used to
    /// count as included and send Generate Script to "Nothing is selected to apply."
    internal var selectedObjectCount: Int {
        switch mode {
        case .structure:
            return actions.values.filter { $0 != .skip }.count
        case .data:
            return dataPlans.filter {
                $0.isEnabled && $0.isComparable && $0.scriptableRowCount(options: dataOptions) > 0
            }.count
        }
    }

    internal var canBuildScript: Bool {
        scriptDisabledReason == nil
    }

    internal var canApply: Bool {
        applyDisabledReason == nil
    }

    // MARK: - Why an action is unavailable

    /// The HIG asks an app to "show people when a command can't be carried out and help people
    /// understand why", and to give a disabled control a tooltip naming the unmet precondition
    /// rather than repeating its own name.
    internal var compareDisabledReason: String? {
        if isBusy { return String(localized: "A comparison is already running.") }
        guard let source else { return String(localized: "Choose a source to compare from.") }
        guard let target else { return String(localized: "Choose a target to compare against.") }
        if let refusal = targetWriteRefusal { return refusal }
        guard source.id != target.id else {
            return String(localized: "The source and the target are the same database.")
        }
        return nil
    }

    internal var scriptDisabledReason: String? {
        if isBusy { return String(localized: "A comparison is already running.") }
        if isStaleAfterApply {
            return String(localized: "The script already ran. Compare again to see where the target stands.")
        }
        if report == nil, dataPlans.isEmpty {
            return String(localized: "Compare the two databases first.")
        }
        if mode == .structure, !canGenerateStructureScript {
            return crossEngineNotice ?? String(localized: "These two engines cannot share a script.")
        }
        if mode == .data, let blocker = dataScriptBlocker {
            return blocker
        }
        guard selectedObjectCount > 0 else {
            return mode == .structure
                ? String(localized: "Include at least one object to generate a script for it.")
                : String(localized: "Include at least one table to generate a script for it.")
        }
        return nil
    }

    /// Apply is available whenever there is a comparison to apply, and it builds its own script
    /// when none has been built.
    ///
    /// An unallowed hazard is deliberately not a reason. The allowance for one lives inside the
    /// Apply sheet, and the sheet's own Apply button still refuses to run while one is outstanding.
    internal var applyDisabledReason: String? {
        if isBusy { return String(localized: "A run is already in progress.") }
        if isStaleAfterApply {
            return String(localized: "The script already ran. Compare again to see where the target stands.")
        }
        guard target != nil else { return String(localized: "Choose a target to write to.") }
        if let refusal = targetWriteRefusal { return refusal }
        guard statements.isEmpty else { return nil }
        return scriptDisabledReason
    }

    /// What the Apply sheet's own button answers to, and what the run itself refuses on. A
    /// statement carrying an unallowed hazard stops the run rather than being dropped from it: the
    /// count the user is about to run has to be the count they saw.
    internal var runRefusalReason: String? {
        if let reason = applyDisabledReason { return reason }
        if statements.isEmpty { return String(localized: "There is no script to run.") }
        guard unacknowledgedHazardCount == 0 else {
            guard unacknowledgedHazardCount != 1 else {
                return String(localized: "1 statement would destroy data and is not allowed yet.")
            }
            return String.localizedStringWithFormat(
                String(localized: "%d statements would destroy data and are not allowed yet."),
                unacknowledgedHazardCount
            )
        }
        guard runnableStatementCount > 0 else { return String(localized: "No statement is allowed to run.") }
        return nil
    }

    internal var unacknowledgedHazardCount: Int {
        statements.filter { $0.isRefusedByDefault && !executionSettings.canRun($0) }.count
    }

    internal var runnableStatementCount: Int {
        statements.filter { executionSettings.canRun($0) }.count
    }

    /// The script Save and Copy hand over, written for the target's own client: an Oracle unit ends on a `/` line,
    /// a MySQL routine sits in a `DELIMITER` block and a SQL Server statement in a batch of its own.
    internal var scriptText: String {
        script(of: statements)
    }

    internal var runnableScriptText: String {
        script(of: statements.filter { executionSettings.canRun($0) })
    }

    private func script(of statements: [SyncStatement]) -> String {
        guard let target else { return "" }
        let grammar = SQLLexicalResolver.executionGrammar(for: target.databaseType, connectionId: target.connectionId)
        return SQLScriptText(databaseType: target.databaseType, grammar: grammar).script(statements.map(\.sql))
    }

    // MARK: - Results view

    internal var visibleResults: [CompareObjectResult] {
        guard let report else { return [] }
        var results = report.comparable.filter { includedKinds.contains($0.identity.kind) }
        if !showsIdentical {
            results = results.filter { $0.status != .identical }
        }
        let query = searchText.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return results }
        return results.filter { $0.identity.displayName.localizedCaseInsensitiveContains(query) }
    }

    internal var selectedResult: CompareObjectResult? {
        guard let selectedObjectId else { return nil }
        return report?.results.first { $0.id == selectedObjectId }
    }

    internal var selectedPlan: DataComparePlan? {
        guard let selectedPlanId else { return nil }
        return dataPlans.first { $0.id == selectedPlanId }
    }

    /// What the window's bottom status bar reads. Nothing compared means no counts: four zeros over
    /// a list of tables nobody has read claimed the databases matched.
    internal var statusCounts: [CompareStatusCount] {
        switch mode {
        case .structure:
            guard let report else { return [] }
            return [
                CompareStatusCount(status: .onlyInSource, count: report.count(of: .onlyInSource)),
                CompareStatusCount(status: .differs, count: report.count(of: .differs)),
                CompareStatusCount(status: .onlyInTarget, count: report.count(of: .onlyInTarget)),
                CompareStatusCount(status: .identical, count: report.count(of: .identical))
            ]
        case .data:
            let compared = dataPlans.compactMap { $0.summary }
            guard !compared.isEmpty else { return [] }
            return [
                CompareStatusCount(status: .onlyInSource, count: compared.reduce(0) { $0 + $1.insertCount }),
                CompareStatusCount(status: .differs, count: compared.reduce(0) { $0 + $1.updateCount }),
                CompareStatusCount(status: .onlyInTarget, count: compared.reduce(0) { $0 + $1.deleteCount }),
                CompareStatusCount(status: .identical, count: compared.reduce(0) { $0 + $1.identicalCount })
            ]
        }
    }

    internal var includedCount: Int {
        selectedObjectCount
    }

    internal var truncatedPlanNames: [String] {
        dataPlans.filter { $0.summary?.truncatedEntries == true }.map { $0.id }
    }

    internal var dataDifferenceTotal: Int {
        dataPlans.compactMap { $0.summary?.differenceCount }.reduce(0, +)
    }

    // MARK: - Lifecycle

    /// `lastAction` is what the banner reads, so it is part of the result and is cleared with it.
    /// `hasWrittenToTarget` deliberately survives, because a write already happened and no later
    /// comparison makes that untrue.
    ///
    /// A pair that has not changed keeps every table's scope, because a mode or option change asks
    /// the same tables a different question rather than naming different tables. A pair that has
    /// changed drops them along with everything else a table list still waiting to arrive was going
    /// to be given.
    internal func resetComparison(keepingTableScopes: Bool = false) {
        /// The setup the work in flight was started for is the one being replaced, so it is stopped
        /// here rather than left holding `runTask`.
        cancelRunningWork()
        let carriedScopes = keepingTableScopes ? currentTableScopes : [:]
        let carriedLegacyExclusions = keepingTableScopes ? pendingLegacyExcludedColumns : []
        pendingSelection = []
        pendingTableScopes = carriedScopes
        pendingLegacyExcludedColumns = carriedLegacyExclusions
        report = nil
        sourceSnapshots = [:]
        targetSnapshots = [:]
        dataPlans = []
        hasLoadedDataPlans = false
        unreadableTableCount = 0
        actions = [:]
        selectedObjectId = nil
        selectedPlanId = nil
        runResult = nil
        errorMessage = nil
        notice = nil
        lastAction = .none
        isStaleAfterApply = false
        invalidateAnswer()
        setupGeneration &+= 1
        /// Every path that resets a comparison is a path that changed the setup: an endpoint, the
        /// mode, or an option. So this is also where the setup is written down.
        rememberSetup()
    }

    /// True while the answer in hand still belongs to the setup on screen.
    internal func isCurrent(_ generation: Int) -> Bool {
        generation == setupGeneration
    }

    /// What one run was started for, captured before it can suspend. Every helper takes the
    /// caller's claim rather than reading the session again.
    internal struct RunClaim: Sendable {
        internal let setup: Int
        internal let answer: Int
        internal let script: Int
        internal let mode: CompareSyncMode
    }

    internal var currentClaim: RunClaim {
        RunClaim(setup: setupGeneration, answer: answerRevision, script: scriptRevision, mode: mode)
    }

    /// For statements, which describe one setup, one answer and one set of choices.
    internal func owns(_ claim: RunClaim) -> Bool {
        ownsAnswer(claim) && claim.script == scriptRevision
    }

    /// For a comparison's own results and for anything it reports about itself. A run advances the
    /// script revision as it publishes, so it cannot be fenced on the revision it started with.
    internal func ownsAnswer(_ claim: RunClaim) -> Bool {
        claim.setup == setupGeneration && claim.answer == answerRevision
    }

    /// The one place a table list is published, so what a saved comparison or the remembered setup
    /// asked for is applied where the list arrives rather than at the next Compare.
    internal func adoptDataPlans(_ plans: [DataComparePlan]) {
        let hadPending = !pendingSelection.isEmpty || !pendingTableScopes.isEmpty
            || !pendingLegacyExcludedColumns.isEmpty
        var adopted = plans.map(withPendingScope)
        if !pendingSelection.isEmpty {
            for index in adopted.indices {
                adopted[index].isEnabled = pendingSelection.contains(adopted[index].id)
            }
        }
        pendingSelection = []
        pendingTableScopes = [:]
        pendingLegacyExcludedColumns = []

        let previousSelection = selectedPlanId
        dataPlans = adopted
        hasLoadedDataPlans = true
        if hadPending {
            rememberSetup()
        }
        /// A rebuild keeps whatever row the user was reading, when that table is still there.
        if let previousSelection, adopted.contains(where: { $0.id == previousSelection }) {
            selectedPlanId = previousSelection
            return
        }
        selectedPlanId = adopted.first { $0.isEnabled && $0.isComparable }?.id ?? adopted.first?.id
    }

    // What was ticked while the comparison ran stays ticked. A loaded setup knows an object was ticked and not for what,
    // so it never ticks one whose script takes something away.
    internal func adoptActions(for report: CompareReport, replacing previous: CompareReport? = nil) {
        let carried = actions.filter { $0.value != .skip }
        let shown = Dictionary((previous?.comparable ?? []).map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        actions = [:]
        for result in report.comparable {
            let keeps = if let action = carried[result.id] {
                result.keepsTick(of: action, givenTo: shown[result.id])
            } else {
                pendingSelection.contains(result.id) && result.keepsTick(of: .skip, givenTo: nil)
            }
            if keeps { actions[result.id] = result.suggestedAction }
        }
        pendingSelection = []
    }

    /// A comparison streams every row of both sides, so the plans it started from can be minutes
    /// old by the time it has summaries for them, and the ticks, scopes and row exclusions stay
    /// live throughout. Only the answer belongs to the run, so only the answer is carried over, and
    /// only onto a plan still asking the question the run answered.
    internal func applyComparedSummaries(from compared: [DataComparePlan]) {
        let byId = Dictionary(compared.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        for index in dataPlans.indices {
            guard let run = byId[dataPlans[index].id],
                  run.scope == dataPlans[index].scope,
                  run.columns == dataPlans[index].columns else { continue }
            dataPlans[index].summary = run.summary
            dataPlans[index].comparisonFailure = run.comparisonFailure
            /// A capped preview does not list every difference, so an exclusion that falls outside
            /// it is kept rather than dropped: forgetting it would write the row the user refused.
            guard let summary = run.summary, !summary.truncatedEntries else { continue }
            let listed = Set(summary.entries.map(\.keyIdentity))
            dataPlans[index].excludedRowKeys = dataPlans[index].excludedRowKeys.intersection(listed)
        }
    }

    /// After a run the answer describes a target that has since changed, so it is stale rather than
    /// wrong: it stays on screen to be read, and every action that would write again is withdrawn
    /// until the user compares once more. The tables stay ticked, so that Compare is one press, and
    /// a row the user refused stays refused: it was never written, and the next comparison lists it
    /// again.
    internal func markAppliedAndStale() {
        statements = []
        actions = [:]
        isStaleAfterApply = true
    }

    internal func invalidateScript() {
        statements = []
        runResult = nil
        scriptRevision &+= 1
    }

    /// For the edits that make a computed answer wrong rather than merely restating which parts of
    /// it to apply: a new setup, a new key column, a new filter, a new set of compared columns.
    internal func invalidateAnswer() {
        answerRevision &+= 1
        invalidateScript()
    }

    /// Cancelling advances both revisions as well as asking the task to stop, because
    /// `Task.cancel()` is cooperative: a build already inside a driver call finishes and would
    /// otherwise publish over a comparison the user has stopped.
    ///
    /// It advances them without clearing what is on screen. Apply cancels the work in flight and
    /// then reads the very statements it is about to run.
    internal func cancelRunningWork() {
        progress?.cancel()
        runTask?.cancel()
        scriptRevision &+= 1
        answerRevision &+= 1
    }

    /// The user's own Stop, which reports itself here rather than waiting for the task to notice.
    internal func stopRunningWork() {
        let stopped = activity
        cancelRunningWork()
        switch stopped {
        case .idle:
            return
        case .applying:
            notice = CompareNotice(
                title: String(localized: "Sync Stopped"),
                detail: String(localized: "Statements that already ran stay applied.")
            )
        case .buildingScript:
            notice = CompareNotice(title: String(localized: "Script Generation Cancelled"))
        case .comparing, .connecting:
            notice = CompareNotice(title: String(localized: "Comparison Cancelled"))
        }
    }

    internal var isBusy: Bool {
        activity != .idle
    }

    /// A sync that is writing to its target owns the setup until it finishes. Changing an endpoint,
    /// the mode, an option or a table's scope under it used to cancel the run part way and publish
    /// its result onto the new pair.
    internal var canChangeSetup: Bool {
        activity != .applying
    }

    private static let timeFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.timeStyle = .short
        formatter.dateStyle = .none
        return formatter
    }()
}

internal enum CompareGrouping: String, CaseIterable, Hashable {
    case byDifference
    case byObjectType
    case none

    internal var title: String {
        switch self {
        case .byDifference: return String(localized: "Difference")
        case .byObjectType: return String(localized: "Object Type")
        case .none: return String(localized: "None")
        }
    }
}

/// One cell of the bottom status bar. Data mode reuses the structure vocabulary deliberately: an
/// insert is a row that exists only on the source, a delete only on the target, so the same four
/// words describe both comparisons and the bar does not change shape between modes.
internal struct CompareStatusCount: Identifiable, Hashable {
    internal let status: TableDiffStatus
    internal let count: Int

    internal var id: String { status.rawValue }
}
