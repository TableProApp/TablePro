//
//  ResultComparisonToolbar.swift
//  TablePro
//

import AppKit

// The comparison window's three choices: the other result, the columns that identify a row, and the rows to show.
@MainActor
internal enum ResultComparisonToolbar {
    internal static let compareWith = "result-comparison.compare-with"
    internal static let keyColumns = "result-comparison.key"
    internal static let show = "result-comparison.show"

    internal static func make(model: ResultComparisonModel) -> SecondaryWindowToolbar {
        let toolbar = SecondaryWindowToolbar(identifier: "result-comparison.toolbar", items: [
            .flexibleSpace,
            .menu(
                identifier: compareWith,
                label: String(localized: "Compare With"),
                symbol: "arrow.left.arrow.right",
                help: String(localized: "Choose the result on the right"),
                choice: { model.rightTitle },
                fill: { fillCompareWith($0, model: model) }
            ),
            .menu(
                identifier: keyColumns,
                label: String(localized: "Key Columns"),
                symbol: "key",
                help: String(localized: "Rows with the same values in these columns are compared. With none chosen, whole rows are matched."),
                choice: { model.keySummary },
                fill: { fillKeyColumns($0, model: model) }
            ),
            .menu(
                identifier: show,
                label: String(localized: "Show"),
                symbol: ToolbarSymbols.filter(),
                help: String(localized: "Choose which rows to show"),
                choice: { model.filter.title },
                fill: { fillShow($0, model: model) }
            ),
        ])
        toolbar.isCommandEnabled = { [weak model] identifier in
            guard let model else { return false }
            switch identifier {
            case compareWith: return !model.candidates.isEmpty
            case keyColumns: return model.pairing?.pairs.isEmpty == false
            default: return true
            }
        }
        return toolbar
    }

    internal static func fillCompareWith(_ menu: NSMenu, model: ResultComparisonModel) {
        for group in ResultComparisonModel.grouped(model.candidates) {
            menu.addItem(.sectionHeaderCompat(title: group.group))
            for candidate in group.candidates {
                menu.addItem(entry(candidate.title, isOn: candidate.id == model.rightId) {
                    model.chooseRight(candidate.id)
                })
            }
        }
    }

    internal static func fillKeyColumns(_ menu: NSMenu, model: ResultComparisonModel) {
        guard let pairing = model.pairing else { return }
        for index in pairing.pairs.indices {
            menu.addItem(entry(pairing.pairs[index].name, isOn: model.isKey(index)) { model.toggleKey(index) })
        }
        menu.addItem(.separator())
        menu.addItem(ClosureMenuTarget.item(
            title: String(localized: "Match Whole Rows"),
            isEnabled: !model.keyPairs.isEmpty
        ) { model.matchWholeRows() })
    }

    internal static func fillShow(_ menu: NSMenu, model: ResultComparisonModel) {
        for filter in ResultComparisonFilter.allCases {
            menu.addItem(entry(filter.title, isOn: filter == model.filter) { model.filter = filter })
        }
    }

    private static func entry(_ title: String, isOn: Bool, action: @escaping () -> Void) -> NSMenuItem {
        let item = ClosureMenuTarget.item(title: title, action: action)
        item.state = isOn ? .on : .off
        return item
    }
}
