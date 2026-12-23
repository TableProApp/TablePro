//
//  ClickHouseColumnValue.swift
//  ClickHouseDriverPlugin
//

import Foundation
import TableProPluginKit

/// How a column gets its value: the keyword and expression between its type and its comment.
nonisolated internal struct ClickHouseColumnValue: Equatable {
    let keyword: String
    let expression: String?

    init?(_ column: PluginColumnDefinition) {
        guard let kind = column.generationKind else {
            guard let defaultValue = column.defaultValue else { return nil }
            keyword = "DEFAULT"
            expression = defaultValue
            return
        }
        keyword = Self.keyword(for: kind)
        expression = column.generationExpression?.nilIfEmpty
    }

    var clause: String {
        [keyword, expression].compactMap { $0 }.joined(separator: " ")
    }

    /// `system.columns` writes a secret argument, such as the key of `encrypt`, as `'[HIDDEN]'`.
    var hidesASecret: Bool {
        expression?.contains("[HIDDEN]") == true
    }

    static func keyword(for kind: GenerationKind) -> String {
        switch kind {
        case .virtual: "ALIAS"
        case .ephemeral: "EPHEMERAL"
        case .stored: "MATERIALIZED"
        @unknown default: "MATERIALIZED"
        }
    }

    static func kind(of defaultKind: String?) -> GenerationKind? {
        switch defaultKind?.trimmingCharacters(in: .whitespaces).uppercased() {
        case "MATERIALIZED": .stored
        case "ALIAS": .virtual
        case "EPHEMERAL": .ephemeral
        default: nil
        }
    }
}
