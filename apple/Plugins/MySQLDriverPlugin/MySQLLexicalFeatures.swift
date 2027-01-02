//
//  MySQLLexicalFeatures.swift
//  MySQLDriverPlugin
//

import Foundation
import TableProPluginKit

/// How the engines this plugin serves lex a statement, for the statements the plugin reads itself.
///
/// The app's curated table is the authority for its gates; these are the same facts, held here because a plugin
/// cannot link the app's package, and `SQLLexicalFeatureMappingTests` holds the two equal.
nonisolated enum MySQLLexicalFeatures {
    /// MySQL 8.4.11 and MariaDB 11.8.9, measured.
    static let mySQL: SQLLexicalFeatures = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backtickQuotes, .hashLineComments,
        .executableComments, .dashCommentsNeedWhitespace, .delimiterDirective,
    ]

    /// Databend, from its tokenizer.
    static let databend: SQLLexicalFeatures = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backtickQuotes, .untaggedDollarQuotes,
    ]

    static func features(
        for flavor: MySQLServerFlavor,
        noBackslashEscapes: Bool?,
        comments: MySQLCommentRules? = nil
    ) -> SQLLexicalFeatures {
        guard !flavor.isDatabend else { return databend }
        let assumed = flavor.isStarRocks ? MySQLCommentRules.starRocks : .mySQL
        let features = mySQL.subtracting(MySQLCommentRules.facts).union((comments ?? assumed).features)
        guard let state = sessionState(noBackslashEscapes: noBackslashEscapes) else { return features }
        return features.subtracting(state.determined).union(state.enabled)
    }

    static func sessionState(noBackslashEscapes: Bool?, comments: MySQLCommentRules?) -> PluginSessionLexicalState? {
        let backslashes = sessionState(noBackslashEscapes: noBackslashEscapes)
        guard let comments else { return backslashes }
        return PluginSessionLexicalState(
            determined: (backslashes?.determined ?? []).union(MySQLCommentRules.facts),
            enabled: (backslashes?.enabled ?? []).union(comments.features)
        )
    }

    /// What the status flags of the last reply settle. `NO_BACKSLASH_ESCAPES` turns the backslash off in both string
    /// quotes. With it off a double-quoted token is still a string or an identifier depending on `ANSI_QUOTES`, which
    /// MySQL reports nowhere, so only the single quote is settled then.
    static func sessionState(noBackslashEscapes: Bool?) -> PluginSessionLexicalState? {
        guard let noBackslashEscapes else { return nil }
        guard noBackslashEscapes else {
            return PluginSessionLexicalState(
                determined: .backslashEscapesInSingleQuotes,
                enabled: .backslashEscapesInSingleQuotes
            )
        }
        return PluginSessionLexicalState(
            determined: [.backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes],
            enabled: []
        )
    }
}

// How the server behind one connection reads comments. StarRocks and Doris greet a client with a MySQL version, so the
// server is asked how it reads them rather than who it is.
nonisolated enum MySQLCommentRules: Sendable {
    case mySQL
    case starRocks

    static let facts: SQLLexicalFeatures = [
        .hashLineComments, .dashCommentsNeedWhitespace, .executableComments, .nestedBlockComments,
    ]

    // 1000 more where block comments are flat, 100 more where the executable comment runs, 10 more where `#` is no
    // comment, 1 more where `--1` is a number.
    static let probe = "SELECT 1 /* /* */ +1000 -- */\n/*! +100 */ #+10\n--1"

    // Any other sum, as from a proxy that rewrites the text, and the error Doris gives for `#` leave every reading open.
    init?(probeAnswer: String?) {
        switch probeAnswer {
        case "1102": self = .mySQL
        case "1011": self = .starRocks
        default: return nil
        }
    }

    // Nil where the server has to be asked: a banner that names no fork is what StarRocks and Doris send too, and iOS
    // takes TiDB from the connection's type.
    static func known(for flavor: MySQLServerFlavor) -> MySQLCommentRules? {
        switch flavor {
        case .mariadb, .oceanbase: .mySQL
        case .mysql, .tidb, .databend, .starrocks: nil
        }
    }

    static func areAsked(of flavor: MySQLServerFlavor) -> Bool {
        flavor == .mysql || flavor.isTiDB || flavor.isStarRocks
    }

    var features: SQLLexicalFeatures {
        switch self {
        case .mySQL: [.hashLineComments, .dashCommentsNeedWhitespace, .executableComments]
        case .starRocks: []
        }
    }
}
