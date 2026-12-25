//
//  DataGridViewController+HeaderMenu.swift
//  TablePro
//

import AppKit

struct DataGridDisplayFormatChoice {
    let columnID: DataGridColumnID
    let format: ValueDisplayFormat
}

extension DataGridViewController {
    func buildHeaderMenu(for column: DataGridColumn) -> NSMenu? {
        guard let position = model.columns.displayPosition(of: column.id) else { return nil }
        let commands = gridCommands
        let configuration = model.configuration
        let columnID = column.id
        var groups: [[NSMenuItem]] = []

        if configuration.supportsColumnSort {
            var sort = [
                menuItem(String(localized: "Sort Ascending"), #selector(sortAscendingFromMenu(_:)), columnID),
                menuItem(String(localized: "Sort Descending"), #selector(sortDescendingFromMenu(_:)), columnID),
            ]
            if model.store.sortState.isSorting {
                sort.append(menuItem(String(localized: "Don't Sort"), #selector(clearSortFromMenu(_:)), nil))
            }
            groups.append(sort)
        }

        var columnItems: [NSMenuItem] = []
        if model.rowCount > 0 {
            columnItems.append(menuItem(String(localized: "Select Column"), #selector(selectColumnFromMenu(_:)), columnID))
        }
        columnItems.append(menuItem(String(localized: "Copy Column Name"), #selector(copyColumnNameFromMenu(_:)), columnID))
        if model.rowCount > 0 {
            columnItems.append(menuItem(String(localized: "Copy Column Values"), #selector(copyColumnValuesFromMenu(_:)), columnID))
        }
        if commands.canFillColumn(column) {
            columnItems.append(menuItem(String(localized: "Fill Column…"), #selector(fillColumnFromMenu(_:)), columnID))
        }
        if commands.offers(.filterWithColumn) {
            columnItems.append(menuItem(String(localized: "Filter with Column"), #selector(filterWithColumnFromMenu(_:)), columnID))
        }
        if offersValueFilter {
            let filter = model.store.valueFilter
            columnItems.append(menuItem(String(localized: "Filter by Value…"), #selector(filterValuesFromMenu(_:)), columnID))
            if filter.isActive(column: column.dataIndex) {
                columnItems.append(menuItem(String(localized: "Clear Value Filter"), #selector(clearValueFilterFromMenu(_:)), columnID))
            }
            if filter.isActive {
                columnItems.append(menuItem(String(localized: "Clear All Value Filters"), #selector(clearAllValueFiltersFromMenu(_:)), nil))
            }
        }
        if commands.offers(.highlightValues), let highlight = model.actions?.gridHighlightValuesMenuItem(for: column) {
            columnItems.append(highlight)
        }
        if commands.offers(.displayAs), let displayAs = displayAsItem(for: column) {
            columnItems.append(displayAs)
        }
        groups.append(columnItems)

        // Size, wrap, visibility and freezing all lay the columns out, so they are one group (HIG Context menus).
        var layout = [
            menuItem(String(localized: "Size to Fit"), #selector(sizeColumnToFitFromMenu(_:)), columnID),
            menuItem(String(localized: "Size All Columns to Fit"), #selector(sizeAllColumnsToFitFromMenu(_:)), nil),
        ]
        if commands.offers(.wrapText) {
            let wrap = menuItem(String(localized: "Wrap Text"), #selector(toggleWrapText(_:)), nil)
            wrap.state = model.wrapsText ? .on : .off
            layout.append(wrap)
        }
        if commands.offers(.hideColumns) {
            layout.append(menuItem(String(localized: "Hide Column"), #selector(hideColumnFromMenu(_:)), columnID))
            if !model.store.columnLayout.hiddenColumns.isEmpty {
                layout.append(menuItem(String(localized: "Show All Columns"), #selector(showAllColumnsFromMenu(_:)), nil))
            }
        }
        if commands.offers(.freezeColumns) {
            layout += freezeItems(position: position, columnID: columnID)
        }
        groups.append(layout)

        groups.append(model.actions?.gridColumnMenuItems(for: column) ?? [])
        return Self.menu(groups: groups)
    }

    var offersValueFilter: Bool {
        gridCommands.offers(.valueFilter) && model.configuration.supportsValueFilter
    }

    func displayAsItem(for column: DataGridColumn) -> NSMenuItem? {
        let databaseType = model.configuration.traits.databaseType
        let formats = ValueDisplayFormat.applicableFormats(for: column.type, databaseType: databaseType)
        guard formats.count > 1 || schemaRegistryFormat?.isApplicable(to: column.type, databaseType: databaseType) == true else {
            return nil
        }
        let current = model.displayFormat(for: column) ?? .raw
        let submenu = NSMenu()
        for format in formats {
            let item = menuItem(
                format.displayName,
                #selector(setDisplayFormatFromMenu(_:)),
                DataGridDisplayFormatChoice(columnID: column.id, format: format)
            )
            item.state = format == current ? .on : .off
            submenu.addItem(item)
        }
        if ValueDisplayFormat.offersAvro(for: column.type, databaseType: databaseType) {
            if case .avro = current {
                let item = menuItem(
                    current.displayName,
                    #selector(setDisplayFormatFromMenu(_:)),
                    DataGridDisplayFormatChoice(columnID: column.id, format: current)
                )
                item.state = .on
                submenu.addItem(item)
            }
            submenu.addItem(menuItem(String(localized: "Avro Schema…"), #selector(chooseAvroSchemaFromMenu(_:)), column.id))
        }
        if ValueDisplayFormat.offersProtobufSchema(for: column.type, databaseType: databaseType) {
            if case .protobufSchema = current {
                let item = menuItem(
                    current.displayName,
                    #selector(setDisplayFormatFromMenu(_:)),
                    DataGridDisplayFormatChoice(columnID: column.id, format: current)
                )
                item.state = .on
                submenu.addItem(item)
            }
            submenu.addItem(menuItem(String(localized: "Protobuf Schema…"), #selector(chooseProtobufSchemaFromMenu(_:)), column.id))
        }
        if let registry = schemaRegistryFormat, registry.isApplicable(to: column.type, databaseType: databaseType) {
            let item = menuItem(
                registry.displayName,
                #selector(setDisplayFormatFromMenu(_:)),
                DataGridDisplayFormatChoice(columnID: column.id, format: registry)
            )
            item.state = registry == current ? .on : .off
            submenu.addItem(item)
        }
        let item = NSMenuItem(title: String(localized: "Display As"), action: nil, keyEquivalent: "")
        item.submenu = submenu
        return item
    }

    private var schemaRegistryFormat: ValueDisplayFormat? {
        guard let connectionID = model.configuration.traits.connectionScope?.connectionId,
              SchemaRegistryEndpoint.isConfigured(for: connectionID) else { return nil }
        return .schemaRegistry(connectionID: connectionID)
    }

    // Left out when the frozen run would leave too little of the grid to scroll (HIG Context menus: hide, don't dim).
    private func freezeItems(position: Int, columnID: DataGridColumnID) -> [NSMenuItem] {
        var items: [NSMenuItem] = []
        let frozenCount = model.columns.frozenCount
        if offersFreeze(throughDisplayPosition: position) {
            items.append(menuItem(String(localized: "Freeze Up to This Column"), #selector(freezeColumnsFromMenu(_:)), columnID))
        }
        if frozenCount > 0 {
            items.append(menuItem(String(localized: "Unfreeze Columns"), #selector(unfreezeColumnsFromMenu(_:)), nil))
        }
        return items
    }

    private func offersFreeze(throughDisplayPosition position: Int) -> Bool {
        model.columns.frozenCount != position + 1 && canFreezeColumns(throughDisplayPosition: position)
    }

    // MARK: - Data > Column

    // The menu bar's items name no column, so they answer for the active cell's. The header's own items are built only
    // where they apply, and get nil here.
    func validateColumnCommand(_ item: NSValidatedUserInterfaceItem) -> Bool? {
        guard let action = item.action, (item as? NSMenuItem)?.representedObject == nil else { return nil }
        let commands = gridCommands
        switch action {
        case #selector(selectColumnFromMenu(_:)), #selector(copyColumnValuesFromMenu(_:)):
            return activeColumn != nil && model.rowCount > 0
        case #selector(copyColumnNameFromMenu(_:)), #selector(sizeColumnToFitFromMenu(_:)):
            return activeColumn != nil
        case #selector(fillColumnFromMenu(_:)):
            return activeColumn.map { commands.canFillColumn($0) } ?? false
        case #selector(filterWithColumnFromMenu(_:)):
            return activeColumn != nil && commands.offers(.filterWithColumn)
        case #selector(filterValuesFromMenu(_:)):
            return activeColumn != nil && offersValueFilter
        case #selector(clearValueFilterFromMenu(_:)):
            return offersValueFilter && activeColumn.map { model.store.valueFilter.isActive(column: $0.dataIndex) } ?? false
        case #selector(clearAllValueFiltersFromMenu(_:)):
            return offersValueFilter && model.store.valueFilter.isActive
        case #selector(sizeAllColumnsToFitFromMenu(_:)):
            return !model.columns.columns.isEmpty
        case #selector(hideColumnFromMenu(_:)):
            return activeColumn != nil && commands.offers(.hideColumns)
        case #selector(freezeColumnsFromMenu(_:)):
            guard commands.offers(.freezeColumns), let column = activeColumn,
                  let position = model.columns.displayPosition(of: column.id) else { return false }
            return offersFreeze(throughDisplayPosition: position)
        case #selector(unfreezeColumnsFromMenu(_:)):
            return commands.offers(.freezeColumns) && model.columns.frozenCount > 0
        case #selector(revealMaskedValuesFromMenu(_:)):
            return activeColumn.map { model.rows.masks.isMasked($0.dataIndex) } ?? false
        default:
            return nil
        }
    }

    // MARK: - Actions

    static let headerMenuActions: Set<Selector> = [
        #selector(DataGridViewController.sortAscendingFromMenu(_:)),
        #selector(DataGridViewController.sortDescendingFromMenu(_:)),
        #selector(DataGridViewController.clearSortFromMenu(_:)),
        #selector(DataGridViewController.selectColumnFromMenu(_:)),
        #selector(DataGridViewController.copyColumnNameFromMenu(_:)),
        #selector(DataGridViewController.copyColumnValuesFromMenu(_:)),
        #selector(DataGridViewController.fillColumnFromMenu(_:)),
        #selector(DataGridViewController.filterWithColumnFromMenu(_:)),
        #selector(DataGridViewController.filterValuesFromMenu(_:)),
        #selector(DataGridViewController.clearValueFilterFromMenu(_:)),
        #selector(DataGridViewController.clearAllValueFiltersFromMenu(_:)),
        #selector(DataGridViewController.setDisplayFormatFromMenu(_:)),
        #selector(DataGridViewController.chooseAvroSchemaFromMenu(_:)),
        #selector(DataGridViewController.chooseProtobufSchemaFromMenu(_:)),
        #selector(DataGridViewController.sizeColumnToFitFromMenu(_:)),
        #selector(DataGridViewController.sizeAllColumnsToFitFromMenu(_:)),
        #selector(DataGridViewController.toggleWrapText(_:)),
        #selector(DataGridViewController.hideColumnFromMenu(_:)),
        #selector(DataGridViewController.showAllColumnsFromMenu(_:)),
        #selector(DataGridViewController.freezeColumnsFromMenu(_:)),
        #selector(DataGridViewController.unfreezeColumnsFromMenu(_:)),
    ]

    // The column the item was built for, if the result still presents it; the active cell's for the menu bar.
    private func menuColumn(_ sender: Any?) -> DataGridColumn? {
        guard let represented = (sender as? NSMenuItem)?.representedObject else { return activeColumn }
        return (represented as? DataGridColumnID).flatMap { model.columns.column(id: $0) }
    }

    @objc func sortAscendingFromMenu(_ sender: Any?) {
        sort(menuColumn(sender), direction: .ascending)
    }

    @objc func sortDescendingFromMenu(_ sender: Any?) {
        sort(menuColumn(sender), direction: .descending)
    }

    // Replaces the whole sort, stamped as the user's so the app default never writes over it.
    func sort(_ column: DataGridColumn?, direction: SortDirection) {
        guard let column, model.configuration.supportsColumnSort else { return }
        model.setSort(SortState(
            columns: [SortColumn(columnIndex: column.dataIndex, direction: direction, columnName: column.name)],
            source: .user
        ))
    }

    // The user's own empty sort, which keeps the app default from coming back on the next load.
    @objc func clearSortFromMenu(_ sender: Any?) {
        model.setSort(SortState(columns: [], source: .user))
    }

    // Focuses the grid too, so the Copy that usually follows acts on the column.
    @objc func selectColumnFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender),
              let position = model.columns.displayPosition(of: column.id),
              model.rowCount > 0 else { return }
        model.setSelection(GridSelection.column(position, totalRows: model.rowCount))
        mirrorSelection()
        focus()
    }

    @objc func copyColumnNameFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender) else { return }
        ClipboardService.shared.writeText(column.name)
    }

    @objc func copyColumnValuesFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender) else { return }
        gridCommands.copyColumnValues(column)
    }

    @objc func fillColumnFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender) else { return }
        presentFillColumn(for: column)
    }

    @objc func filterWithColumnFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender) else { return }
        model.actions?.gridFilterWithColumn(column)
    }

    @objc func filterValuesFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender) else { return }
        presentValueFilter(for: column)
    }

    @objc func clearValueFilterFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender) else { return }
        applyValueFilter(nil, to: column)
    }

    @objc func clearAllValueFiltersFromMenu(_ sender: Any?) {
        clearAllValueFilters()
    }

    // Only a value filter can renumber rows on a format change, so only then does the owner confirm it.
    @objc func setDisplayFormatFromMenu(_ sender: Any?) {
        guard let choice = (sender as? NSMenuItem)?.representedObject as? DataGridDisplayFormatChoice else { return }
        setDisplayFormat(choice.format, columnID: choice.columnID)
    }

    private func setDisplayFormat(_ format: ValueDisplayFormat, columnID: DataGridColumnID) {
        guard model.columns.column(id: columnID) != nil else { return }
        let epoch = adoptionEpoch
        let apply: @MainActor () -> Void = { [weak self] in
            guard let self, self.isCurrentAdoption(epoch), let column = self.model.columns.column(id: columnID) else { return }
            self.model.setDisplayFormat(format, for: column)
        }
        guard model.store.valueFilter.isActive, let actions = model.actions else {
            apply()
            return
        }
        actions.gridConfirmDisplayOrderChange(then: apply)
    }

    // The schema is copied in, so the column still decodes after the file moves.
    @objc func chooseAvroSchemaFromMenu(_ sender: Any?) {
        guard let columnID = menuColumn(sender)?.id, let window = view.window else { return }
        let epoch = adoptionEpoch
        Task { @MainActor [weak self] in
            guard let text = await AvroSchemaFilePanel.chooseSchemaText(in: window) else { return }
            guard let self, self.isCurrentAdoption(epoch) else { return }
            do {
                self.setDisplayFormat(.avro(schemaID: try AvroSchemaStore.shared.add(text)), columnID: columnID)
            } catch {
                AlertHelper.showError(error, title: String(localized: "Couldn't Use the Avro Schema"), window: window)
            }
        }
    }

    @objc func chooseProtobufSchemaFromMenu(_ sender: Any?) {
        guard let columnID = menuColumn(sender)?.id, let window = view.window else { return }
        let epoch = adoptionEpoch
        Task { @MainActor [weak self] in
            guard let choice = await ProtobufSchemaFilePanel.chooseSchema(in: window) else { return }
            guard let self, self.isCurrentAdoption(epoch) else { return }
            do {
                let schemaID = try ProtobufSchemaStore.shared.add(choice.contents)
                self.setDisplayFormat(.protobufSchema(schemaID: schemaID, message: choice.message), columnID: columnID)
            } catch {
                AlertHelper.showError(error, title: String(localized: "Couldn't Use the Protobuf Schema"), window: window)
            }
        }
    }

    @objc func sizeColumnToFitFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender) else { return }
        sizeColumnToFit(column)
    }

    @objc func sizeAllColumnsToFitFromMenu(_ sender: Any?) {
        sizeAllColumnsToFit()
    }

    @objc func hideColumnFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender) else { return }
        model.actions?.gridHideColumn(column)
    }

    @objc func showAllColumnsFromMenu(_ sender: Any?) {
        model.actions?.gridShowAllColumns()
    }

    @objc func freezeColumnsFromMenu(_ sender: Any?) {
        guard let column = menuColumn(sender),
              let position = model.columns.displayPosition(of: column.id),
              canFreezeColumns(throughDisplayPosition: position) else { return }
        model.updateColumnLayout { $0.frozenColumnCount = position + 1 }
    }

    @objc func unfreezeColumnsFromMenu(_ sender: Any?) {
        model.updateColumnLayout { $0.frozenColumnCount = 0 }
    }

    // Data > Column's; the header's own item comes from the owner, which alone knows the tab.
    @objc func revealMaskedValuesFromMenu(_ sender: Any?) {
        model.actions?.gridRevealMaskedValues()
    }
}
