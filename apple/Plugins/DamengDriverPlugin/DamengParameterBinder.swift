import Foundation
import TableProDamengCore
import TableProPluginKit
import TableProSQLQuoting

enum DamengParameterBindingError: PluginDriverError, Equatable {
    case embeddedNull
    case insufficientParameters
    case unusedParameters
    case unknownBackslashHandling

    var pluginErrorMessage: String {
        switch self {
        case .embeddedNull:
            return String(localized: "Dameng cannot store a text value that contains a null character.")
        case .insufficientParameters:
            return String(localized: "This Dameng statement has more placeholders than values.")
        case .unusedParameters:
            return String(localized: "This Dameng statement has more values than placeholders.")
        case .unknownBackslashHandling:
            return String(localized: """
                TablePro could not tell how this Dameng server treats backslashes, so it will not send a \
                value that contains one. Reconnect, then try again.
                """)
        }
    }
}

enum DamengTextEscaping: Sendable {
    case backslashLiteral
    case backslashEscape
    case unknown
}

enum DamengParameterBinder {
    // The bridge prepares the statement and writes each value in the type the server gives its placeholder.
    static func binds(for values: [PluginCellValue]) throws -> [DamengBind] {
        try values.map { value in
            switch value {
            case .null:
                return .null
            case .bytes(let data):
                return .bytes(data)
            case .text(let text):
                guard !text.unicodeScalars.contains("\0") else {
                    throw DamengParameterBindingError.embeddedNull
                }
                return .text(text)
            }
        }
    }

    // A script runs a statement at a time, so each statement takes the values for its own placeholders, in order.
    static func distribute(
        _ binds: [DamengBind],
        over statements: [String],
        backslashEscapes: Bool
    ) throws -> [[DamengBind]] {
        var remaining = binds[...]
        var shares: [[DamengBind]] = []
        for statement in statements {
            let count = DamengPlaceholders.pieces(of: statement, backslashEscapes: backslashEscapes).count - 1
            guard remaining.count >= count else {
                throw DamengParameterBindingError.insufficientParameters
            }
            shares.append(Array(remaining.prefix(count)))
            remaining = remaining.dropFirst(count)
        }
        guard remaining.isEmpty else {
            throw DamengParameterBindingError.unusedParameters
        }
        return shares
    }

    // With the mode unknown, text without a backslash is written the way both modes read it.
    static func escapedText(_ text: String, escaping: DamengTextEscaping) throws -> String {
        switch escaping {
        case .backslashEscape:
            return SQLQuoting.stringLiteralBody(text, escapes: .backslash)
        case .backslashLiteral:
            return SQLQuoting.stringLiteralBody(text)
        case .unknown:
            guard !text.unicodeScalars.contains("\\") else {
                throw DamengParameterBindingError.unknownBackslashHandling
            }
            return SQLQuoting.stringLiteralBody(text)
        }
    }
}
