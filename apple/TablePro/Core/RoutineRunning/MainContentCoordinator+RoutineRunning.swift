//
//  MainContentCoordinator+RoutineRunning.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// The routine and the place it is called in, read once at the click: the object browser may move while the form is up.
struct RoutineRunTarget: Identifiable, Equatable {
    let id = UUID()
    let routine: RoutineInfo
    let scope: DatabaseScope
}

extension MainContentCoordinator {
    // Answers without I/O, so a context menu or a menu validation can ask.
    func canRunRoutine(_ routine: RoutineInfo) -> Bool {
        guard let runner = services.databaseManager.driver(for: connectionId)?.plugin as? any PluginRoutineRunning
        else { return false }
        return runner.canRunRoutine(routine.pluginRoutine)
    }

    // Offered on a read-only connection too: a read can run there, and the gate refuses the rest and says why.
    func showRunRoutineSheet(_ routine: RoutineInfo, database: String?, schema: String?) {
        guard admitsSheetCommand(), canRunRoutine(routine),
              let scope = services.databaseManager.resolvedScope(
                  database: database,
                  schema: schema ?? routine.schema,
                  for: connectionId
              )
        else { return }
        activeSheet = .runRoutine(RoutineRunTarget(routine: routine, scope: scope))
    }

    func routineCallForm(for target: RoutineRunTarget) async throws -> PluginRoutineCallForm {
        let routine = target.routine.pluginRoutine
        return try await services.databaseManager.withMetadataDriver(scope: target.scope) { driver in
            guard let runner = driver.plugin as? any PluginRoutineRunning else {
                throw PluginRoutineRunError.notCallable(routine: routine.name)
            }
            return try await runner.routineCallForm(for: routine)
        }
    }

    // Waits for the form to close: a Safe Mode question asked over it would go down with it.
    func runRoutineAfterSheet(_ call: RoutineRunCall, for target: RoutineRunTarget) {
        afterSheetDismissal = { [weak self] in
            self?.runRoutine(call, for: target)
        }
        activeSheet = nil
    }

    // A new query tab runs the call the way it runs any statement typed there, with the parameter panel open for the
    // next run. The tab is made first, so a refusal has somewhere to show.
    func runRoutine(_ call: RoutineRunCall, for target: RoutineRunTarget) {
        guard !isShowingSafeModePrompt else { return }
        tabManager.addTab(
            initialQuery: call.sql,
            title: target.routine.name,
            keepsTitle: true,
            databaseName: target.scope.database,
            claimFocus: true
        )
        guard let tabId = tabManager.selectedTabId else { return }
        tabManager.mutate(tabId: tabId) { tab in
            tab.tableContext.schemaName = target.scope.schema
            tab.content.queryParameters = call.parameters
            tab.content.isParameterPanelVisible = !call.parameters.isEmpty
            tab.content.unrepeatableCall = call.isRepeatable ? nil : call.sql
        }
        runAllStatements(onTab: tabId)
    }
}
