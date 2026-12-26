import Foundation
import TableProFFI
import TableProPluginKit

nonisolated extension PluginCellValue {
    var engineValue: EngineValue {
        switch self {
        case .null: .null
        case .text(let text): .text(text: text)
        case .bytes(let data): .bytes(bytes: data)
        }
    }
}

nonisolated extension EngineValue {
    var pluginCell: PluginCellValue {
        switch self {
        case .null: .null
        case .text(let text): .text(text)
        case .bytes(let bytes): .bytes(bytes)
        }
    }
}

nonisolated extension PluginColumnKind {
    var engineValueKind: EngineValueKind? {
        switch self {
        case .text: .text
        case .integer, .decimal: .number
        case .boolean: .boolean
        case .other: nil
        @unknown default: nil
        }
    }

    var engineColumnKind: EngineColumnKind {
        switch self {
        case .text: .text
        case .integer, .decimal: .number
        case .boolean: .boolean
        case .other: .other
        @unknown default: .other
        }
    }
}

nonisolated enum OracleEngineParameters {
    static func parameters(_ values: [PluginCellValue], context: PluginStatementContext) -> [EngineParameter] {
        values.enumerated().map { index, value in
            EngineParameter(
                value: value.engineValue,
                kind: element(context.parameterKinds, index)?.engineValueKind,
                typeName: element(context.parameterTypeNames, index)
            )
        }
    }

    private static func element<Element>(_ list: [Element?]?, _ index: Int) -> Element? {
        guard let list, list.indices.contains(index) else { return nil }
        return list[index]
    }
}
