//
//  FilterOperatorChoices.swift
//  TablePro
//

import SwiftUI

// The rows of every operator menu. A picker option in a menu takes one line, and a second Text becomes a row of its
// own, so each operator is a toggle, whose label a menu shows with a subtitle.
struct FilterOperatorChoices: View {
    @Binding var selection: FilterOperator
    // Leaves out the ones the database cannot answer.
    var operators: [FilterOperator] = FilterOperator.allCases

    var body: some View {
        ForEach(operators) { filterOperator in
            Toggle(isOn: Binding(
                get: { selection == filterOperator },
                set: { isOn in
                    if isOn { selection = filterOperator }
                }
            )) {
                MenuItemLabel(title: filterOperator.displayName, subtitle: filterOperator.symbol)
            }
        }
    }
}
