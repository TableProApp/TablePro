//
//  DataGridViewController+TypedEditors.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProPluginKit
import TableProSQLQuoting

extension DataGridViewController {
    // MARK: - Chevron

    func openChevronEditor(for target: DataGridEditTarget) {
        guard let cell = editCell(for: target) else { return }
        openChevronEditor(at: cell.coord)
    }

    func openChevronEditor(at coord: GridCoord) {
        guard model.configuration.isEditable, let cell = editCell(at: coord), !isRowDeleted(cell.row.id) else { return }
        guard model.isColumnWritable(cell.column) else {
            refuseEdit(of: cell.column)
            return
        }
        let target = cell.target
        guard loadsUnloadedValue(of: cell, then: { $0.openChevronEditor(for: target) }) else { return }
        guard let editor = chevronEditor(for: cell) else { return }
        present(editor, for: cell)
    }

    // What the chevron opens on a cell the grid can write; nil where the column has no typed editor.
    func chevronEditor(for cell: DataGridEditCell) -> DataGridChevronEditor? {
        let configuration = model.configuration
        let dataIndex = cell.column.dataIndex
        if configuration.dropdownColumns?.contains(dataIndex) == true {
            return dropdownOptions(for: cell) == nil ? nil : .dropdown
        }
        if configuration.typePickerColumns?.contains(dataIndex) == true { return .typePicker }
        guard let columnType = cell.column.type else { return nil }
        let allowedValues = model.rows.columnEnumValues[cell.column.name] ?? []
        if columnType.isBooleanType { return .boolean }
        if columnType.supportsElementEditing { return listsArrayElements(cell, columnType: columnType) ? .array : .inlineText }
        if columnType.isVectorType {
            if cell.value.asBytes != nil { return .blob }
            return cell.value.asText.map(VectorLiteral.isVectorText) == true ? .vector : .inlineText
        }
        if !allowedValues.isEmpty { return columnType.isSetType ? .set : .enumeration }
        if columnType.isJsonType { return .json }
        if columnType.isBlobType { return .blob }
        if columnType.isDateType { return opensDatePicker(cell.value.asText) ? .datePicker : .inlineText }
        if columnType.isEnumOrSetType { return .inlineText }
        return nil
    }

    func present(_ editor: DataGridChevronEditor, for cell: DataGridEditCell) {
        switch editor {
        case .dropdown, .boolean:
            showDropdownMenu(for: cell)
        case .typePicker:
            showTypePicker(for: cell)
        case .array:
            showArrayEditor(for: cell)
        case .vector:
            showVectorPopover(for: cell, isEditable: textEditableValue(of: cell) != nil)
        case .set:
            showSetPopover(for: cell, allowedValues: model.rows.columnEnumValues[cell.column.name] ?? [])
        case .enumeration:
            showEnumMenu(for: cell, allowedValues: model.rows.columnEnumValues[cell.column.name] ?? [])
        case .json:
            showJSONEditor(for: cell)
        case .blob:
            showBlobPopover(for: cell, isEditable: true)
        case .datePicker:
            guard let columnType = cell.column.type else { return }
            showDateTimePicker(for: cell, columnType: columnType)
        case .inlineText:
            beginTextEditing(cell)
        }
    }

    // The column, then its type as the server names it, as the inspector does.
    func editorHeading(for cell: DataGridEditCell, zone: TimeZone? = nil) -> PopoverEditorHeading {
        PopoverEditorHeading(
            column: cell.column.name,
            detail: PopoverEditorHeading.detail(type: cell.column.type?.serverName, zone: zone)
        )
    }

    // "orders, row 3": where a value window's value came from, numbered as the grid numbers its rows.
    func valueWindowSubtitle(for cell: DataGridEditCell) -> String? {
        SecondaryWindowShell.locationSubtitle(
            table: ValueEditOrigin.tableName(of: model.configuration.recordTable),
            row: model.rowNumber(atDisplayRow: cell.coord.row) ?? cell.coord.row + 1
        )
    }

    // MARK: - Commit closures

    // Never a display position: an open editor outlives a filter or a sort (interaction 5).
    func enteredTextCommit(for cell: DataGridEditCell) -> (String?) -> Void {
        let target = cell.target
        return { [weak self, weak model = self.model] text in
            Self.commitEnteredText(text, to: target, in: model)
            self?.refreshHeldRows()
        }
    }

    // A typed popover's draft, staged by the same path its Done takes. Escape and Cancel leave it unstaged.
    func typedEditSession(
        for cell: DataGridEditCell,
        value: String?,
        format: ValueEditSession.Format = .text,
        accepts: ((String) -> Bool)? = nil,
        entering: @escaping (String) -> PluginCellValue? = { .text($0) }
    ) -> ValueEditSession {
        let target = cell.target
        let stage: (String) -> ValueStageResult = { [weak self, weak model = self.model] draft in
            guard let model, model.rows.row(withID: target.rowID) != nil else { return .rowGone }
            let outcome: DataGridCommitOutcome
            switch entering(draft) {
            case .bytes(let data)?:
                outcome = Self.commitValue(.bytes(data), to: target, in: model) ? .committed : .refused
            case .text(let text)?:
                outcome = Self.stageEnteredText(text, to: target, in: model)
            case .null?:
                outcome = Self.stageEnteredText(nil, to: target, in: model)
            case nil:
                return .staged
            }
            self?.refreshHeldRows()
            return outcome == .refused ? .refused : .staged
        }
        return ValueEditSession(value: value, format: format, stage: stage, accepts: accepts)
    }

    func valueCommit(for cell: DataGridEditCell) -> (PluginCellValue) -> Void {
        let target = cell.target
        return { [weak self, weak model = self.model] value in
            Self.commitValue(value, to: target, in: model)
            self?.refreshHeldRows()
        }
    }

    // MARK: - Menus

    // nil on a dropdown column whose owner has no list for this row.
    func dropdownOptions(for cell: DataGridEditCell) -> (options: [GridMenuOption], isOwnerList: Bool)? {
        let configuration = model.configuration
        let dataIndex = cell.column.dataIndex
        // A list that depends on the row cannot live in a dictionary keyed by column.
        if let custom = model.dataSource?.gridMenuOptions(for: cell.row.id, column: cell.column)
            ?? configuration.customDropdownOptions?[dataIndex] {
            return (custom, true)
        }
        if configuration.dropdownColumns?.contains(dataIndex) == true { return nil }
        return (GridMenuOption.values(configuration.traits.usesTrueFalseBooleans ? ["true", "false"] : ["1", "0"]), false)
    }

    func showDropdownMenu(for cell: DataGridEditCell) {
        reveal(row: cell.coord.row, displayColumn: cell.coord.displayColumn)
        guard let frame = cellFrame(of: cell.coord) else { return }
        let current = cell.value.asText
        guard let (options, isOwnerList) = dropdownOptions(for: cell) else { return }

        let commit = enteredTextCommit(for: cell)
        let target = cell.target
        let menu = NSMenu()
        for option in options {
            switch option {
            case .sectionHeader(let title):
                menu.addItem(NSMenuItem.sectionHeaderCompat(title: title))
            case .value(let title, let sql):
                menu.addItem(DataGridMenuAction.item(title, state: sql == current ? .on : .off) { commit(sql) })
            case .clear(let title):
                menu.addItem(DataGridMenuAction.item(title, state: current == nil ? .on : .off) { commit(nil) })
            case .custom(let title):
                menu.addItem(DataGridMenuAction.item(title) { [weak self] in
                    guard let self, let cell = self.editCell(for: target) else { return }
                    self.showCustomValuePopover(for: cell)
                })
            }
        }
        let isNullable = model.rows.columnNullable[cell.column.name] ?? true
        if isNullable, !isOwnerList {
            menu.addItem(.separator())
            menu.addItem(DataGridMenuAction.item(String(localized: "NULL"), state: current == nil ? .on : .off) { commit(nil) })
        }
        menu.popUp(positioning: nil, at: NSPoint(x: frame.rect.minX, y: frame.rect.maxY), in: frame.pane.tableView)
    }

    func showEnumMenu(for cell: DataGridEditCell, allowedValues: [String]) {
        reveal(row: cell.coord.row, displayColumn: cell.coord.displayColumn)
        guard let frame = cellFrame(of: cell.coord) else { return }
        let rows = model.rows
        let name = cell.column.name
        // A string default arrives as the SQL after DEFAULT, quoted; the picker matches unquoted tokens.
        let storedDefault = rows.columnDefaults[name] ?? nil
        let defaultValue = storedDefault.flatMap { SQLQuoting.decodedStringLiteral($0) } ?? storedDefault
        let commit = enteredTextCommit(for: cell)
        EnumMenuPicker.presentEnum(
            relativeTo: frame.rect,
            in: frame.pane.tableView,
            allowedValues: allowedValues,
            currentValue: cell.value.asText,
            isNullable: rows.columnNullable[name] ?? true,
            defaultValue: defaultValue
        ) { commit($0) }
    }

    // MARK: - Popovers

    func showSetPopover(for cell: DataGridEditCell, allowedValues: [String]) {
        let stored = cell.value.asText
        let heading = editorHeading(for: cell)
        let session = typedEditSession(for: cell, value: stored)
        presentTypedPopover(for: cell, edits: true, session: session) { dismiss in
            SetPopoverContentView(
                heading: heading,
                allowedValues: allowedValues,
                value: stored,
                onCommit: { text in
                    session.draft = text
                    session.commit()
                },
                onDismiss: {
                    session.cancel()
                    dismiss()
                },
                onDraftChange: { session.draft = $0 }
            )
        }
    }

    func showCustomValuePopover(for cell: DataGridEditCell) {
        let escape = stringLiteralEscaper()
        let prefix = SQLStringLiteralPrefix.forDatabaseType(editingDatabaseType)
        let current = cell.value.asText ?? ""
        let heading = PopoverEditorHeading(column: cell.column.name)
        // An empty expression is no value, so it stages nothing.
        let session = typedEditSession(for: cell, value: current, entering: { $0.isEmpty ? nil : .text($0) })
        presentTypedPopover(for: cell, edits: true, session: session) { dismiss in
            CustomValueContentView(
                heading: heading,
                initialValue: current,
                escapeStringLiteral: escape,
                stringLiteralPrefix: prefix,
                onCommit: { sql in
                    session.draft = sql
                    session.commit()
                },
                onDismiss: {
                    session.cancel()
                    dismiss()
                },
                onDraftChange: { session.draft = $0 }
            )
        }
    }

    func showTypePicker(for cell: DataGridEditCell) {
        let commit = enteredTextCommit(for: cell)
        let databaseType = editingDatabaseType ?? .mysql
        let scope = userDefinedTypeScope
        let current = cell.value.asText ?? ""
        // The cell's own column is Type, whose value type says nothing: the column's current type is the detail.
        let heading = PopoverEditorHeading(column: cell.column.name, detail: current)
        presentTypedPopover(for: cell, edits: true) { dismiss in
            UserDefinedTypeAwarePicker(scope: scope) { userDefinedTypes in
                TypePickerContentView(
                    heading: heading,
                    databaseType: databaseType,
                    currentValue: current,
                    userDefinedTypes: userDefinedTypes,
                    onCommit: { commit($0) },
                    onDismiss: dismiss
                )
            }
        }
    }

    // A date control has no unreadable state: a value the parser rejects keeps the text editor.
    func opensDatePicker(_ value: String?) -> Bool {
        guard let value, !value.trimmingCharacters(in: .whitespaces).isEmpty else { return true }
        return DatabaseDateParser.parse(value) != nil
    }

    func showDateTimePicker(for cell: DataGridEditCell, columnType: ColumnType) {
        let stored = cell.value.asText
        let parsed = DatabaseDateParser.parse(stored)
        // A fraction near one second rounds up, which would open past the stored value.
        let initialDate = parsed?.wholeSecond ?? Date()
        let timeZone = parsed?.timeZone ?? DateEditingService.defaultTimeZone
        let components = DateEditingService.components(for: columnType)
        let session = typedEditSession(for: cell, value: stored)
        // The date it opened on writes nothing back, so a value whose text the formatter would change stays as stored.
        let draft: (Date) -> String = { picked in
            guard picked != initialDate else { return session.staged }
            return parsed.map { DateEditingService.string(from: picked, like: $0, offered: components) }
                ?? DateEditingService.defaultString(from: picked, columnType: columnType)
        }
        // A value with no offset names a wall clock, not an instant, so only a value that carries its zone names one.
        let heading = editorHeading(for: cell, zone: parsed?.carriesItsOwnZone == true ? timeZone : nil)
        presentTypedPopover(for: cell, edits: true, session: session) { dismiss in
            DateTimePickerContentView(
                initialDate: initialDate,
                heading: heading,
                components: components,
                timeZone: timeZone,
                onCommit: { picked in
                    session.draft = draft(picked)
                    session.commit()
                },
                onDismiss: {
                    session.cancel()
                    dismiss()
                },
                onDraftChange: { session.draft = draft($0) }
            )
        }
    }

    func listsArrayElements(_ cell: DataGridEditCell, columnType: ColumnType) -> Bool {
        guard !cell.value.isNull else { return true }
        return PostgresArrayLiteralCodec.parse(cell.value.asText ?? "", delimiter: PostgresArrayDelimiter.forColumn(columnType)) != nil
    }

    func showArrayEditor(for cell: DataGridEditCell) {
        guard let columnType = cell.column.type else { return }
        let delimiter = PostgresArrayDelimiter.forColumn(columnType)
        let value = cell.value
        let literal: String?
        if value.isNull {
            literal = nil
        } else {
            let stored = value.asText ?? ""
            guard PostgresArrayLiteralCodec.parse(stored, delimiter: delimiter) != nil else {
                beginTextEditing(cell)
                return
            }
            literal = stored
        }
        let rows = model.rows
        let name = cell.column.name
        let allowedValues = rows.columnEnumValues[name] ?? []
        let isNullable = rows.columnNullable[name] ?? true
        let elementEditor = columnType.arrayElementEditor ?? .scalar
        let commit = enteredTextCommit(for: cell)
        let heading = editorHeading(for: cell)
        presentTypedPopover(for: cell, edits: true, behavior: .applicationDefined) { dismiss in
            ArrayValueEditorView(
                literal: literal,
                heading: heading,
                allowedValues: allowedValues,
                isNullable: isNullable,
                delimiter: delimiter,
                elementEditor: elementEditor,
                onEditedChange: { [weak self] in self?.editingState.typedPopoverHoldsOwnDraft = $0 },
                onCommit: { commit($0) },
                onDismiss: dismiss
            )
        }
    }

    func showVectorPopover(for cell: DataGridEditCell, isEditable: Bool) {
        guard let literal = cell.value.asText, VectorLiteral.isVectorText(literal) else {
            if isEditable { beginTextEditing(cell) }
            return
        }
        let commit = enteredTextCommit(for: cell)
        let expectedDimensions = cell.column.type?.vectorDimensions
        presentTypedPopover(
            for: cell,
            edits: isEditable,
            behavior: isEditable ? .applicationDefined : .semitransient
        ) { dismiss in
            VectorValueView(
                literal: literal,
                expectedDimensions: expectedDimensions,
                isEditable: isEditable,
                onEditedChange: { [weak self] in self?.editingState.typedPopoverHoldsOwnDraft = $0 },
                onCommit: { commit($0) },
                onDismiss: dismiss
            )
        }
    }

    func showSvgPopover(for cell: DataGridEditCell, isEditable: Bool) {
        let value = cell.value.asText ?? ""
        let name = cell.column.name
        let heading = editorHeading(for: cell)
        let subtitle = valueWindowSubtitle(for: cell)
        let session = isEditable ? typedEditSession(for: cell, value: value) : nil
        let detach: () -> NSWindow? = {
            session?.commit()
            return CellImageWindowController.open(
                data: Data((session?.draft ?? value).utf8),
                format: .svg,
                sourceKind: .markup,
                columnName: name,
                subtitle: subtitle,
                ordersFront: false
            ).window
        }
        presentTypedPopover(for: cell, edits: isEditable, session: session, detach: detach) { dismiss in
            SvgViewerContentView(
                initialValue: value,
                heading: heading,
                session: session,
                onDismiss: dismiss,
                onOpenInWindow: { text in
                    dismiss()
                    CellImageWindowController.open(
                        data: Data(text.utf8),
                        format: .svg,
                        sourceKind: .markup,
                        columnName: name,
                        subtitle: subtitle
                    )
                }
            )
        }
    }

    func showJSONEditor(for cell: DataGridEditCell) {
        let current = cell.value.asText
        let name = cell.column.name
        let held = heldRow(cell)
        let heading = editorHeading(for: cell)
        let subtitle = valueWindowSubtitle(for: cell)
        let session = typedEditSession(for: cell, value: current, format: .json, entering: {
            .text(JsonReindenter.staged($0, keepingLayoutOf: current))
        })
        let spill: (String) -> Void = { [weak self] text in
            self?.popOutJSONEditor(text: text, baseline: current, columnName: name, subtitle: subtitle, held: held)
        }
        let detach: () -> NSWindow? = { [weak self] in
            let text = session.draft
            session.cancel()
            return self?.popOutJSONEditor(
                text: text,
                baseline: current,
                columnName: name,
                subtitle: subtitle,
                held: held,
                ordersFront: false
            )
        }
        presentTypedPopover(for: cell, edits: true, session: session, spill: spill, detach: detach) { dismiss in
            JSONEditorContentView(
                session: session,
                heading: heading,
                onDismiss: dismiss,
                onOpenInWindow: { text in
                    session.cancel()
                    dismiss()
                    spill(text)
                }
            )
        }
    }

    // The popover's text can hold an edit nothing staged yet, so the window opens already Edited over the stored value.
    @discardableResult
    func popOutJSONEditor(
        text: String,
        baseline: String?,
        columnName: String,
        subtitle: String?,
        held: DataGridHeldRow,
        ordersFront: Bool = true
    ) -> NSWindow? {
        releasePoppedOutEditor()
        let session = ValueEditSession(
            value: baseline,
            draft: text,
            format: .json,
            stage: poppedOutStager(for: held.target, format: .json)
        )
        let controller = JSONViewerWindowController.open(
            session: session,
            columnName: columnName,
            subtitle: subtitle,
            ordersFront: ordersFront
        )
        adoptPoppedOutEditor(controller, session: session, row: held)
        return controller.window
    }

    // Staged against what the cell holds now, which an earlier Command-S may have changed, so a layout-only change
    // writes nothing.
    func poppedOutStager(for target: DataGridEditTarget, format: ValueEditSession.Format = .json) -> (String) -> ValueStageResult {
        { [weak self, weak model = self.model] text in
            // A presentation can name another table after the rows reloaded, so the origin is checked here too.
            guard let self, let model,
                  editingState.poppedOutOrigin == ValueEditOrigin(table: model.configuration.recordTable, columns: model.rows.columns),
                  let row = model.rows.row(withID: target.rowID),
                  let column = model.columns.column(id: target.columnID) else { return .rowGone }
            let baseline = row[column.dataIndex].asText
            let value: String?
            switch format {
            case .json:
                value = JSONViewerWindowController.valueToCommit(saved: text, baseline: baseline)
            case .text:
                value = text == (baseline ?? "") ? nil : text
            }
            guard let value else { return .staged }
            guard Self.stageEnteredText(value, to: target, in: model) != .refused else { return .refused }
            refreshHeldRows()
            return .staged
        }
    }

    func showJSONViewer(for cell: DataGridEditCell) {
        let current = cell.value.asText
        let name = cell.column.name
        let heading = editorHeading(for: cell)
        let subtitle = valueWindowSubtitle(for: cell)
        let openWindow: (String?, Bool) -> NSWindow? = { text, ordersFront in
            JSONViewerWindowController.open(
                session: ValueEditSession(value: text, format: .json, stage: nil),
                columnName: name,
                subtitle: subtitle,
                ordersFront: ordersFront
            ).window
        }
        presentTypedPopover(for: cell, edits: false, detach: { openWindow(current, false) }) { dismiss in
            JSONViewerContentView(
                initialValue: current,
                heading: heading,
                onOpenInWindow: { text in
                    dismiss()
                    _ = openWindow(text, true)
                }
            )
        }
    }

    func showPhpViewer(for cell: DataGridEditCell) {
        let current = cell.value.asText
        let name = cell.column.name
        let heading = editorHeading(for: cell)
        let subtitle = valueWindowSubtitle(for: cell)
        let detach: () -> NSWindow? = {
            PhpViewerWindowController.open(text: current, columnName: name, subtitle: subtitle, ordersFront: false)
        }
        presentTypedPopover(for: cell, edits: false, detach: detach) { dismiss in
            PhpViewerContentView(
                initialValue: current,
                heading: heading,
                onOpenInWindow: { text in
                    dismiss()
                    PhpViewerWindowController.open(text: text, columnName: name, subtitle: subtitle)
                }
            )
        }
    }

    func showBinaryValueViewer(for cell: DataGridEditCell, format: BinaryValueFormat) {
        let data: Data
        switch cell.value {
        case .null: return
        case .bytes(let bytes): data = bytes
        case .text(let text):
            let holdsBytes = BinaryValueBytes.holdsBytes(columnType: cell.column.type)
            data = BinaryValueBytes.data(of: text, holdsBytes: holdsBytes) ?? text.storedBytes
        }
        let name = cell.column.name
        let heading = editorHeading(for: cell)
        let subtitle = valueWindowSubtitle(for: cell)
        let detach: () -> NSWindow? = {
            BinaryValueViewerWindowController.open(
                data: data,
                format: format,
                columnName: name,
                subtitle: subtitle,
                ordersFront: false
            )
        }
        presentTypedPopover(for: cell, edits: false, detach: detach) { dismiss in
            PopoverEditorShell(heading, onOpenInWindow: {
                dismiss()
                BinaryValueViewerWindowController.open(data: data, format: format, columnName: name, subtitle: subtitle)
            }) {
                BinaryValueViewerView(data: data, format: format)
            }
            .frame(width: 560)
            .frame(minHeight: 200, idealHeight: 360, maxHeight: 480)
        }
    }

    func showBlobPopover(for cell: DataGridEditCell, isEditable: Bool) {
        let current = blobText(of: cell.value)
        let image = model.displayFormat(for: cell.column) == .raw ? nil : blobImage(of: cell.value)
        let name = cell.column.name
        let heading = editorHeading(for: cell)
        let subtitle = valueWindowSubtitle(for: cell)
        let session = isEditable ? hexEditSession(for: cell, current: current) : nil
        // What the hex holds now, so a window opened after an edit shows the edited picture.
        let currentImage: (CellImageValue) -> CellImageValue = { image in
            guard let session, let raw = BlobFormattingService.shared.parseHex(session.draft),
                  let data = raw.data(using: .isoLatin1), let format = CellImageSniffer.format(of: data) else { return image }
            return CellImageValue(data: data, format: format)
        }
        let openImageWindow: (CellImageValue, Bool) -> NSWindow? = { image, ordersFront in
            let shown = currentImage(image)
            return CellImageWindowController.open(
                data: shown.data,
                format: shown.format,
                sourceKind: .hex,
                columnName: name,
                subtitle: subtitle,
                ordersFront: ordersFront
            ).window
        }
        // Only a picture has a window; the window is a viewer, so an edit stages before it opens.
        let detach: (() -> NSWindow?)? = image.map { image in
            {
                if let session, !session.holdsUnstageableDraft { session.commit() }
                return openImageWindow(image, false)
            }
        }
        presentTypedPopover(for: cell, edits: session != nil, session: session, detach: detach) { dismiss in
            BlobPopoverContentView(
                initialValue: current,
                image: image,
                heading: heading,
                session: session,
                onDismiss: dismiss,
                onOpenInWindow: image.map { image in
                    {
                        let window = openImageWindow(image, false)
                        dismiss()
                        window?.makeKeyAndOrderFront(nil)
                    }
                }
            )
        }
    }

    // The draft is the hex the editor shows; staging parses it as Save does. A value shown only in part never stages.
    private func hexEditSession(for cell: DataGridEditCell, current: String?) -> ValueEditSession? {
        let service = BlobFormattingService.shared
        let shown = current.flatMap { $0.isEmpty ? nil : service.format($0, for: .edit) } ?? ""
        guard !shown.hasSuffix("…") else { return nil }
        return typedEditSession(
            for: cell,
            value: shown,
            accepts: { $0.allSatisfy(\.isWhitespace) || service.parseHex($0) != nil },
            entering: { hex in
                let raw = hex.allSatisfy(\.isWhitespace) ? "" : service.parseHex(hex)
                guard let raw, raw != (current ?? "") else { return nil }
                return raw.data(using: .isoLatin1).map { .bytes($0) }
            }
        )
    }

    private func blobImage(of value: PluginCellValue) -> CellImageValue? {
        switch value {
        case .null:
            return nil
        case .bytes(let bytes):
            guard let format = CellImageSniffer.format(of: bytes) else { return nil }
            return CellImageValue(data: bytes, format: format)
        case .text(let text):
            guard let format = CellImageSniffer.format(ofText: text) else { return nil }
            return CellImageValue(data: text.storedBytes, format: format)
        }
    }

    private func blobText(of value: PluginCellValue) -> String? {
        switch value {
        case .null: return nil
        case .text(let text): return text
        case .bytes(let data): return String(data: data, encoding: .isoLatin1)
        }
    }
}
