//
//  StructurePrivilegesPane.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProPluginKit

// One row per grant as the catalog holds it: a grantee, what it was granted on the table or one column, and by whom.
// The owner's implicit privileges are a row too, so a table nobody granted anything on still shows who holds it.
internal struct StructurePrivilegeRow: Hashable, Identifiable {
    internal let id: Int
    internal let grantee: String?
    internal let grantor: String?
    internal let column: String?
    internal let privileges: [String]
    internal let grantable: [String]
    internal let principal: PluginPrincipalRef?

    // The rows in the order the catalog lists the grants, which is the order they were made in.
    internal static func rows(from privileges: [PluginTablePrivilege]) -> [StructurePrivilegeRow] {
        struct Key: Hashable {
            let grantee: String?
            let grantor: String?
            let column: String?
        }
        var order: [Key] = []
        var grouped: [Key: [PluginTablePrivilege]] = [:]
        for privilege in privileges {
            let key = Key(grantee: privilege.grantee, grantor: privilege.grantor, column: privilege.column)
            if grouped[key] == nil { order.append(key) }
            grouped[key, default: []].append(privilege)
        }
        return order.enumerated().map { index, key in
            let held = grouped[key] ?? []
            return StructurePrivilegeRow(
                id: index,
                grantee: key.grantee,
                grantor: key.grantor,
                column: key.column,
                privileges: held.map(\.privilege),
                grantable: held.filter(\.isGrantable).map(\.privilege),
                principal: held.first?.principal
            )
        }
    }

    // PUBLIC is SQL's own word for every role.
    internal var granteeName: String { grantee ?? "PUBLIC" }

    internal static func list(_ keywords: [String]) -> String {
        keywords.map { $0.capitalized }.joined(separator: ", ")
    }
}

internal enum StructurePrivilegeColumns {
    internal static func titles(showsColumn: Bool) -> [String] {
        let grantee = String(localized: "Grantee")
        let rest = [
            String(localized: "Privileges"),
            String(localized: "With Grant Option"),
            String(localized: "Granted By")
        ]
        return showsColumn ? [grantee, String(localized: "Column")] + rest : [grantee] + rest
    }

    internal static func widths(showsColumn: Bool) -> [CGFloat] {
        showsColumn ? [160, 120, 260, 200, 140] : [180, 280, 220, 160]
    }

    internal static func minimumWidths(showsColumn: Bool) -> [CGFloat] {
        showsColumn ? [100, 80, 140, 100, 90] : [100, 140, 100, 90]
    }

    internal static func values(for row: StructurePrivilegeRow, showsColumn: Bool) -> [String] {
        let rest = [
            StructurePrivilegeRow.list(row.privileges),
            StructurePrivilegeRow.list(row.grantable),
            row.grantor ?? ""
        ]
        return showsColumn ? [row.granteeName, row.column ?? ""] + rest : [row.granteeName] + rest
    }
}

// Read-only: a grant is edited in Users & Roles, so one place changes them. A row's role opens there.
internal struct StructurePrivilegesPane: View {
    internal let access: PluginTableAccessInfo?
    internal let databaseType: DatabaseType
    internal let isLoading: Bool
    internal let failure: String?
    internal let onRetry: @MainActor @Sendable () -> Void
    // Nil where the connection offers no Users & Roles.
    internal let showInUsersAndRoles: ((PluginPrincipalRef) -> Void)?
    @ObservedObject internal var selection: StructureListSelection<Int>

    @StateObject private var grid = StructureListGridModel<Int>(
        accessibilityLabel: StructurePane.privileges.displayName
    )

    private var rows: [StructurePrivilegeRow] {
        StructurePrivilegeRow.rows(from: access?.privileges ?? [])
    }

    internal var body: some View {
        if let failure, access == nil {
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the Privileges"),
                message: failure,
                primary: PaneAction(String(localized: "Try Again"), identifier: "structure-privileges-retry", perform: onRetry)
            )))
            .gridStandInBackground()
        } else if isLoading || access == nil {
            StatePane(.loading(PaneState.Loading(title: String(localized: "Loading privileges"))))
                .gridStandInBackground()
        } else if rows.isEmpty {
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Privileges"),
                message: String(localized: "No role holds a privilege on this table."),
                systemImage: "person.2"
            )))
            .gridStandInBackground()
        } else {
            table(rows)
        }
    }

    private func table(_ rows: [StructurePrivilegeRow]) -> some View {
        let showsColumn = rows.contains { $0.column != nil }
        let open = showInUsersAndRoles
        let byID = Dictionary(uniqueKeysWithValues: rows.map { ($0.id, $0) })
        let selection = selection
        return StructureListGrid(
            model: grid,
            columns: StructurePrivilegeColumns.titles(showsColumn: showsColumn),
            defaultWidths: StructurePrivilegeColumns.widths(showsColumn: showsColumn),
            minimumWidths: StructurePrivilegeColumns.minimumWidths(showsColumn: showsColumn),
            rows: rows.map { row in
                StructureListRow(id: row.id, values: StructurePrivilegeColumns.values(for: row, showsColumn: showsColumn))
            },
            databaseType: databaseType,
            selectedIDs: selection.ids,
            select: { selection.ids = $0 },
            open: open.map { show in
                { ids in
                    guard ids.count == 1, let principal = ids.first.flatMap({ byID[$0]?.principal }) else { return }
                    show(principal)
                }
            },
            menu: open.map { show in
                { clicked, _ in
                    // HIG Context menus: an item that cannot act is left out, not dimmed.
                    guard let principal = byID[clicked]?.principal else { return [] }
                    let menuTarget = StructureMenuTarget { show(principal) }
                    let item = NSMenuItem(
                        title: String(localized: "Show in Users & Roles"),
                        action: #selector(StructureMenuTarget.runAction),
                        keyEquivalent: ""
                    )
                    item.target = menuTarget
                    item.representedObject = menuTarget
                    return [item]
                }
            },
            marksEmptyText: false
        )
    }
}
