//
//  MainContentCommandActions+Structure.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Structure commands go to the selected tab's own session or Create Table draft, which hold their edits mounted or not.
extension MainContentCommandActions {
    // MARK: - Save and discard

    // From Data, only when no grid edit is ahead of it: Save stays live after the user leaves Structure.
    var stagedStructureSession: StructureEditingSession? {
        guard let coordinator,
              let tab = coordinator.tabManager.selectedTab,
              let session = coordinator.structureSessions[tab.id],
              session.hasChanges else { return nil }
        if tab.display.resultsViewMode == .structure { return session }
        return hasDataWork ? nil : session
    }

    // The role one selected row of a Structure Privileges pane names, for Database > Server > Show in Users & Roles.
    private var privilegesSessionAndGrantee: (StructureEditingSession, PluginPrincipalRef)? {
        guard let coordinator,
              let tab = coordinator.tabManager.selectedTab,
              tab.display.resultsViewMode == .structure,
              let session = coordinator.structureSessions[tab.id],
              session.pane == .privileges,
              session.offersUsersAndRoles,
              let access = session.tableAccess else { return nil }
        let selected = StructurePrivilegeRow.rows(from: access.privileges)
            .filter { session.privilegeSelection.ids.contains($0.id) }
        guard selected.count == 1, let principal = selected.first?.principal else { return nil }
        return (session, principal)
    }

    var canShowPrivilegeGranteeInUsersAndRoles: Bool { privilegesSessionAndGrantee != nil }

    func showPrivilegeGranteeInUsersAndRoles() {
        guard let (session, principal) = privilegesSessionAndGrantee else { return }
        session.showInUsersAndRoles(principal)
    }

    var canDiscardChanges: Bool { discardTarget != nil }

    func discardChanges() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        switch discardTarget {
        case .structure(let session):
            session.discardChangesAfterConfirming()
        case .data(let tabId):
            Task { await discardDataWorkAfterConfirming(onTab: tabId) }
        case nil:
            break
        }
    }

    private enum DiscardTarget {
        case structure(StructureEditingSession)
        case data(tabId: UUID)
    }

    // Create Table has no saved state to return to.
    private var discardTarget: DiscardTarget? {
        guard let tab = coordinator?.tabManager.selectedTab else { return nil }
        // An object tab stages a view's comment with the sidebar's drops, so it discards them as a table tab does.
        if tab.tabType == .objectSource {
            return coordinator?.stagedObjectOperations.isEmpty == false && coordinator?.isSavingSelectedTab != true
                ? .data(tabId: tab.id) : nil
        }
        guard tab.tabType == .table || tab.tabType == .query else { return nil }
        if let session = stagedStructureSession { return .structure(session) }
        return hasDataWork && coordinator?.isSavingSelectedTab != true ? .data(tabId: tab.id) : nil
    }

    // Discards nothing once another tab is in front: the grid work it would clear is that tab's.
    private func discardDataWorkAfterConfirming(onTab tabId: UUID) async {
        let confirmed = await AlertHelper.confirmLoss(
            title: String(localized: "Discard Changes?"),
            message: String(localized: "The changes you have not saved will be lost."),
            confirmButton: String(localized: "Discard Changes"),
            window: closeAnchorWindow
        )
        guard confirmed, coordinator?.tabManager.selectedTab?.id == tabId else { return }
        discardDataWork()
    }

    // MARK: - Rows

    var canAddSchemaRow: Bool {
        if let session = coordinator?.activeStructureSession { return session.canAddRow }
        return coordinator?.activeCreateTableDraft?.canAddRow ?? false
    }

    var canRemoveSchemaRows: Bool {
        if let session = coordinator?.activeStructureSession { return session.canRemoveRows }
        return coordinator?.activeCreateTableDraft?.canRemoveRows ?? false
    }

    var canPasteSchemaRows: Bool {
        if let session = coordinator?.activeStructureSession { return session.canPasteRows }
        guard let draft = coordinator?.activeCreateTableDraft, draft.canAddRow else { return false }
        return draft.editor.canPaste
    }

    func addSchemaRow() {
        if let session = coordinator?.activeStructureSession {
            session.addRow()
        } else {
            coordinator?.activeCreateTableDraft?.addRow()
        }
    }

    func removeSchemaRows() {
        if let session = coordinator?.activeStructureSession {
            session.removeSelectedRows()
        } else {
            coordinator?.activeCreateTableDraft?.removeSelectedRows()
        }
    }

    func duplicateSchemaRows() {
        if let session = coordinator?.activeStructureSession {
            session.duplicateSelectedRows()
        } else if let draft = coordinator?.activeCreateTableDraft, draft.canAddRow {
            draft.editor.duplicateSelection()
        }
    }

    func copySchemaRows() {
        if let session = coordinator?.activeStructureSession {
            session.copySelectedRows()
        } else {
            coordinator?.activeCreateTableDraft?.editor.copySelection()
        }
    }

    func pasteSchemaRows() {
        if let session = coordinator?.activeStructureSession {
            session.pasteRows()
        } else if canPasteSchemaRows {
            coordinator?.activeCreateTableDraft?.editor.paste()
        }
    }
}
