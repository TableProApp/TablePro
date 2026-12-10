//
//  DataMenuCommandResponding.swift
//  TablePro
//

import AppKit

// Data > Sort Ascending, Sort Descending and Don't Sort. The focused grid answers for the column of its active cell, the
// way the column header's menu does for the clicked column; elsewhere the items dim.
@MainActor
@objc protocol GridSortCommandResponding {
    func sortAscendingByActiveColumn(_ sender: Any?)
    func sortDescendingByActiveColumn(_ sender: Any?)
    func clearSortFromDataMenu(_ sender: Any?)
}

// Data > Delete Rows, answered by the window that holds the rows: a connection window's data grid or a data file.
@MainActor
@objc protocol RowDeleteCommandResponding {
    func deleteSelectedRows(_ sender: Any?)
}
