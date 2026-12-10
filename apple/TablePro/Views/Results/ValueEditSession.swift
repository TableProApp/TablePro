import Combine
import Foundation
import TableProPluginKit

enum ValueStageResult: Equatable {
    case staged
    case refused
    case rowGone
}

// One value window's or editing popover's edit. What is typed stays in the editor until it closes or Command-S stages
// it; Escape and Cancel drop it. When the page reloads the owner points the session at the row's new place, or tells it
// the row is gone, and the window keeps the text so it can still be copied.
@MainActor
final class ValueEditSession: ObservableObject {
    enum Format: Equatable {
        case text
        case json
    }

    let format: Format
    let isEditable: Bool
    @Published var draft: String {
        didSet { if refusedClose { refusedClose = false } }
    }
    @Published private(set) var staged: String
    @Published private(set) var isRowGone = false
    // A popover asked to close over a draft it cannot stage, so it stays open and the editor says why.
    @Published var refusedClose = false
    private var stage: ((String) -> ValueStageResult)?
    private let accepts: ((String) -> Bool)?

    // `draft` differs from `value` when the window opens on an edit a popover had not staged yet.
    init(
        value: String?,
        draft: String? = nil,
        format: Format,
        stage: ((String) -> ValueStageResult)?,
        accepts: ((String) -> Bool)? = nil
    ) {
        self.format = format
        self.isEditable = stage != nil
        self.staged = value ?? ""
        self.draft = draft ?? value ?? ""
        self.stage = stage
        self.accepts = accepts
    }

    var isEdited: Bool {
        guard isEditable else { return false }
        switch format {
        case .text:
            return draft != staged
        case .json:
            return JsonReindenter.normalize(draft) != JsonReindenter.normalize(staged)
        }
    }

    var canCommit: Bool {
        isEditable && !isRowGone
    }

    // A blank JSON value clears the cell, which is not broken JSON.
    var holdsInvalidJSON: Bool {
        format == .json && isEdited && !draft.isEmpty && !draft.isValidJson
    }

    // An edit the editor cannot turn into a value: JSON or hex that does not parse, an empty expression.
    var holdsUnstageableDraft: Bool {
        guard isEdited else { return false }
        if let accepts { return !accepts(draft) }
        return holdsInvalidJSON
    }

    @discardableResult
    func commit() -> ValueStageResult {
        guard isEdited else { return .staged }
        guard canCommit, let stage else { return .rowGone }
        let result = stage(draft)
        switch result {
        case .staged:
            staged = draft
        case .rowGone:
            rowWentAway()
        case .refused:
            break
        }
        return result
    }

    func cancel() {
        draft = staged
        refusedClose = false
    }

    // An untouched draft follows the row's current value; an edited one stays and is compared against it.
    func retarget(to stage: @escaping (String) -> ValueStageResult, value: String?) {
        let current = value ?? ""
        let wasEdited = isEdited
        self.stage = stage
        isRowGone = false
        staged = current
        if !wasEdited {
            draft = current
        }
    }

    func rowWentAway() {
        stage = nil
        isRowGone = true
    }
}

// What a value window's record was read from. Another table, or another column list after a re-run, holds other
// records, so the window never follows its record across either.
struct ValueEditOrigin: Equatable {
    let table: String?
    let columns: [String]

    static func table(database: String, schema: String?, name: String?) -> String? {
        guard let name else { return nil }
        return [database, schema ?? "", name].joined(separator: "\u{1}")
    }

    // The table's own name, for a value window's subtitle.
    static func tableName(of table: String?) -> String? {
        guard let last = table?.split(separator: "\u{1}", omittingEmptySubsequences: false).last, !last.isEmpty else {
            return nil
        }
        return String(last)
    }
}

extension QueryTab {
    // A query tab keeps one schema binding while a pinned result can come from another schema, so the shown result names it.
    @MainActor var valueEditTable: String? {
        if tabType == .query, let origin = display.activeResultSet?.origin {
            return ValueEditOrigin.table(database: origin.databaseName, schema: origin.schemaName, name: origin.tableName)
        }
        return ValueEditOrigin.table(
            database: tableContext.databaseName,
            schema: tableContext.schemaName,
            name: tableContext.tableName
        )
    }
}

// Where a value window's row went after the grid's rows changed: still where it was, moved to another id (a reload
// hands out ids by position), or gone. A key identifies the record; a keyless table only by every value it was read with.
enum ValueEditRowLocator {
    enum Outcome: Equatable {
        case unchanged
        case moved(Row)
        case gone
    }

    static func locate(
        rowID: RowID,
        values: ContiguousArray<PluginCellValue>,
        in rows: TableRows,
        keyColumns: [Int]
    ) -> Outcome {
        let current = rows.row(withID: rowID)
        // An inserted row's id names it alone, whatever it holds now.
        if rowID.isInserted {
            guard let current else { return .gone }
            return current.values == values ? .unchanged : .moved(current)
        }
        let keys = keyColumns.filter { values.indices.contains($0) }
        if !keys.isEmpty, keys.count == keyColumns.count {
            if let current, current.values == values { return .unchanged }
            guard keys.allSatisfy({ !values[$0].isNull }) else { return .gone }
            var found: Row?
            rows.forEachRow { _, row in
                guard found == nil, keys.allSatisfy({ row[$0] == values[$0] }) else { return }
                found = row
            }
            return found.map(Outcome.moved) ?? .gone
        }
        // Two rows with the same values are two records nothing tells apart, even when one still sits at the old id.
        var matches: [Row] = []
        rows.forEachRow { _, row in
            guard matches.count < 2, row.values == values else { return }
            matches.append(row)
        }
        guard matches.count == 1 else { return .gone }
        return matches[0].id == rowID ? .unchanged : .moved(matches[0])
    }
}
