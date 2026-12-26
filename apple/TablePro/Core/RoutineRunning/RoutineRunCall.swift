//
//  RoutineRunCall.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// One parameter as a person fills it in, for the forms that run and debug a routine.
struct RoutineArgument: Identifiable, Equatable {
    let id: Int
    let name: String
    let typeName: String
    let takesValue: Bool
    let mayUseDefault: Bool
    var text = ""
    var isNull = false
    var usesDefault = false

    var isAwaitingValue: Bool {
        takesValue && !isNull && !usesDefault && text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    mutating func setNull(_ isNull: Bool) {
        self.isNull = isNull
        if isNull { usesDefault = false }
    }

    mutating func setUsesDefault(_ usesDefault: Bool) {
        self.usesDefault = usesDefault
        if usesDefault { isNull = false }
    }
}

// A filled form as the query tab takes it: the driver's text, and one query parameter for each value it binds.
struct RoutineRunCall: Equatable {
    let sql: String
    let parameters: [QueryParameter]
    let isRepeatable: Bool

    static func arguments(for form: PluginRoutineCallForm) -> [RoutineArgument] {
        form.parameters.enumerated().map { index, parameter in
            RoutineArgument(
                id: index,
                name: parameter.name,
                typeName: parameter.typeName,
                takesValue: parameter.takesValue,
                mayUseDefault: parameter.takesValue && parameter.defaultValue != .none,
                isNull: parameter.startsNull,
                usesDefault: parameter.takesValue && parameter.defaultValue == .declared
            )
        }
    }

    static func build(
        form: PluginRoutineCallForm,
        arguments: [RoutineArgument],
        databaseType: DatabaseType
    ) throws -> RoutineRunCall {
        let classifier = ColumnTypeClassifier(family: SQLTypeFamily.of(databaseType))
        let names = markerNames(for: arguments.map(\.name))
        var markers: [String?] = []
        var parameters: [QueryParameter] = []
        for (argument, name) in zip(arguments, names) {
            guard argument.takesValue, !argument.usesDefault else {
                markers.append(nil)
                continue
            }
            markers.append(name)
            let type = QueryParameterTypeInference.type(for: classifier.classify(rawTypeName: argument.typeName))
            parameters.append(QueryParameter(
                name: name,
                value: argument.isNull ? "" : argument.text,
                type: type ?? .string,
                isNull: argument.isNull
            ))
        }
        return RoutineRunCall(
            sql: try form.statement(markers),
            parameters: parameters,
            isRepeatable: form.isRepeatable
        )
    }

    // The editor binds `:name` only for a plain ASCII name, and binds one value to every marker with that name.
    static func markerNames(for parameterNames: [String]) -> [String] {
        var taken: Set<String> = []
        let plain = parameterNames.map { name -> String? in
            let bare = String(name.drop { $0 == "@" })
            guard isPlainName(bare), taken.insert(bare.lowercased()).inserted else { return nil }
            return bare
        }
        return plain.enumerated().map { index, name in
            if let name { return name }
            var fallback = "arg\(index + 1)"
            while !taken.insert(fallback).inserted { fallback += "_" }
            return fallback
        }
    }

    private static func isPlainName(_ name: String) -> Bool {
        guard let first = name.unicodeScalars.first, first == "_" || isLetter(first) else { return false }
        return name.unicodeScalars.allSatisfy { $0 == "_" || isLetter($0) || ("0"..."9").contains($0) }
    }

    private static func isLetter(_ scalar: Unicode.Scalar) -> Bool {
        ("a"..."z").contains(scalar) || ("A"..."Z").contains(scalar)
    }
}
