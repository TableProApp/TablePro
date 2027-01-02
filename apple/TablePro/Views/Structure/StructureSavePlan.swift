//
//  StructureSavePlan.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal enum StructureSavePlan {
    case alter(SchemaChangeScript)
    case rebuild(StructureRebuildPlanRunner.Prepared)

    internal var displayStatements: [String] {
        switch self {
        case .alter(let script):
            script.statements.map(\.sql)
        case .rebuild(let prepared):
            prepared.scriptStatements
        }
    }

    static func warning(for changes: [SchemaChange]) -> String? {
        let changesIndex = changes.contains { if case .modifyIndex = $0 { true } else { false } }
        guard changesIndex else { return nil }
        return String(localized: """
            Changing an index creates it again. A setting this tab doesn't show, such as its tablespace, filegroup or \
            compression, isn't kept.
            """)
    }
}

internal extension StructureEditingSession {
    func stagedSavePlan(for changes: [SchemaChange]) async throws -> StructureSavePlan {
        let support = PluginManager.shared.foreignKeyEditSupport(for: connection.type)
        guard StructureTableRebuildHandler.requiresRebuild(changes: changes, support: support) else {
            return .alter(
                try await DatabaseManager.shared.schemaChangeStatements(
                    tableName: tableName,
                    objectKind: objectKind,
                    changes: changes,
                    scope: scope
                )
            )
        }
        return .rebuild(
            try await StructureTableRebuildHandler.prepare(changes: changes, tableName: tableName, scope: scope)
        )
    }

    // What Save runs for the staged triggers, in its order, as each engine's strategy runs it.
    func stagedTriggerStatements() async -> [String] {
        let staged = changeManager.stagedTriggers
        guard !staged.isEmpty else { return [] }
        let tableName = tableName
        let schema = scope.schema
        let databaseType = connection.type
        let resolved = try? await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver -> [String] in
            staged.flatMap { trigger -> [String] in
                switch trigger.kind {
                case .create:
                    return TriggerEditing.statements(in: trigger.sql, databaseType: databaseType)
                case .edit(let originalName, _):
                    let drop = driver.triggerEditUsesReplace
                        ? nil
                        : driver.generateDropTriggerSQL(name: originalName, table: tableName, schema: schema)
                    return [drop].compactMap { $0 } + TriggerEditing.statements(in: trigger.sql, databaseType: databaseType)
                case .drop:
                    return [driver.generateDropTriggerSQL(name: trigger.name, table: tableName, schema: schema)].compactMap { $0 }
                }
            }
        }
        return resolved ?? staged.filter { !$0.isDrop }.map(\.sql)
    }

    func previewStagedChanges(coordinator: MainContentCoordinator) async {
        let changes = changeManager.getChangesArray()
        guard !changes.isEmpty else {
            let triggerStatements = await stagedTriggerStatements()
            guard !triggerStatements.isEmpty, mayPresentPreview(on: coordinator) else { return }
            coordinator.presentChangeReview(triggerStatements)
            return
        }

        let plan: StructureSavePlan
        do {
            plan = try await stagedSavePlan(for: changes)
        } catch {
            guard mayPresentPreview(on: coordinator) else { return }
            coordinator.presentChangeReview([], failure: error.localizedDescription)
            return
        }

        guard mayPresentPreview(on: coordinator) else { return }
        switch plan {
        case .alter:
            let triggerStatements = await stagedTriggerStatements()
            guard mayPresentPreview(on: coordinator) else { return }
            coordinator.presentChangeReview(
                plan.displayStatements + triggerStatements, warning: StructureSavePlan.warning(for: changes)
            )
        case .rebuild(let prepared):
            coordinator.tableRebuildRequest = TableRebuildReviewRequest(
                tableName: prepared.tableName,
                scope: prepared.scope,
                plan: prepared.plan,
                added: prepared.added,
                action: nil
            )
            coordinator.activeSheet = .tableRebuildReview
        }
    }

    private func mayPresentPreview(on coordinator: MainContentCoordinator) -> Bool {
        guard coordinator.activeSheet == nil,
              let selectedTab = coordinator.tabManager.selectedTab,
              selectedTab.display.resultsViewMode == .structure
        else {
            return false
        }
        return coordinator.structureSessions[selectedTab.id] === self
    }
}
