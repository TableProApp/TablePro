//
//  DataGridViewController+CommandResponders.swift
//  TablePro
//

import AppKit

// The focused grid answers the Copy Special and Set Value commands itself, so they work in every window (interaction 8).
extension DataGridViewController: GridCopyCommandResponding {
    func copyCellValue(_ sender: Any?) {
        let commands = gridCommands
        guard let cell = commands.focusCell(commandScope(for: sender)) else { return }
        commands.copyCellValue(cell)
    }

    func copyRowsAsCsv(_ sender: Any?) {
        copyRows(sender, as: .csv)
    }

    func copyRowsAsCsvWithHeaders(_ sender: Any?) {
        copyRows(sender, as: .csvWithHeaders)
    }

    func copyRowsAsMarkdown(_ sender: Any?) {
        copyRows(sender, as: .markdown)
    }

    func copyRowsAsInClause(_ sender: Any?) {
        guard model.configuration.appliesRowCopyFormat else { return }
        gridCommands.copyRowsAsInClause(commandScope(for: sender))
    }

    func copyRowsAsInsertStatements(_ sender: Any?) {
        guard model.configuration.appliesRowCopyFormat else { return }
        gridCommands.copyRowsAsStatements(commandScope(for: sender), update: false)
    }

    func copyRowsAsUpdateStatements(_ sender: Any?) {
        guard model.configuration.appliesRowCopyFormat else { return }
        gridCommands.copyRowsAsStatements(commandScope(for: sender), update: true)
    }

    // Structure grids list definitions, so only Copy Rows and the formats their owner writes apply to them.
    private func copyRows(_ sender: Any?, as format: RowCopyFormat) {
        guard format == .rows || model.configuration.appliesRowCopyFormat else {
            if let form = DataGridDefinitionCopy(format) {
                copyDefinitions(sender, as: form)
            }
            return
        }
        gridCommands.copyRows(commandScope(for: sender), as: format)
    }
}

extension DataGridViewController: DefinitionCopyCommandResponding {
    func copyDefinitionNames(_ sender: Any?) {
        copyDefinitions(sender, as: .names)
    }

    func copyDefinitionStatements(_ sender: Any?) {
        copyDefinitions(sender, as: .statements)
    }

    func canCopyDefinitions(_ scope: DataGridCommandScope, as form: DataGridDefinitionCopy) -> Bool {
        let commands = gridCommands
        return commands.canCopy(scope) && model.actions?.gridCanCopyDefinitions(commands.rowIDs(scope), as: form) == true
    }

    func canCopyRows(_ scope: DataGridCommandScope, as format: RowCopyFormat) -> Bool {
        guard !model.configuration.appliesRowCopyFormat else { return gridCommands.canCopy(scope) }
        return DataGridDefinitionCopy(format).map { canCopyDefinitions(scope, as: $0) } ?? false
    }

    private func copyDefinitions(_ sender: Any?, as form: DataGridDefinitionCopy) {
        let scope = commandScope(for: sender)
        guard canCopyDefinitions(scope, as: form) else { return }
        model.actions?.gridCopyDefinitions(gridCommands.rowIDs(scope), as: form)
    }
}

extension DataGridViewController: GridRowCopyCommandResponding {
    func copySelectedRows(_ sender: Any?) {
        copyRows(sender, as: .rows)
    }

    func copyRowsWithHeaders(_ sender: Any?) {
        copyRows(sender, as: .rowsWithHeaders)
    }

    func copyRowsAsJson(_ sender: Any?) {
        copyRows(sender, as: .json)
    }
}

extension DataGridViewController: SetValueCommandResponding {
    func setValueEmpty(_ sender: Any?) {
        applySetValue(.empty, sender: sender)
    }

    func setValueNull(_ sender: Any?) {
        applySetValue(.null, sender: sender)
    }

    func setValueDefault(_ sender: Any?) {
        applySetValue(.defaultValue, sender: sender)
    }

    func generateUUIDv4(_ sender: Any?) {
        applySetValue(.uuid(.v4), sender: sender)
    }

    func generateUUIDv7(_ sender: Any?) {
        applySetValue(.uuid(.v7), sender: sender)
    }

    // A window with its own command (a whole data file) runs it instead; the sheet otherwise names how many cells it sets.
    func setCellsToValue(_ sender: Any?) {
        let commands = gridCommands
        let targets = commands.cells(commandScope(for: sender))
        guard !targets.isEmpty, commitCellEditing() else { return }
        if model.actions?.gridSetCellsToValue(targets.map { (rowID: $0.rowID, column: $0.column) }) == true { return }
        let cells = targets.filter { commands.typingCanEdit($0) }
        guard let window = view.window,
              let request = commands.setValueRequest(cells: cells, targetCount: targets.count) else { return }
        let records = DataGridCellRecords(cells, in: model)
        let epoch = adoptionEpoch
        SetValueSheetPresenter.present(request, on: window) { [weak self] choice, text in
            self?.confirmSetValue(choice, text: text, records: records, epoch: epoch)
        }
    }

    // The sheet's Set, lifted out so a test can drive it: the records are read again, and a tab switch drops it.
    func confirmSetValue(_ choice: SetValueChoice, text: String, records: DataGridCellRecords, epoch: Int) {
        guard isCurrentAdoption(epoch) else { return }
        guard let current = records.current(in: model) else {
            NSSound.beep()
            return
        }
        let commands = gridCommands
        if let command = choice.command {
            commands.applySetValue(command, to: current)
        } else {
            commands.applyEnteredText(text, to: current.filter { commands.typingCanEdit($0) })
        }
    }

    private func applySetValue(_ command: SetValueCommand, sender: Any?) {
        let commands = gridCommands
        let cells = commands.cells(commandScope(for: sender))
        guard !cells.isEmpty else { return }
        // The command replaces the inline draft of a cell it writes: no extra undo step, and a refused draft cannot block it.
        if let session = editingState.session,
           let target = cells.first(where: { $0.rowID == session.target.rowID && $0.column.id == session.target.columnID }),
           commands.isSetValueOffered(command, for: [target]) {
            switch session.editor {
            case .field:
                finishFieldEditing(commit: false)
            case .textPopover:
                finishTextPopover(.cancel)
            }
        }
        guard commitCellEditing() else { return }
        commands.applySetValue(command, to: cells)
    }

    static func setValueCommand(for action: Selector) -> SetValueCommand? {
        switch action {
        case #selector(SetValueCommandResponding.setValueEmpty(_:)): SetValueCommand.empty
        case #selector(SetValueCommandResponding.setValueNull(_:)): SetValueCommand.null
        case #selector(SetValueCommandResponding.setValueDefault(_:)): SetValueCommand.defaultValue
        case #selector(SetValueCommandResponding.generateUUIDv4(_:)): SetValueCommand.uuid(.v4)
        case #selector(SetValueCommandResponding.generateUUIDv7(_:)): SetValueCommand.uuid(.v7)
        default: nil
        }
    }
}

// The focused grid opens its own find bar, so Find reaches a query result, a Structure list or any other grid
// before the window hands the command to its editor.
extension DataGridViewController {
    @objc func performFind(_ sender: Any?) {
        model.showFind()
    }

    @objc func performFindAndReplace(_ sender: Any?) {
        model.showFind(replace: true)
    }

    @objc func useSelectionForFind(_ sender: Any?) {
        model.useSelectionForFind()
    }

    @objc func findNext(_ sender: Any?) {
        model.findNext()
    }

    @objc func findPrevious(_ sender: Any?) {
        model.findPrevious()
    }

    func validateFindCommand(_ item: NSValidatedUserInterfaceItem) -> Bool? {
        switch item.action {
        case #selector(performFind(_:)), #selector(performFindAndReplace(_:)):
            true
        case #selector(useSelectionForFind(_:)):
            model.selection.activeCell != nil
        case #selector(findNext(_:)), #selector(findPrevious(_:)):
            model.find.isVisible && model.hasFindTerm
        default:
            nil
        }
    }
}

extension DataGridViewController {
    // A key column takes no fill; the sheet says how many loaded rows it sets.
    func presentFillColumn(for column: DataGridColumn) {
        let commands = gridCommands
        guard let window = view.window, commitCellEditing(), let request = commands.fillRequest(column: column) else { return }
        let columnID = column.id
        let epoch = adoptionEpoch
        SetValueSheetPresenter.present(request, on: window) { [weak self] choice, text in
            let fill: FillColumnChoice
            switch choice {
            case .value, .defaultValue: fill = .value
            case .null: fill = .null
            case .uuid(let version): fill = .uuid(version)
            }
            self?.confirmFillColumn(columnID: columnID, choice: fill, text: text, epoch: epoch)
        }
    }

    // The sheet's confirm, lifted out so a test can drive it: a tab switch bumped the epoch, so a confirm from the outgoing model drops.
    func confirmFillColumn(columnID: DataGridColumnID, choice: FillColumnChoice, text: String, epoch: Int) {
        guard isCurrentAdoption(epoch), let current = model.columns.column(id: columnID) else { return }
        let commands = gridCommands
        guard let content = commands.fillColumnContent(choice: choice, text: text, column: current) else {
            NSSound.beep()
            return
        }
        commands.applyFillColumn(current, content: content)
    }
}

extension DataGridViewController: GridSortCommandResponding {
    func sortAscendingByActiveColumn(_ sender: Any?) {
        sort(activeSortColumn, direction: .ascending)
    }

    func sortDescendingByActiveColumn(_ sender: Any?) {
        sort(activeSortColumn, direction: .descending)
    }

    func clearSortFromDataMenu(_ sender: Any?) {
        clearSortFromMenu(sender)
    }

    // A row selection names no column, so the menu bar's column commands need a cell or a column picked.
    var activeColumn: DataGridColumn? {
        guard !model.selection.picksRows, let position = model.selection.activeCell?.displayColumn else { return nil }
        return model.columns.column(at: position)
    }

    var activeSortColumn: DataGridColumn? {
        model.configuration.supportsColumnSort ? activeColumn : nil
    }

    // On for the direction the active column already sorts in, as the header's arrow shows.
    func sortMenuState(for direction: SortDirection) -> NSControl.StateValue {
        guard let column = activeSortColumn, let primary = model.store.sortState.columns.first,
              primary.columnIndex == column.dataIndex, primary.direction == direction else { return .off }
        return .on
    }
}
