//
//  MainContentCoordinator+FKNavigation.swift
//  TablePro
//
//  Foreign key navigation operations for MainContentCoordinator
//

import AppKit
import Foundation
import os
import TableProPluginKit

private let fkNavigationLogger = Logger(subsystem: "com.TablePro", category: "FKNavigation")

extension MainContentCoordinator {
    // MARK: - Foreign Key Navigation

    // Never retargets the selected tab: the old guard ignored filters, sort and pins, so a cell arrow lost the reader's rows.
    func navigateToFKReference(value: String, reference: JSONForeignKeyRef, intent: ReferenceOpenIntent) {
        let referencedTable = reference.referencedTable

        fkNavigationLogger.debug(
            "FK navigate: \(referencedTable).\(reference.referencedColumn) = \(value) intent=\(String(describing: intent))"
        )

        let filters: [TableFilter]
        do {
            filters = try ForeignKeyRowFetcher.keyParts(of: reference, value: value, databaseType: connection.type).map {
                TableFilter(columnName: $0.referencedColumn, filterOperator: .equal, value: $0.value)
            }
            // A filter that isn't valid is left out of the query, and the table opens on other rows.
            if let blank = filters.first(where: { !$0.isValid }) {
                throw ForeignKeyRowFetcher.FetchFailure.blankKeyColumn(blank.columnName)
            }
        } catch {
            AlertHelper.showError(
                error,
                title: String(localized: "Couldn't Open Referenced Row"),
                window: contentWindow
            )
            return
        }

        guard let sourceScope = selectedTabScope else {
            fkNavigationLogger.error("FK navigate skipped: the source tab is not bound to a database")
            return
        }

        // Resolved scope, not the raw catalog value: schema-less engines put the database there, giving the table a second identity.
        let target = ForeignKeyTargetScope.resolve(
            origin: sourceScope,
            referencedDatabase: reference.referencedDatabase,
            referencedSchema: reference.referencedSchema,
            databaseType: connection.type
        )
        let targetDatabase = target.database
        let targetSchema = target.schema

        let selectedTab = tabManager.selectedTab
        let showsTarget = selectedTab.map {
            matchesFKTarget($0, table: referencedTable, database: targetDatabase, schema: targetSchema)
        } ?? false
        let existing = intent == .follow ? openFKTargetTab(
            table: referencedTable,
            database: targetDatabase,
            schema: targetSchema,
            filters: filters
        ) : nil

        let plan = ReferenceNavigationPlanner.plan(
            for: ReferenceNavigationContext(
                intent: intent,
                selectedTabShowsTarget: showsTarget,
                // The discard alert clears only staged cell edits, so a staged structure edit rules out re-querying (Back/Forward too).
                selectedTabAcceptsRefilter: selectedTab.map { !hasStagedStructureEdits(in: $0) } ?? false,
                anotherTabShowsReference: existing != nil
            )
        )

        // Jumps that leave the tab promote it, so the next sidebar click can't retarget it; re-filtering stays on the tab.
        switch plan {
        case .refilterSelectedTab:
            refilterSelectedTab(with: filters, showsReferenceAlready: selectedTab.map {
                showsOnlyReference($0, filters: filters)
            } ?? false)
        case .revealExistingTab:
            promotePreviewTab()
            guard let existing, hostedTabRouting.reveal(existing.coordinator, existing.tabId) else {
                openReferenceInNewTab(
                    filters: filters,
                    referencedTable: referencedTable,
                    databaseName: targetDatabase,
                    schemaName: targetSchema
                )
                return
            }
        case .openNewTab:
            promotePreviewTab()
            openReferenceInNewTab(
                filters: filters,
                referencedTable: referencedTable,
                databaseName: targetDatabase,
                schemaName: targetSchema
            )
        }
    }

    private func openReferenceInNewTab(
        filters: [TableFilter],
        referencedTable: String,
        databaseName: String,
        schemaName: String?
    ) {
        openTabInNewWindow(
            makeFKReferencePayload(
                filters: filters,
                referencedTable: referencedTable,
                databaseName: databaseName,
                schemaName: schemaName
            )
        )
    }

    func makeFKReferencePayload(
        filters: [TableFilter],
        referencedTable: String,
        databaseName: String?,
        schemaName: String?
    ) -> EditorTabPayload {
        let fkFilterState = TabFilterState.applying(filters, logicMode: .and)
        // Built only when no open tab could take the jump; reusing one would write the FK filter over the user's own filters.
        return EditorTabPayload(
            connectionId: connection.id,
            tabType: .table,
            tableName: referencedTable,
            databaseName: databaseName,
            schemaName: schemaName,
            isView: false,
            forcesNewTab: true,
            initialFilterState: fkFilterState
        )
    }

    private func matchesFKTarget(_ tab: QueryTab, table: String, database: String, schema: String?) -> Bool {
        tab.tabType == .table
            && tab.tableContext.tableName == table
            && tab.tableContext.databaseName == database
            && tab.tableContext.schemaName == schema
    }

    private func isSameFKPredicate(_ lhs: TableFilter, _ rhs: TableFilter) -> Bool {
        lhs.columnName == rhs.columnName
            && lhs.filterOperator == rhs.filterOperator
            && lhs.value == rhs.value
    }

    // Asks what the rows were fetched with, never the draft, which claimed a false match.
    private func showsOnlyReference(_ tab: QueryTab, filters: [TableFilter]) -> Bool {
        guard let applied = tab.filterState.applied, applied.filters.count == filters.count,
              filters.count == 1 || applied.logicMode == .and else { return false }
        return filters.allSatisfy { filter in applied.filters.contains { isSameFKPredicate($0, filter) } }
    }

    // Matching the filter too keeps a click on a different row from re-filtering a tab opened for another one.
    private func openFKTargetTab(
        table: String,
        database: String,
        schema: String?,
        filters: [TableFilter]
    ) -> (coordinator: MainContentCoordinator, tabId: UUID)? {
        func matches(_ tab: QueryTab) -> Bool {
            matchesFKTarget(tab, table: table, database: database, schema: schema)
                && showsOnlyReference(tab, filters: filters)
        }

        if let match = tabManager.tabs.first(where: matches) {
            return (self, match.id)
        }

        // Hosted coordinators, not allActiveCoordinators(), which can hold one whose window is gone.
        for sibling in hostedTabRouting.coordinators(connectionId) where sibling !== self {
            guard let match = sibling.tabManager.tabs.first(where: matches) else { continue }
            return (sibling, match.id)
        }
        return nil
    }

    // One discard guard over the filter and the history entry, so a refusal writes neither.
    private func refilterSelectedTab(with filters: [TableFilter], showsReferenceAlready: Bool) {
        guard let tabId = tabManager.selectedTabId else { return }
        // Not recorded when the tab already shows this reference, or Back would step through identical entries.
        let departing = showsReferenceAlready ? nil : captureNavigationEntry()
        confirmDiscardChangesIfNeeded(forTab: tabId, action: .filter) { [weak self] confirmed in
            guard let self, confirmed else { return }
            filterCoordinator.commitReferenceFilters(filters, forTab: tabId)
            commitNavigationEntry(departing, inTab: tabId)
        }
    }
}
