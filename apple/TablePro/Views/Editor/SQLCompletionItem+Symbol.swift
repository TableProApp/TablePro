import TableProAutocomplete

extension SQLCompletionRelation {
    init(_ type: TableInfo.TableType) {
        switch type {
        case .table, .partitionedTable: self = .table
        case .view: self = .view
        case .materializedView: self = .materializedView
        case .foreignTable, .externalTable: self = .foreignTable
        case .systemTable: self = .systemTable
        case .sequence: self = .sequence
        }
    }

    var objectKind: ObjectKind {
        switch self {
        case .table: return .table
        case .view: return .view
        case .materializedView: return .materializedView
        case .foreignTable: return .foreignTable
        case .systemTable: return .systemTable
        case .sequence: return .sequence
        }
    }
}

extension SQLCompletionItem {
    // Objects take the catalog's symbol; the words of the language take a plain one of their own.
    var symbolName: String {
        switch kind {
        case .table, .view: return (relation?.objectKind ?? (kind == .view ? .view : .table)).symbolName
        case .column: return ObjectKind.column.symbolName
        case .function: return ObjectKind.function.symbolName
        case .schema: return ObjectKind.schema.symbolName
        case .favorite: return ObjectKind.savedQuery.symbolName
        case .keyword: return "textformat"
        case .alias: return "tag"
        case .operator: return "plus.forwardslash.minus"
        case .joinCondition: return "arrow.left.arrow.right"
        }
    }
}
