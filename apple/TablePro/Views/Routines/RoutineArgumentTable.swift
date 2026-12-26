//
//  RoutineArgumentTable.swift
//  TablePro
//

import SwiftUI

struct RoutineArgumentTable: View {
    private static let rowHeight: CGFloat = 28
    private static let headerHeight: CGFloat = 32
    private static let maxHeight: CGFloat = 220

    let arguments: [RoutineArgument]
    let update: (Int, (inout RoutineArgument) -> Void) -> Void

    // The ideal widths plus the table's insets and column gaps stay inside the sheet, or Default scrolls out of sight.
    var body: some View {
        Table(arguments) {
            TableColumn(String(localized: "Name")) { argument in
                Text(argument.name)
                    .help(argument.name)
            }
            .width(min: 80, ideal: 100)
            TableColumn(String(localized: "Type")) { argument in
                Text(argument.typeName)
                    .foregroundStyle(.secondary)
                    .help(argument.typeName)
            }
            .width(min: 60, ideal: 80)
            TableColumn(String(localized: "Value")) { argument in
                if argument.takesValue {
                    TextField(
                        String(localized: "Value"),
                        text: Binding(
                            get: { argument.text },
                            set: { text in update(argument.id) { $0.text = text } }
                        ),
                        prompt: Text(verbatim: argument.typeName)
                    )
                    .labelsHidden()
                    .disabled(argument.isNull || argument.usesDefault)
                    .accessibilityLabel(Text(verbatim: argument.name))
                    .accessibilityIdentifier("routine-argument-value-\(argument.name)")
                } else {
                    Text(String(localized: "Output"))
                        .foregroundStyle(.secondary)
                }
            }
            .width(min: 120, ideal: 140)
            TableColumn(String(localized: "NULL")) { argument in
                Toggle(
                    String(localized: "NULL"),
                    isOn: Binding(
                        get: { argument.isNull },
                        set: { isNull in update(argument.id) { $0.setNull(isNull) } }
                    )
                )
                .labelsHidden()
                .disabled(!argument.takesValue)
                .accessibilityLabel(String(format: String(localized: "NULL for %@"), argument.name))
            }
            .width(48)
            TableColumn(String(localized: "Default")) { argument in
                Toggle(
                    String(localized: "Default"),
                    isOn: Binding(
                        get: { argument.usesDefault },
                        set: { usesDefault in update(argument.id) { $0.setUsesDefault(usesDefault) } }
                    )
                )
                .labelsHidden()
                .disabled(!argument.mayUseDefault)
                .accessibilityLabel(String(format: String(localized: "Default for %@"), argument.name))
            }
            .width(56)
        }
        .accessibilityLabel(String(localized: "Parameters"))
        .frame(height: min(CGFloat(arguments.count) * Self.rowHeight + Self.headerHeight, Self.maxHeight))
    }
}
