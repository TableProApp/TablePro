//
//  SidebarContextMenu.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

enum SidebarContextMenuLogic {
    static func isView(clickedTable: TableInfo?) -> Bool {
        clickedTable?.type == .view
    }

    static func isReadOnlyKind(_ type: TableInfo.TableType?) -> Bool {
        TableOperationEligibility.isReadOnlyKind(type)
    }

    static func importVisible(clickedTable: TableInfo?, supportsImport: Bool) -> Bool {
        guard supportsImport else { return false }
        return !isReadOnlyKind(clickedTable?.type)
    }

    /// Asked of every row the command would act on, not just the one under the pointer. Right
    /// clicking a table inside a selection that also held a view offered Truncate and staged it
    /// for the view as well.
    static func truncateVisible(
        targets: some Collection<DatabaseTreeTableRef>,
        context: TableOperationEligibility.Context
    ) -> Bool {
        TableOperationEligibility.canTruncate(targets, context: context)
    }

    // A table says what goes, since Delete All Rows… sits right above it.
    static func deleteLabel(for type: TableInfo.TableType?, count: Int = 1) -> String {
        switch type {
        case .view:             return String(localized: "Drop View")
        case .materializedView: return String(localized: "Drop Materialized View")
        case .foreignTable:     return String(localized: "Drop Foreign Table")
        case .systemTable:      return String(localized: "Drop")
        case .externalTable:    return String(localized: "Drop External Table")
        case .sequence:         return String(localized: "Drop Sequence")
        case .table, .partitionedTable, .none:
            return count > 1 ? String(localized: "Delete Tables…") : String(localized: "Delete Table…")
        }
    }

    /// Asked with the operations that apply to the clicked object, not with everything the driver
    /// offers: on a view PostgreSQL has four operations and none of them works, so the submenu is
    /// omitted rather than filled with commands that skip or fail.
    static func maintenanceGroupEnabled(
        isReadOnly: Bool,
        hasSelection: Bool,
        applicableOperations: [PluginMaintenanceOperation]
    ) -> Bool {
        guard !isReadOnly, hasSelection else { return false }
        return !applicableOperations.isEmpty
    }
}
