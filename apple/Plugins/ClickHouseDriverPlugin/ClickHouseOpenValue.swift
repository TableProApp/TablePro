//
//  ClickHouseOpenValue.swift
//  ClickHouseDriverPlugin
//

import Foundation

// The values of a Variant or a Dynamic in one cell. The server picks their types, and takes text for a date where it can:
// `2024-02-30` is stored as March 1, and 26.8 reads `may` and `5` as days too. Such text is sent through a type without
// dates, which keeps it as it is (measured on 26.3 and 26.8).
nonisolated struct ClickHouseOpenValue {
    typealias Misfit = ClickHouseCellValue.Misfit

    private var hasVariant = false
    private var hasVariantTime = false
    private var unsureInVariant: Misfit?
    private var integerBesideTime: Misfit?
    private var dayInDynamic: Misfit?
    private var unsureInDynamic: Misfit?
    private var isDynamicText = true

    // The text to send where it is a real day or time of one of the types.
    mutating func addVariant(
        _ text: String,
        isList: Bool,
        isWord: Bool,
        _ type: ClickHouseCellType,
        _ types: [ClickHouseCellType]
    ) throws(Misfit) -> String? {
        let timed = types.filter(\.holdsTimes)
        guard !timed.isEmpty else { return nil }
        hasVariant = true
        if let time = timed.lazy.compactMap({ isList ? Self.list(text, of: $0) : ClickHouseTimeText.printed(text, $0) }).first {
            hasVariantTime = true
            return time
        }
        let misfit = Misfit(value: text, typeName: type.name)
        guard timed.count < types.count else { throw misfit }
        if isList || timed.contains(where: { ClickHouseTimeText.mayBeTime(text, $0) }) {
            unsureInVariant = unsureInVariant ?? misfit
        }
        if isWord, Int(text) != nil, timed.contains(where: \.isWholeNumber), types.contains(where: \.isInteger) {
            integerBesideTime = integerBesideTime ?? misfit
        }
        return nil
    }

    mutating func addDynamic(_ text: String, isList: Bool, isWord: Bool, _ type: ClickHouseCellType) {
        isDynamicText = isDynamicText && !isList && !isWord
        let texts = isList ? text.matches(of: #/'((?:[^'\\]|\\.)*)'/#).map { String($0.output.1) } : [text]
        for text in texts {
            let misfit = Misfit(value: text, typeName: type.name)
            if ClickHouseTimeText.isPrintedByDynamic(text) {
                dayInDynamic = dayInDynamic ?? misfit
            } else if ClickHouseTimeText.mayBeDay(text) {
                unsureInDynamic = unsureInDynamic ?? misfit
            }
        }
    }

    // The type to read the text as, or nil for its own.
    func readAs(_ type: ClickHouseCellType) throws(Misfit) -> String? {
        // Before 26.8 an INSERT of a map loses the types there: a day is stored as 19727, and 7 beside a Date as 1970-01-08.
        let losesTypes = type.isMap && !type.insertsTypesInMaps
        if losesTypes, let integerBesideTime { throw integerBesideTime }
        if hasVariantTime, let unsureInVariant { throw unsureInVariant }
        let changed = unsureInDynamic ?? (losesTypes ? dayInDynamic : nil)
        if let changed, !isDynamicText { throw changed }
        let dropsTimes = hasVariant && !hasVariantTime
        guard dropsTimes || changed != nil else { return nil }
        return type.declaration(withoutTimes: dropsTimes, dynamicAsText: changed != nil)
    }

    private static func list(_ text: String, of type: ClickHouseCellType) -> String? {
        switch type.kind {
        case .array, .tuple, .map:
            guard let item = ClickHouseCellValue.item(text, of: type) else { return nil }
            return try? ClickHouseCellValue.sent(text, as: item, of: type, isInVariant: true).text
        default:
            return nil
        }
    }
}

nonisolated private extension ClickHouseCellType {
    var isMap: Bool {
        if case .map = kind { true } else { false }
    }

    var isInteger: Bool {
        if case .integer = kind { true } else { false }
    }

    // A Date and a DateTime are kept as a count, which an integer is taken for.
    var isWholeNumber: Bool {
        switch kind {
        case .date: true
        case .moment(let moment): moment.isSeconds
        default: false
        }
    }

    var holdsTimes: Bool {
        switch kind {
        case .date, .moment: true
        case .array(let element): element.holdsTimes
        case .map(let key, let value): key.holdsTimes || value.holdsTimes
        case .tuple(let fields): fields.contains(where: \.holdsTimes)
        default: false
        }
    }

    func declaration(withoutTimes: Bool, dynamicAsText: Bool) -> String {
        func inner(_ type: ClickHouseCellType) -> String {
            type.declaration(withoutTimes: withoutTimes, dynamicAsText: dynamicAsText)
        }
        switch kind {
        case .array(let element): return "Array(\(inner(element)))"
        case .map(let key, let value): return "Map(\(inner(key)), \(inner(value)))"
        case .tuple(let fields): return "Tuple(\(fields.map(inner).joined(separator: ", ")))"
        case .variant(let types) where withoutTimes:
            return "Variant(\(types.filter { !$0.holdsTimes }.map(\.declared).joined(separator: ", ")))"
        case .dynamic where dynamicAsText: return "Nullable(String)"
        default: return declared
        }
    }
}
