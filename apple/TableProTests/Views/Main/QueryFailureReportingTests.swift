//
//  QueryFailureReportingTests.swift
//  TableProTests
//
//  A failed query has one job: say so. The 0.64.0 execution-ownership refactor released the tab's
//  claim before asking whether the claim still owned the tab, and that question is always answered
//  no once the claim is released, so every failure returned before it could report anything (#2120).
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct QueryFailureReportingTests {
    private let fixtures = CoordinatorFixtures()

    private struct DriverFailure: LocalizedError {
        let errorDescription: String? = "relation \"stu\" does not exist"
    }

    @Test("A failed query reports the database's error on the tab")
    func failureSetsTheErrorMessage() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        let claim = coordinator.tabExecution.claim(tabId)

        Self.finishFailure(on: coordinator, tabId: tabId, claim: claim)

        let tab = try? #require(tabManager.tabs.first)
        #expect(tab?.execution.errorMessage == "relation \"stu\" does not exist")
        #expect(tab?.execution.errorQuery == "select * from stu")
        #expect(tab?.execution.lastExecutedAt != nil)
    }

    @Test("A failed query keeps where its statement sits, so Show in Editor can find it")
    func failureKeepsTheStatement() throws {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        let anchor = StatementAnchor(range: NSRange(location: 0, length: 17), preview: "select * from stu")

        Self.finishFailure(
            on: coordinator, tabId: tabId, claim: coordinator.tabExecution.claim(tabId), origin: .statement(anchor)
        )

        #expect(try #require(tabManager.tabs.first?.shownError).anchor == anchor)
    }

    /// The banner is drawn at the top of the results pane, so a collapsed pane hides the only thing
    /// that says the query failed. Every success path opens it; the failure paths did not.
    @Test("A failure opens a collapsed results pane")
    func failureOpensCollapsedResults() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        tabManager.mutate(tabId: tabId) { $0.display.isResultsCollapsed = true }
        let claim = coordinator.tabExecution.claim(tabId)

        Self.finishFailure(on: coordinator, tabId: tabId, claim: claim)

        #expect(tabManager.tabs.first?.display.isResultsCollapsed == false)
        #expect(coordinator.toolbarState.isResultsCollapsed == false)
    }

    /// The toolbar's duration readout is only written on success, so a failure that left it alone
    /// showed the previous run's timing beside a red banner.
    @Test("A failure clears the duration left over from the last successful run")
    func failureClearsTheStaleDuration() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        coordinator.toolbarState.recordQueryTiming(PluginQueryTiming(total: 1.5), for: tabId)
        let claim = coordinator.tabExecution.claim(tabId)

        Self.finishFailure(on: coordinator, tabId: tabId, claim: claim)

        #expect(coordinator.toolbarState.queryTiming(forTab: tabId) == nil)
        #expect(tabManager.tabs.first?.execution.executionTime == nil)
    }

    @Test("Reporting a failure releases the tab so the next run is not blocked")
    func failureReleasesTheTab() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        let claim = coordinator.tabExecution.claim(tabId)
        #expect(coordinator.tabExecution.isExecuting(tabId))

        Self.finishFailure(on: coordinator, tabId: tabId, claim: claim)

        #expect(coordinator.tabExecution.isExecuting(tabId) == false)
    }

    @Test("A cancelled query is not reported as an error")
    func cancellationIsNotAnError() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        let claim = coordinator.tabExecution.claim(tabId)

        Self.finishFailure(on: coordinator, tabId: tabId, claim: claim, error: CancellationError())

        #expect(tabManager.tabs.first?.execution.errorMessage == nil)
    }

    /// The other half of the gate. A result that lost the tab must not report into it, and must not
    /// take down the busy state belonging to the navigation that replaced it.
    @Test("A superseded failure writes nothing and leaves the successor running")
    func supersededFailureIsSilent() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        let stale = coordinator.tabExecution.claim(tabId)
        _ = coordinator.tabExecution.claim(tabId)

        Self.finishFailure(on: coordinator, tabId: tabId, claim: stale)

        #expect(tabManager.tabs.first?.execution.errorMessage == nil)
        #expect(coordinator.tabExecution.isAnyExecuting)
        #expect(coordinator.tabExecution.isExecuting(tabId))
    }

    /// A superseded execution still reaches its own completion path, so retiring has to check the
    /// owner: taking the handle a successor installed leaves a live query with nothing to stop it.
    @Test("Retiring the task handle only works for the execution that installed it")
    func onlyTheInstallerRetiresTheTaskHandle() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        let stranger = coordinator.tabExecution.claim(tabId)
        let running = coordinator.tabExecution.claim(tabId)

        let task = Task<Void, Never> {}
        coordinator.installQueryTask(task, owner: .claim(running), lease: DriverLeaseOwner())

        coordinator.retireQueryTask(.claim(stranger))
        #expect(coordinator.queryTasks.hasTask(for: tabId))

        coordinator.retireQueryTask(.claim(running))
        #expect(coordinator.queryTasks.hasTask(for: tabId) == false)
        #expect(coordinator.tabExecution.isAnyExecuting)

        let runningSettled = coordinator.tabExecution.settle(running)
        #expect(runningSettled)
        #expect(coordinator.tabExecution.isAnyExecuting == false)
        task.cancel()
    }

    /// Cancelling goes through the same ownership check as any other completion. A cancelled attempt
    /// that has already been replaced would otherwise take its successor's handle and spinner down
    /// with it, leaving a running query with no spinner and nothing for Stop to reach.
    @Test("Resetting after a cancel leaves a successor's task handle alone")
    func cancelResetRespectsTheHandleOwner() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        let otherTabId = Self.addQueryTab(to: tabManager, title: "Query 2")
        let cancelled = coordinator.tabExecution.claim(tabId)
        let successor = coordinator.tabExecution.claim(otherTabId)

        let task = Task<Void, Never> {}
        coordinator.installQueryTask(task, owner: .claim(successor), lease: DriverLeaseOwner())

        coordinator.resetExecutionState(claim: cancelled, executionTime: 0.5)

        #expect(coordinator.queryTasks.hasTask(for: otherTabId))
        #expect(coordinator.tabExecution.isAnyExecuting)
        #expect(coordinator.tabExecution.isExecuting(tabId) == false)
        #expect(coordinator.tabExecution.isCurrent(successor))
        task.cancel()
    }

    /// The toolbar mirrors the selected tab, so a failure on a background tab must not repaint the
    /// window chrome around whatever the user is actually looking at.
    @Test("A background tab's failure leaves the toolbar describing the selected tab")
    func backgroundFailureLeavesTheToolbarAlone() {
        let (coordinator, tabManager) = makeCoordinator()
        let backgroundTabId = Self.addQueryTab(to: tabManager)
        let selectedTabId = Self.addQueryTab(to: tabManager, title: "Query 2")
        tabManager.selectedTabId = selectedTabId
        coordinator.toolbarState.recordQueryTiming(PluginQueryTiming(total: 1.5), for: selectedTabId)
        coordinator.toolbarState.isResultsCollapsed = true
        let claim = coordinator.tabExecution.claim(backgroundTabId)

        Self.finishFailure(on: coordinator, tabId: backgroundTabId, claim: claim)

        #expect(tabManager.tabs.first?.execution.errorMessage != nil)
        #expect(coordinator.toolbarState.queryTiming(forTab: selectedTabId)?.total == 1.5)
        #expect(coordinator.toolbarState.isResultsCollapsed)
    }

    /// A retarget need not be followed by a successor, so nothing else puts the window back to idle.
    /// The stored flag this replaced was only lowered when a query task happened to be in flight,
    /// which is not the case for a navigation that superseded work that had already finished.
    @Test("Superseding a tab with no successor leaves the window reporting idle")
    func supersedeWithoutSuccessorLeavesTheWindowIdle() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = Self.addQueryTab(to: tabManager)
        _ = coordinator.tabExecution.claim(tabId)
        #expect(coordinator.tabExecution.isAnyExecuting)

        coordinator.supersedeExecution(for: tabId)

        #expect(coordinator.tabExecution.isAnyExecuting == false)
        #expect(coordinator.queryTasks.hasTask(for: tabId) == false)
    }

    // A completion for one tab once cleared the edits and undo history of the tab the user had switched to.
    @Test("Clearing pending changes never reaches a tab the user has switched to")
    func pendingChangesOfAnotherTabSurvive() {
        let (coordinator, tabManager) = makeCoordinator()
        let backgroundTabId = Self.addQueryTab(to: tabManager)
        let selectedTabId = Self.addQueryTab(to: tabManager, title: "Query 2")
        let claim = coordinator.tabExecution.claim(backgroundTabId)
        let settled = coordinator.tabExecution.settle(claim)
        #expect(settled)

        tabManager.selectedTabId = selectedTabId
        coordinator.changeManager.recordCellChange(
            rowID: .existing(0),
            columnIndex: 1,
            columnName: "name",
            oldValue: nil,
            newValue: "edited"
        )
        #expect(coordinator.changeManager.hasChanges)
        coordinator.changeManager(forTab: backgroundTabId).recordRowDeletion(rowID: .existing(0), originalRow: ["1"])

        coordinator.clearChangesIfCurrent(claim: claim)

        #expect(coordinator.changeManager.hasChanges)
        #expect(!coordinator.hasStagedRowEdits(inTab: backgroundTabId))
    }

    private static func finishFailure(
        on coordinator: MainContentCoordinator,
        tabId: UUID,
        claim: TabExecutionClaim,
        error: Error = DriverFailure(),
        origin: TabErrorOrigin = .statement(nil)
    ) {
        coordinator.finishFailedQuery(
            error,
            tabId: tabId,
            sql: "select * from stu",
            connection: TestFixtures.makeConnection(),
            claim: claim,
            isAutoLoad: false,
            trigger: .userInitiated,
            traceToken: nil,
            origin: origin
        )
    }

    private func makeCoordinator() -> (MainContentCoordinator, QueryTabManager) {
        let fixture = fixtures.make()
        let tabManager = fixture.tabManager
        let coordinator = fixture.coordinator
        return (coordinator, tabManager)
    }

    @discardableResult
    private static func addQueryTab(to tabManager: QueryTabManager, title: String = "Query") -> UUID {
        let tab = QueryTab(title: title, query: "select * from stu", tabType: .query)
        tabManager.tabs.append(tab)
        tabManager.selectedTabId = tab.id
        return tab.id
    }
}
