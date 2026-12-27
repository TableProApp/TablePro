//
//  JSONFieldSurvey.swift
//  JSONImportPlugin
//

import Foundation
import TableProNumberFormatting
import TableProPluginKit

/// Every field any row of the file names, each with the first value it holds and a type that fits
/// every value it holds. It keeps one small record per field rather than the values themselves,
/// so it can read every row of a file of any size.
nonisolated struct JSONFieldSurvey {
    private var profiles: [String: JSONFieldProfile] = [:]

    mutating func add(_ row: NSDictionary) {
        row.enumerateKeysAndObjects { key, value, _ in
            guard let name = key as? String else { return }
            add(value, named: name)
        }
    }

    mutating func add(_ value: Any, named name: String) {
        profiles[name, default: JSONFieldProfile()].add(value)
    }

    var fields: [PluginImportField] {
        profiles.keys.sorted().map { name in
            let profile = profiles[name] ?? JSONFieldProfile()
            return PluginImportField(
                name: name,
                sampleValue: profile.sampleValue,
                inferredType: profile.kinds.inferredType
            )
        }
    }
}

nonisolated struct JSONFieldProfile {
    private(set) var sampleValue: String?
    private(set) var kinds = JSONValueKinds()

    mutating func add(_ value: Any) {
        guard !kinds.settledOnText else { return }
        let kind = JSONValueKind(of: value)
        guard kind != .null else { return }
        if sampleValue == nil {
            sampleValue = JSONImportParsing.sampleString(value)
        }
        kinds.add(kind)
    }
}

nonisolated struct JSONValueKinds {
    private var sawValue = false
    private var allNested = true
    private var allBoolean = true
    private var allInteger = true
    private var allNumber = true

    mutating func add(_ kind: JSONValueKind) {
        sawValue = true
        if kind != .nested { allNested = false }
        if kind != .boolean { allBoolean = false }
        if kind != .integer, kind != .longInteger { allInteger = false }
        if kind != .integer, kind != .real { allNumber = false }
    }

    var settledOnText: Bool { sawValue && inferredType == .text }

    var inferredType: PluginImportFieldType {
        guard sawValue else { return .text }
        if allNested { return .json }
        if allBoolean { return .boolean }
        if allInteger { return .integer }
        if allNumber { return .real }
        return .text
    }
}

/// Reads a parsed JSON value's kind from its Core Foundation type. A survey classifies every value
/// in the file, and a Swift `is` or `as?` cast from `Any` costs about ten times as much.
nonisolated enum JSONValueKind: Equatable {
    case null
    case nested
    case boolean
    case integer
    // Fits an `Int64`, but a real column would round it.
    case longInteger
    case real
    case other

    init(of value: Any) {
        let object = value as AnyObject
        switch CFGetTypeID(object) {
        case CFNullGetTypeID():
            self = .null
        case CFArrayGetTypeID(), CFDictionaryGetTypeID():
            self = .nested
        case CFBooleanGetTypeID():
            self = .boolean
        case CFNumberGetTypeID():
            guard let number = object as? NSNumber else {
                self = .other
                return
            }
            self.init(number)
        case CFStringGetTypeID():
            self = .other
        default:
            guard let raw = value as? NumberText.RawNumber else {
                self = .other
                return
            }
            self.init(numberText: raw.text)
        }
    }

    private init(_ number: NSNumber) {
        let isFloat = CFNumberIsFloatType(number)
        if !isFloat, let integer = Int64(exactly: number) {
            self = Self.isExactDouble(integer) ? .integer : .longInteger
        } else if !isFloat || number is NSDecimalNumber {
            self.init(numberText: number.stringValue)
        } else {
            self = .real
        }
    }

    // The rule for CSV and Excel files, except that a decimal such as `5.00000000000000000` has the text of a whole number.
    private init(numberText text: String) {
        if let integer = Int64(text) {
            self = Self.isExactDouble(integer) ? .real : .other
        } else {
            self = CSVTypeInferrer.infer(column: [text]) == .real ? .real : .other
        }
    }

    private static func isExactDouble(_ integer: Int64) -> Bool {
        Int64(exactly: Double(integer)) == integer
    }
}
