//
//  SchemaPrivilegeTable.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// Who holds what on one schema: a row per role, a checkbox column per privilege, columns from the engine's set.
// `TableColumnForEach` is macOS 14.4, so earlier systems get a `Grid` of the same cells, read through `cell(_:row:)`.
struct SchemaPrivilegeTable: View {
    @ObservedObject var model: SchemaEditorViewModel
    @Binding var selection: Set<String>

    var body: some View {
        content
            .accessibilityIdentifier("schema-privilege-table")
    }

    @ViewBuilder
    private var content: some View {
        if #available(macOS 14.4, *) {
            nativeTable
        } else {
            gridFallback
        }
    }

    @available(macOS 14.4, *)
    private var nativeTable: some View {
        Table(model.granteeRows, selection: $selection) {
            TableColumn(String(localized: "Role")) { row in
                roleLabel(row)
            }
            .width(min: Self.roleColumnMinWidth, ideal: Self.roleColumnIdealWidth)

            TableColumnForEach(model.privileges, id: \.name) { privilege in
                TableColumn(privilege.label) { row in
                    cell(privilege, row: row)
                }
                .width(min: Self.privilegeColumnMinWidth, ideal: Self.privilegeColumnIdealWidth)
            }
        }
        .tableStyle(.inset)
        .accessibilityLabel(String(localized: "Privileges"))
    }

    private var gridFallback: some View {
        ScrollView {
            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 0) {
                GridRow {
                    Text("Role")
                        .gridColumnAlignment(.leading)
                        .frame(minWidth: Self.roleColumnMinWidth, alignment: .leading)

                    ForEach(model.privileges, id: \.name) { privilege in
                        Text(privilege.label)
                            .frame(width: Self.privilegeColumnIdealWidth, alignment: .center)
                    }
                }
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .padding(.vertical, 4)

                Divider()
                    .gridCellUnsizedAxes(.horizontal)

                ForEach(Array(model.granteeRows.enumerated()), id: \.element.id) { offset, row in
                    GridRow {
                        roleLabel(row)
                            .frame(minWidth: Self.roleColumnMinWidth, alignment: .leading)

                        ForEach(model.privileges, id: \.name) { privilege in
                            cell(privilege, row: row)
                                .frame(width: Self.privilegeColumnIdealWidth, alignment: .center)
                        }
                    }
                    .padding(.vertical, 4)
                    .background(offset.isMultiple(of: 2) ? Color.clear : Color(nsColor: .alternatingContentBackgroundColors[1]))
                    .contextMenu {
                        if model.canRemoveGrantee(row.grantee) {
                            Button(String(localized: "Remove Role")) { model.removeGrantee(row.grantee) }
                        }
                    }
                }
            }
            .padding(.horizontal, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color(nsColor: .textBackgroundColor))
    }

    private func roleLabel(_ row: SchemaGranteeRow) -> some View {
        Text(row.displayName)
            .lineLimit(1)
            .truncationMode(.middle)
            .help(row.locked.isEmpty ? "" : String(localized: "Granted by another role"))
    }

    // A cell another role granted is checked and dimmed: REVOKE removes only what the connected role granted.
    private func cell(_ privilege: PluginPrivilegeDescriptor, row: SchemaGranteeRow) -> some View {
        Toggle(
            privilege.label,
            isOn: Binding(
                get: { row.holds(privilege.name) },
                set: { model.setPrivilege(privilege.name, granted: $0, for: row.grantee) }
            )
        )
        .toggleStyle(.checkbox)
        .labelsHidden()
        .disabled(!row.canEdit(privilege.name))
        .accessibilityLabel(
            Text(
                String(
                    format: row.canEdit(privilege.name)
                        ? String(localized: "%1$@ for %2$@")
                        : String(localized: "%1$@ for %2$@, granted by another role"),
                    privilege.label,
                    row.displayName
                )
            )
        )
    }

    private static let roleColumnMinWidth: CGFloat = 120
    private static let roleColumnIdealWidth: CGFloat = 200
    private static let privilegeColumnMinWidth: CGFloat = 56
    private static let privilegeColumnIdealWidth: CGFloat = 72
}
