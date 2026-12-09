//
//  DataGridCellPresenter.swift
//  TablePro
//

import AppKit
import TableProPluginKit

// Resolves what each drawn cell shows from the model, once per row draw rather than once per cell.
@MainActor
final class DataGridCellPresenter {
    struct Pass {
        let rows: TableRows
        let formats: [ValueDisplayFormat?]
        let selection: GridSelection
        let findMatch: GridFindState.Match?
        let isEditable: Bool
        let checkboxColumns: Set<Int>
        let requiredColumns: Set<Int>
        let marksEmptyText: Bool
        let palette: DataGridCellPalette
        let scope: ThemeScope
        let databaseType: DatabaseType?
        let showsInvisibleCharacters: Bool
        let colorsValuesByType: Bool
        let nullDisplayString: String
    }

    private weak var model: DataGridModel?
    let registry: DataGridCellRegistry
    let renderer = DataGridCellRenderer()
    private let visualIndex = RowVisualIndex()
    private var visualIndexSource: ObjectIdentifier?
    private var highlightRuleSet = HighlightRuleSet.empty
    // Indexed by data index: the draw path reads it once per cell.
    private var presentations: [DataGridColumnPresentation] = []
    // Set by the grid while it wraps, so the text it caches keeps its line breaks.
    var keepsLineBreaks = false

    init(model: DataGridModel, valueColors: ValueColorSettings = AppSettingsManager.shared.valueColors) {
        self.model = model
        registry = DataGridCellRegistry(scope: model.themeScope, valueColors: valueColors)
    }

    func adopt(_ model: DataGridModel) {
        self.model = model
        presentations.removeAll()
        visualIndexSource = nil
        highlightRuleSet = .empty
    }

    func makePass(in appearance: NSAppearance) -> Pass? {
        guard let model else { return nil }
        registry.preparePalette(in: appearance)
        let rows = model.rows
        let configuration = model.configuration
        prepareRowState(rows: rows)
        return Pass(
            rows: rows,
            formats: model.store.displayFormats,
            selection: model.selection,
            findMatch: model.find.currentMatch,
            isEditable: configuration.isEditable,
            checkboxColumns: configuration.checkboxColumns,
            requiredColumns: configuration.requiredColumns,
            marksEmptyText: configuration.marksEmptyText,
            palette: registry.palette,
            scope: model.themeScope,
            databaseType: configuration.traits.databaseType,
            showsInvisibleCharacters: registry.showsInvisibleCharacters,
            colorsValuesByType: configuration.colorsValuesByType
                && (registry.colorsValuesByType || configuration.overridesValueColorSetting),
            nullDisplayString: registry.nullDisplayString
        )
    }

    // MARK: - Row state

    func rebuildVisualIndex() {
        visualIndex.rebuild(from: model?.changeState)
        visualIndexSource = model?.changeState.map { ObjectIdentifier($0) }
    }

    func updateVisualIndex(for rowIDs: [RowID]) {
        let changeState = model?.changeState
        for rowID in rowIDs {
            visualIndex.updateRow(rowID, from: changeState)
        }
    }

    // Highlight rules and the change manager are read at draw time, so a row never paints with a stale tint.
    func prepareRowState(rows: TableRows) {
        syncHighlightRules(model?.dataSource?.gridHighlightRules ?? [], rows: rows)
        syncVisualIndexSource()
    }

    private func syncVisualIndexSource() {
        let source = model?.changeState.map { ObjectIdentifier($0) }
        guard source != visualIndexSource else { return }
        rebuildVisualIndex()
    }

    private func syncHighlightRules(_ rules: [HighlightRule], rows: TableRows) {
        let key = HighlightRuleSet.Key(rules: rules, columns: rows.columns, columnTypes: rows.columnTypes)
        if highlightRuleSet.key != key {
            highlightRuleSet = HighlightRuleSet(rules: rules, columns: rows.columns, columnTypes: rows.columnTypes)
        }
        guard let display = model?.display, display.highlightRuleSetKey != key else { return }
        display.highlightRuleSetKey = key
        display.cache.clearHighlights()
    }

    func visualState(of row: Row) -> RowVisualState {
        if let state = model?.dataSource?.gridVisualState(for: row.id) {
            return state
        }
        guard !visualIndex.isEmpty || !highlightRuleSet.isEmpty else { return .empty }
        return visualIndex.visualState(for: row.id).highlighted(highlight(for: row))
    }

    private func highlight(for row: Row) -> RowHighlight {
        guard !highlightRuleSet.isEmpty, let cache = model?.display.cache else { return .none }
        if let cached = cache.highlight(forID: row.id) { return cached }
        let resolved = highlightRuleSet.highlight(for: row.values)
        cache.setHighlight(resolved, forID: row.id)
        return resolved
    }

    // MARK: - Column presentation

    // The data indexes whose kind or accessory changed, so their auto widths can grow to fit.
    @discardableResult
    func refreshColumnPresentations() -> IndexSet {
        guard let model else { return [] }
        let rows = model.rows
        let configuration = model.configuration
        var next: [DataGridColumnPresentation] = []
        next.reserveCapacity(rows.columns.count)
        var changed = IndexSet()
        for (dataIndex, name) in rows.columns.enumerated() {
            let type = dataIndex < rows.columnTypes.count ? rows.columnTypes[dataIndex] : nil
            let enumValues = rows.columnEnumValues[name]
            let valueTone = configuration.colorsValuesByType
                ? DataGridColumnTone(columnType: type, declaresEnumLabels: enumValues?.isEmpty == false)
                : .plain
            let presentation = DataGridColumnPresentation.resolve(
                columnType: type,
                isForeignKey: rows.columnForeignKeys[name] != nil,
                isDropdown: configuration.dropdownColumns?.contains(dataIndex) == true,
                isTypePicker: configuration.typePickerColumns?.contains(dataIndex) == true,
                isEnumOrSet: Self.picksFromList(type: type, enumValues: enumValues),
                isEditable: configuration.isEditable,
                isCheckbox: configuration.checkboxColumns.contains(dataIndex),
                valueTone: valueTone
            )
            next.append(presentation)
            let previous = dataIndex < presentations.count ? presentations[dataIndex] : nil
            if previous?.kind != presentation.kind || previous?.accessory != presentation.accessory {
                changed.insert(dataIndex)
            }
        }
        presentations = next
        return changed
    }

    func presentation(forDataIndex dataIndex: Int) -> DataGridColumnPresentation {
        presentations.indices.contains(dataIndex) ? presentations[dataIndex] : .plain
    }

    private static func picksFromList(type: ColumnType?, enumValues: [String]?) -> Bool {
        if type?.supportsElementEditing == true || type?.isVectorType == true { return true }
        guard let enumValues, !enumValues.isEmpty else { return false }
        return type?.isJsonType != true && type?.isBlobType != true && type?.isBooleanType != true
    }

    // Read by the accessibility cell, so a list a pointer can open has a role a screen reader can find.
    func presentsComboBox(dataIndex: Int) -> Bool {
        guard let configuration = model?.configuration, configuration.isEditable else { return false }
        return configuration.dropdownColumns?.contains(dataIndex) == true
            || configuration.typePickerColumns?.contains(dataIndex) == true
    }

    // MARK: - Text

    func displayText(
        of row: Row,
        dataIndex: Int,
        type: ColumnType?,
        formats: [ValueDisplayFormat?],
        databaseType: DatabaseType?,
        columnCount: Int
    ) -> String {
        display(of: row, dataIndex: dataIndex, type: type, formats: formats, databaseType: databaseType, columnCount: columnCount).text
    }

    // The text and whether its display format produced it come from one cache entry, written and cleared together.
    private func display(
        of row: Row,
        dataIndex: Int,
        type: ColumnType?,
        formats: [ValueDisplayFormat?],
        databaseType: DatabaseType?,
        columnCount: Int
    ) -> (text: String, isFormatted: Bool) {
        guard dataIndex >= 0, dataIndex < row.values.count, let cache = model?.display.cache else { return ("", false) }
        let existing = cache.box(forID: row.id)
        if let existing, dataIndex < existing.values.count, let cached = existing.values[dataIndex] {
            return (cached, existing.isFormatted(at: dataIndex))
        }
        // A cut text holds NULL and shows its first characters, which the row keeps beside its values.
        let stored = row.values[dataIndex]
        let rawValue = stored.isNull
            ? model?.rows.unloadedHead(row.id, column: dataIndex).map(PluginCellValue.text) ?? stored
            : stored
        let format = dataIndex < formats.count ? formats[dataIndex] : nil
        let formatted = CellDisplayFormatter.display(
            rawValue,
            columnType: type,
            displayFormat: format,
            databaseType: databaseType,
            keepsLineBreaks: keepsLineBreaks
        )
        let text = formatted.text ?? rawValue.asText ?? ""

        let neededCount = max(dataIndex + 1, columnCount)
        let box: RowDisplayBox
        if let existing {
            box = existing
            if box.values.count < neededCount {
                box.values.append(contentsOf: repeatElement(String?.none, count: neededCount - box.values.count))
            }
        } else {
            box = RowDisplayBox(ContiguousArray<String?>(repeating: nil, count: neededCount))
        }
        box.setText(text, at: dataIndex, isFormatted: formatted.isFormatted)
        cache.setBox(box, forID: row.id)
        return (text, formatted.isFormatted)
    }

    // MARK: - Wrap

    struct WrapMeasure {
        let geometry: DataGridWrapGeometry
        let rows: TableRows
        let formats: [ValueDisplayFormat?]
        let databaseType: DatabaseType?
        let checkboxColumns: Set<Int>
    }

    func makeWrapMeasure(_ geometry: DataGridWrapGeometry) -> WrapMeasure? {
        guard let model else { return nil }
        let rows = model.rows
        prepareRowState(rows: rows)
        return WrapMeasure(
            geometry: geometry,
            rows: rows,
            formats: model.store.displayFormats,
            databaseType: model.configuration.traits.databaseType,
            checkboxColumns: model.configuration.checkboxColumns
        )
    }

    // The lines of the row's tallest cell over every column the grid shows, by the rules the draw follows.
    func wrapLineCount(of row: Row, measure: WrapMeasure) -> Int {
        let geometry = measure.geometry
        let state = visualState(of: row)
        let absent = measure.rows.absentColumns(of: row.id)
        let unloaded = measure.rows.unloadedColumns(of: row.id)
        let columnCount = measure.rows.columns.count
        var lines = 1
        for column in geometry.columns where column.dataIndex >= 0 && column.dataIndex < row.values.count {
            let dataIndex = column.dataIndex
            let rawValue = row.values[dataIndex]
            let isExpression = state.isExpression(columnIndex: dataIndex)
            guard !measure.checkboxColumns.contains(dataIndex),
                  DataGridCellContent.placeholder(
                      for: rawValue,
                      isAbsent: absent.contains(dataIndex),
                      isExpression: isExpression,
                      unloadedByteCount: unloaded[dataIndex],
                      marksEmptyText: geometry.marksEmptyText
                  ) == nil else { continue }
            let text = displayText(
                of: row,
                dataIndex: dataIndex,
                type: column.type,
                formats: measure.formats,
                databaseType: measure.databaseType,
                columnCount: columnCount
            )
            let accessory = DataGridCellAccessory.visible(for: column.kind, isEditable: geometry.isEditable, rawValue: rawValue.asText)
            lines = max(lines, DataGridWrapLayout.lineCount(
                of: text,
                width: accessory.availableTextWidth(in: NSRect(x: 0, y: 0, width: column.width, height: 0)),
                face: isExpression ? geometry.medium : geometry.regular,
                marksInvisibles: geometry.marksInvisibles
            ))
            if lines >= DataGridWrapLayout.maximumLines { break }
        }
        return lines
    }

    private func prewarmWrap(for rows: [Row], in tableRows: TableRows, geometry: DataGridWrapGeometry, generation: Int) -> DataGridPrewarmWrap {
        prepareRowState(rows: tableRows)
        let measurable = rows.filter { row in
            visualState(of: row).expressionColumns.isEmpty
                && tableRows.absentColumns(of: row.id).isEmpty
                && !tableRows.hasUnloadedValues(row.id)
        }
        return DataGridPrewarmWrap(
            columns: geometry.columns.map { DataGridPrewarmWrap.Column(dataIndex: $0.dataIndex, width: $0.width, kind: $0.kind) },
            face: geometry.regular,
            isEditable: geometry.isEditable,
            marksEmptyText: geometry.marksEmptyText,
            marksInvisibles: geometry.marksInvisibles,
            measurableRows: Set(measurable.map(\.id)),
            generation: generation
        )
    }

    // Copies the next rows of the window that have no text yet, and where the walk stopped.
    func prewarmBatch(
        in window: Range<Int>,
        from start: Int,
        wrap geometry: DataGridWrapGeometry? = nil
    ) -> (batch: DataGridPrewarmBatch?, next: Int)? {
        guard let model, start < window.upperBound else { return nil }
        let rows = model.rows
        let order = model.order
        let cache = model.display.cache
        var copied: [Row] = []
        var heads: [RowID: [Int: String]] = [:]
        var index = start
        while index < window.upperBound, copied.count < DataGridPrewarmBatch.rowLimit {
            if let row = order.row(at: index, in: rows), cache.box(forID: row.id) == nil {
                copied.append(row)
                if rows.hasUnloadedValues(row.id) {
                    let rowHeads = rows.unloadedHeads(of: row.id)
                    if !rowHeads.isEmpty { heads[row.id] = rowHeads }
                }
            }
            index += 1
        }
        guard !copied.isEmpty else { return (nil, index) }
        let batch = DataGridPrewarmBatch(
            rows: copied,
            unloadedHeads: heads,
            columnCount: rows.columns.count,
            columnTypes: rows.columnTypes,
            formats: model.store.displayFormats,
            databaseType: model.configuration.traits.databaseType,
            dateFormat: DateFormattingService.shared.currentFormat,
            invalidations: cache.invalidations,
            keepsLineBreaks: keepsLineBreaks,
            wrap: geometry.map {
                prewarmWrap(for: copied, in: rows, geometry: $0, generation: model.display.lineCounts.generation)
            }
        )
        return (batch, index)
    }

    // False when cached text was dropped while the batch formatted, so what came back may describe old values.
    func installPrewarmed(
        _ formatted: sending [(id: RowID, box: RowDisplayBox, lineCount: Int?)],
        of batch: DataGridPrewarmBatch
    ) -> Bool {
        var grown: [RowID] = []
        return installPrewarmed(formatted, of: batch, grownRows: &grown)
    }

    // `grownRows` takes the rows measured taller than the one line the table was told, for the grid to note.
    func installPrewarmed(
        _ formatted: sending [(id: RowID, box: RowDisplayBox, lineCount: Int?)],
        of batch: DataGridPrewarmBatch,
        grownRows: inout [RowID]
    ) -> Bool {
        guard let display = model?.display, display.cache.invalidations == batch.invalidations,
              batch.keepsLineBreaks == keepsLineBreaks else { return false }
        let cache = display.cache
        let lineCounts = display.lineCounts
        let takesLineCounts = batch.wrap?.generation == lineCounts.generation
        for entry in formatted where cache.box(forID: entry.id) == nil {
            cache.setBox(entry.box, forID: entry.id)
            guard takesLineCounts, let lineCount = entry.lineCount, lineCounts[entry.id] == nil else { continue }
            lineCounts[entry.id] = lineCount
            if lineCount > 1 {
                grownRows.append(entry.id)
            }
        }
        return true
    }

    // MARK: - Appearance

    func appearance(
        of row: Row,
        displayRow: Int,
        column: DataGridColumn,
        visualState: RowVisualState,
        pass: Pass,
        onEmphasizedSelection: Bool
    ) -> DataGridCellAppearance? {
        let dataIndex = column.dataIndex
        guard dataIndex >= 0, dataIndex < row.values.count else { return nil }
        let rawValue = row.values[dataIndex]
        let shown = display(
            of: row,
            dataIndex: dataIndex,
            type: column.type,
            formats: pass.formats,
            databaseType: pass.databaseType,
            columnCount: pass.rows.columns.count
        )
        let isFindMatch = pass.findMatch.map { $0.rowID == row.id && $0.columnID == column.id } ?? false
        let presentation = self.presentation(forDataIndex: dataIndex)
        let valueTone: DataGridValueTone
        if pass.colorsValuesByType {
            let format = dataIndex < pass.formats.count ? pass.formats[dataIndex] : nil
            valueTone = presentation.valueTone.tone(displayedAs: format, isFormatted: shown.isFormatted)
        } else {
            valueTone = .plain
        }

        return DataGridCellAppearance.resolve(
            kind: presentation.kind,
            content: DataGridCellContent(
                displayText: shown.text,
                rawValue: rawValue.asText,
                placeholder: DataGridCellContent.placeholder(
                    for: rawValue,
                    isAbsent: pass.rows.isAbsent(row.id, column: dataIndex),
                    isExpression: visualState.isExpression(columnIndex: dataIndex),
                    unloadedByteCount: pass.rows.unloadedByteCount(row.id, column: dataIndex),
                    marksEmptyText: pass.marksEmptyText,
                    isRequired: visualState.isInserted && pass.requiredColumns.contains(dataIndex)
                )
            ),
            state: DataGridCellState(
                visualState: visualState,
                isEditable: pass.isEditable,
                isCurrentFindMatch: isFindMatch,
                row: displayRow,
                columnIndex: dataIndex
            ),
            palette: pass.palette,
            nullDisplayString: pass.nullDisplayString,
            onEmphasizedSelection: onEmphasizedSelection,
            checkboxMark: checkboxMark(of: row, column: column, checkboxColumns: pass.checkboxColumns),
            textTone: model?.dataSource?.gridTextTone(for: row.id, column: column),
            valueTone: valueTone,
            revealsInvisibleCharacters: pass.showsInvisibleCharacters
        )
    }

    func checkboxMark(of row: Row, column: DataGridColumn, checkboxColumns: Set<Int>) -> DataGridCheckboxMark? {
        guard checkboxColumns.contains(column.dataIndex),
              let isOn = model?.dataSource?.gridCheckboxState(for: row.id, column: column) else { return nil }
        return isOn ? .checked : .unchecked
    }

    // A placeholder announces itself by name rather than as the italic marker a sighted reader sees.
    func accessibilityText(of row: Row, column: DataGridColumn) -> String {
        guard let model else { return "" }
        if let spoken = model.dataSource?.gridAccessibilityText(for: row.id, column: column) {
            return spoken
        }
        let dataIndex = column.dataIndex
        guard dataIndex >= 0, dataIndex < row.values.count else { return "" }
        let rows = model.rows
        let text = displayText(
            of: row,
            dataIndex: dataIndex,
            type: column.type,
            formats: model.store.displayFormats,
            databaseType: model.configuration.traits.databaseType,
            columnCount: rows.columns.count
        )
        let rawValue = row.values[dataIndex]
        switch DataGridCellContent.placeholder(
            for: rawValue,
            isAbsent: rows.isAbsent(row.id, column: dataIndex),
            isExpression: model.changeState?.isExpression(rowID: row.id, columnIndex: dataIndex) ?? false,
            unloadedByteCount: rows.unloadedByteCount(row.id, column: dataIndex),
            marksEmptyText: model.configuration.marksEmptyText,
            isRequired: row.id.isInserted && model.configuration.requiredColumns.contains(dataIndex)
        ) {
        case .null: return String(localized: "No value (NULL)")
        case .required: return DataGridCellContent.requiredText
        case .empty: return String(localized: "Empty")
        case .defaultMarker: return String(localized: "DEFAULT")
        case .absent: return DataGridCellContent.absentFieldText
        case .unloaded(let byteCount):
            // A cut text shows its first characters, so they are read before its size.
            let size = DataGridCellContent.unloadedSpokenText(byteCount: byteCount)
            return text.isEmpty ? size : String(format: String(localized: "%@, %@"), spokenText(of: text), size)
        case .none: return spokenText(of: text)
        }
    }

    // A mark drawn in the cell is read by its name, or VoiceOver says nothing for it.
    private func spokenText(of text: String) -> String {
        guard registry.showsInvisibleCharacters else { return text }
        let revealed = RevealedText(text, marksLineBreaks: true)
        return revealed.revealsAnyCharacter ? revealed.spokenText : text
    }

    func pendingChangeDescription(of row: Row, dataIndex: Int) -> String? {
        DataGridCellTextMark.accessibilityDescription(state: visualState(of: row), columnIndex: dataIndex)
    }

    func highlightDescription(of row: Row, dataIndex: Int) -> String? {
        guard let rule = visualState(of: row).drawnHighlightRule(forColumn: dataIndex) else { return nil }
        return HighlightRuleDescription.condition(of: rule, valueLimit: HighlightRuleDescription.menuValueLimit)
    }
}
