//
//  MainContentCoordinator+Structure.swift
//  TablePro
//

import Combine
import Foundation

extension MainContentCoordinator {
    // The selected tab's structure session while its Structure view is on screen. Commands act on it; a session
    // behind the Data view keeps its staged edits for the close prompt but takes no commands.
    var activeStructureSession: StructureEditingSession? {
        guard let tab = tabManager.selectedTab, tab.display.resultsViewMode == .structure else { return nil }
        return structureSessions[tab.id]
    }

    // Rebuilt for the kind the tab learned after Structure showed; a half-typed cell is committed, and staged work keeps it.
    func releaseStructureSessionBuiltForAnotherKind(ofTab tabId: UUID, committingEdits: Bool = true) {
        guard let session = structureSessions[tabId],
              let kind = tabManager.tabs.first(where: { $0.id == tabId })?.tableContext.resolvedObjectKind(),
              session.objectKind != kind else {
            structureKindRechecks[tabId] = nil
            return
        }
        var committed = true
        if committingEdits {
            committed = session.activeGridModel?.commitEditing() ?? true
            session.editor.commitPendingEdits()
        }
        guard committed, !session.changeManager.hasChanges else {
            // Rechecked as the session changes, never committing again: that would end whatever the user types next.
            if structureKindRechecks[tabId] == nil {
                structureKindRechecks[tabId] = session.onMainActorChange { [weak self] in
                    self?.releaseStructureSessionBuiltForAnotherKind(ofTab: tabId, committingEdits: false)
                }
            }
            return
        }
        structureKindRechecks[tabId] = nil
        structureSessions.removeValue(forKey: tabId)?.releaseViewWiring()
    }

    var activeCreateTableDraft: CreateTableDraft? {
        guard let tab = tabManager.selectedTab, tab.tabType == .createTable else { return nil }
        return createTableDrafts[tab.id]
    }

    // The plan on screen and its selected step, for the inspector.
    var activeChartInspectorSource: ResultChartInspectorSource? {
        guard let tab = tabManager.selectedTab, tab.display.resultsViewMode == .chart,
              FeatureAccess.shared.isAvailable(.resultCharts) else { return nil }
        return ResultChartInspectorSource(model: chartOptionsModel(forTab: tab.id))
    }

    func chartOptionsModel(forTab tabId: UUID) -> ResultChartOptionsModel {
        if let existing = chartOptions[tabId] { return existing }
        let model = ResultChartOptionsModel()
        model.write = { [weak self] configuration in
            guard let self, let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else { return }
            tabManager.mutate(at: index) { $0.chartConfiguration = configuration }
        }
        chartOptions[tabId] = model
        return model
    }

    var activeQueryPlanSource: QueryPlanInspectorSource? {
        guard let tab = tabManager.selectedTab, tab.display.resultsViewMode != .structure,
              let explain = tab.display.activeExplainResult, let plan = explain.queryPlan else { return nil }
        let state = queryPlanViewStates.planState(
            forResultSet: explain.id,
            inTab: tab.id,
            liveResultSetIds: Set(tab.display.resultSets.map(\.id))
        )
        return QueryPlanInspectorSource(plan: plan, state: state)
    }

    // Whichever structure editor is on screen, for the inspector.
    var activeStructureEditor: StructureDefinitionEditor? {
        activeStructureSession?.editor ?? activeCreateTableDraft?.editor
    }
}
