//
//  DataMenuBuilder.swift
//  TablePro
//

import AppKit

// Rows and their values: what Edit and Query held for the grid, Refresh from Database, and the data file window's section.
@MainActor
enum DataMenuBuilder {
    // Retained for the app's lifetime: `NSMenu.delegate` is unowned.
    private static let delegate = DataMenuDelegate()
    private static let autoRefreshDelegate = TableAutoRefreshMenuDelegate()
    private static let displayFormatDelegate = ColumnDisplayFormatMenuDelegate()

    static var title: String {
        String(localized: "menu.data", defaultValue: "Data", comment: "The Data menu in the menu bar")
    }

    static func build(keyboard: KeyboardSettings) -> NSMenuItem {
        let data = MenuItemFactory.menu(title, items: [
            MenuItemFactory.item(.addRow, action: #selector(MainSplitViewController.addRow(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .duplicateRow,
                action: #selector(MainSplitViewController.duplicateRow(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "Delete Rows"),
                action: #selector(RowDeleteCommandResponding.deleteSelectedRows(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Undo Delete"),
                action: #selector(DataGridViewController.undoDeleteFromMenu(_:))
            ),
            setValueSubmenu(keyboard: keyboard),
            MenuItemFactory.item(
                .openValueEditor,
                action: #selector(MainSplitViewController.openValueEditor(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "Edit Document…"),
                action: #selector(MainSplitViewController.editDocument(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Insert Document…"),
                action: #selector(MainSplitViewController.insertDocument(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Sort Ascending"),
                action: #selector(GridSortCommandResponding.sortAscendingByActiveColumn(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Sort Descending"),
                action: #selector(GridSortCommandResponding.sortDescendingByActiveColumn(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Don't Sort"),
                action: #selector(GridSortCommandResponding.clearSortFromDataMenu(_:))
            ),
            columnSubmenu(),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .previewSQL,
                action: #selector(MainSplitViewController.previewSQL(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "Discard Changes…"),
                action: #selector(MainSplitViewController.discardChanges(_:))
            ),
            // Not Undo, and not next to it: this writes to the database and can be refused; the HIG scopes Undo to uncommitted content.
            MenuItemFactory.item(
                .restorePreviousValues,
                action: #selector(MainSplitViewController.restorePreviousValues(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(.refresh, action: #selector(MainSplitViewController.refreshDatabase(_:)), keyboard: keyboard),
            autoRefreshSubmenu(),
            MenuItemFactory.separator,
            pageSubmenu(keyboard: keyboard),
            MenuItemFactory.item(
                .countRowsExactly,
                action: #selector(MainSplitViewController.countRowsExactly(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Highlight Rules…"),
                action: #selector(MainSplitViewController.showHighlightRules(_:))
            )
        ] + dataFileItems(keyboard: keyboard))
        if let menu = data.submenu {
            menu.delegate = delegate
            DataFileMenuGroup.setShown(false, in: menu)
        }
        return data
    }

    // Only the focused data grid implements these, so anywhere else AppKit dims them rather than hiding them.
    private static func setValueSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Set Value"), items: [
            MenuItemFactory.item(
                .setValueEmpty,
                action: #selector(SetValueCommandResponding.setValueEmpty(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .setValueNull,
                action: #selector(SetValueCommandResponding.setValueNull(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .setValueDefault,
                action: #selector(SetValueCommandResponding.setValueDefault(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .generateUUIDv4,
                action: #selector(SetValueCommandResponding.generateUUIDv4(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .generateUUIDv7,
                action: #selector(SetValueCommandResponding.generateUUIDv7(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .setCellsToValue,
                action: #selector(SetValueCommandResponding.setCellsToValue(_:)),
                keyboard: keyboard
            )
        ])
    }

    // The column header's menu, for the active cell's column. Hidden columns come back from View > Columns.
    private static func columnSubmenu() -> NSMenuItem {
        let displayAs = MenuItemFactory.submenu(String(localized: "Display As"), items: [])
        displayAs.submenu?.delegate = displayFormatDelegate
        return MenuItemFactory.submenu(String(localized: "Column"), items: [
            MenuItemFactory.item(
                String(localized: "Select Column"),
                action: #selector(DataGridViewController.selectColumnFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Copy Column Name"),
                action: #selector(DataGridViewController.copyColumnNameFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Copy Column Values"),
                action: #selector(DataGridViewController.copyColumnValuesFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Fill Column…"),
                action: #selector(DataGridViewController.fillColumnFromMenu(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Filter with Column"),
                action: #selector(DataGridViewController.filterWithColumnFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Filter by Value…"),
                action: #selector(DataGridViewController.filterValuesFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Clear Value Filter"),
                action: #selector(DataGridViewController.clearValueFilterFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Clear All Value Filters"),
                action: #selector(DataGridViewController.clearAllValueFiltersFromMenu(_:))
            ),
            MenuItemFactory.separator,
            displayAs,
            MenuItemFactory.item(
                String(localized: "Reveal Masked Values…"),
                action: #selector(DataGridViewController.revealMaskedValuesFromMenu(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Size to Fit"),
                action: #selector(DataGridViewController.sizeColumnToFitFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Size All Columns to Fit"),
                action: #selector(DataGridViewController.sizeAllColumnsToFitFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Hide Column"),
                action: #selector(DataGridViewController.hideColumnFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Freeze Up to This Column"),
                action: #selector(DataGridViewController.freezeColumnsFromMenu(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Unfreeze Columns"),
                action: #selector(DataGridViewController.unfreezeColumnsFromMenu(_:))
            )
        ])
    }

    private static func autoRefreshSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Auto Refresh"), items: [])
        container.submenu?.delegate = autoRefreshDelegate
        return container
    }

    private static func pageSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Page"), items: [
            MenuItemFactory.item(.firstPage, action: #selector(MainSplitViewController.goToFirstPage(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .previousPage,
                action: #selector(MainSplitViewController.goToPreviousPage(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(.nextPage, action: #selector(MainSplitViewController.goToNextPage(_:)), keyboard: keyboard),
            MenuItemFactory.item(.lastPage, action: #selector(MainSplitViewController.goToLastPage(_:)), keyboard: keyboard)
        ])
    }

    private static func dataFileSeparator() -> NSMenuItem {
        let separator = MenuItemFactory.separator
        separator.identifier = DataFileMenuGroup.separatorIdentifier
        return separator
    }

    // Built last: `DataFileMenuGroup` owns everything from its separator to the end of the menu.
    private static func dataFileItems(keyboard: KeyboardSettings) -> [NSMenuItem] {
        [
            dataFileSeparator(),
            MenuItemFactory.item(
                String(localized: "Insert Row Above"),
                action: #selector(DataFileSplitViewController.dataFileInsertRowAbove(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Insert Row Below"),
                action: #selector(DataFileSplitViewController.dataFileInsertRowBelow(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Add Column…"),
                action: #selector(DataFileSplitViewController.dataFileAddColumn(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Insert Column Left"),
                action: #selector(DataFileSplitViewController.dataFileInsertColumnLeft(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Insert Column Right"),
                action: #selector(DataFileSplitViewController.dataFileInsertColumnRight(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Rename Column…"),
                action: #selector(DataFileSplitViewController.dataFileRenameColumn(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Split Column…"),
                action: #selector(DataFileSplitViewController.dataFileSplitColumn(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Merge Columns…"),
                action: #selector(DataFileSplitViewController.dataFileMergeColumns(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Delete Column"),
                action: #selector(DataFileSplitViewController.dataFileDeleteColumn(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Fill Down"),
                action: #selector(DataFileSplitViewController.dataFileFillDown(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Trim Whitespace"),
                action: #selector(DataFileSplitViewController.dataFileTrimWhitespace(_:))
            ),
            changeCaseSubmenu(),
            MenuItemFactory.item(
                String(localized: "Replace in Column…"),
                action: #selector(DataFileSplitViewController.dataFileReplaceInColumn(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Remove Duplicate Rows…"),
                action: #selector(DataFileSplitViewController.dataFileRemoveDuplicates(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Column Statistics…"),
                action: #selector(DataFileSplitViewController.dataFileShowStatistics(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Search All Columns"),
                action: #selector(DataFileSplitViewController.dataFileSearchAllColumns(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .toggleHeaderRow,
                action: #selector(DataFileSplitViewController.dataFileToggleHeaderRow(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                String(localized: "File Properties…"),
                action: #selector(DataFileSplitViewController.dataFileShowProperties(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Import into Table…"),
                action: #selector(DataFileSplitViewController.dataFileImportIntoTable(_:))
            )
        ]
    }

    private static func changeCaseSubmenu() -> NSMenuItem {
        let item = NSMenuItem(title: String(localized: "Change Case"), action: nil, keyEquivalent: "")
        item.submenu = DataFileColumnMenuBuilder.caseSubmenu(for: nil)
        return item
    }
}
