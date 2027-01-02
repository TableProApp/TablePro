import Foundation

/// The lexical facts a driver learned from its own session, such as MySQL's `NO_BACKSLASH_ESCAPES` from the status
/// flags of the last reply.
public struct SQLSessionLexicalFacts: Sendable, Hashable {
    /// The facts the session settled.
    public let determined: SQLLexicalGrammar

    /// The settled facts that hold. Anything outside ``determined`` is ignored.
    public let enabled: SQLLexicalGrammar

    public init(determined: SQLLexicalGrammar, enabled: SQLLexicalGrammar) {
        self.determined = determined
        self.enabled = enabled.intersection(determined)
    }

    public func applied(to grammar: SQLLexicalGrammar) -> SQLLexicalGrammar {
        grammar.subtracting(determined).union(enabled)
    }
}

/// Every way an engine could lex a text, and the one it is split with for execution.
///
/// A gate never trusts a single reading where the engine could be using another: it classifies under every reading in
/// ``all`` and takes the worst, the highest statement count and the most severe tier. That covers a fact a server
/// decides per session and a driver did not report, a fact nobody measured, and an engine TablePro does not know at
/// all. Execution splits with ``execution`` alone, because a statement can only be sent one way.
///
/// A fact the session reported never narrows what a gate reads, except those its server decides for as long as the
/// connection lasts, ``SQLLexicalProfile/decidedByServer``. It widens it when it disagrees with the curated reading,
/// and it chooses ``execution``. Narrowing would be wrong twice over: MySQL applies a `SET sql_mode` to the rest of
/// the same call, and its status flag after connect does not yet show a mode `init_connect` set, both measured on 8.4
/// and 11.8.
public struct SQLLexicalReadings: Sendable, Hashable {
    public let execution: SQLLexicalGrammar

    /// Every plausible reading, ``execution`` first.
    public let all: [SQLLexicalGrammar]

    public init(execution: SQLLexicalGrammar, all: [SQLLexicalGrammar]) {
        self.execution = execution
        self.all = Self.deduplicated([execution] + all)
    }

    public static func single(_ grammar: SQLLexicalGrammar) -> SQLLexicalReadings {
        SQLLexicalReadings(execution: grammar, all: [grammar])
    }

    public var isAmbiguous: Bool {
        all.count > 1
    }

    /// Resolves the readings for a connection: the curated profile when TablePro knows the engine or the query language
    /// its plugin names, which wins over anything a plugin declares because a registry plugin may be built against an
    /// older kit; otherwise what the plugin declared; otherwise every grammar TablePro knows, split for execution as
    /// standard SQL.
    public static func resolve(
        databaseTypeId: String,
        queryLanguage: String? = nil,
        declared: SQLLexicalGrammar?,
        session: SQLSessionLexicalFacts?
    ) -> SQLLexicalReadings {
        let base = baseReadings(
            databaseTypeId: databaseTypeId, queryLanguage: queryLanguage, declared: declared, session: session
        )
        guard let session else { return base }
        let execution = session.applied(to: base.execution)
        return SQLLexicalReadings(execution: execution, all: base.all)
    }

    /// The readings that can lex `text` differently from each other, execution first.
    ///
    /// A fact no character in `text` can trigger is dropped from every reading before they are compared, so a query
    /// with no backslash is lexed once however many backslash rules are in doubt.
    public func distinct(for text: String) -> [SQLLexicalGrammar] {
        guard isAmbiguous else { return all }
        let relevant = SQLLexicalRelevance.facts(triggeredBy: text as NSString)
        return Self.deduplicated(all.map { $0.intersection(relevant) })
    }

    /// Every text a gate reads for `text`: under each reading in ``distinct(for:)``, each text a server may run from
    /// it, as ``SQLExecutableCommentReadings`` gives them, under the first reading of Databend's grammar each text
    /// ``DatabendStatementReadings`` writes out, and under a reading that blanks non-ASCII spaces each text DuckDB's
    /// own pass leaves. Lazy, so a gate that has its answer stops early. Nil when the text sets more versions or
    /// features than a gate reads, may hold a SurrealQL regex no reading follows, or holds more ClickHouse heredoc
    /// openers than a gate searches, which the gate answers as its worst case.
    public func lexings(of text: String) -> AnySequence<SQLLexing>? {
        var readings: [(grammar: SQLLexicalGrammar, texts: AnySequence<String>)] = []
        var readsDatabendTokens = false
        let grammars = distinct(for: text)
        if grammars.contains(where: { $0.contains(.heredocDollarQuotes) }),
           ClickHouseHeredoc.openerCount(in: text as NSString, limit: Self.maximumHeredocOpeners)
           > Self.maximumHeredocOpeners {
            return nil
        }
        for grammar in grammars {
            guard !SQLSlashRegexLiterals.mayHideCode(in: text, grammar: grammar) else { return nil }
            guard let texts = SQLExecutableCommentReadings.texts(of: text, grammar: grammar) else { return nil }
            // The tokens do not depend on the grammar, and the first reading cuts the statements as the app does.
            guard grammar.contains(.databendTokens), !readsDatabendTokens else {
                readings.append((grammar, AnySequence(texts)))
                continue
            }
            readsDatabendTokens = true
            let databend = AnySequence { DatabendStatementReadings.texts(of: text, grammar: grammar).makeIterator() }
            readings.append((grammar, AnySequence([AnySequence(texts), databend].joined())))
        }
        let written = readings.lazy.flatMap { reading in
            reading.texts.lazy.map { SQLLexing(grammar: reading.grammar, text: $0) }
        }
        // DuckDB settles each non-ASCII space alone, so what it lexes may be under no reading of the text as written.
        let execution = execution
        let blanked = grammars.lazy.flatMap { grammar in
            DuckDBUnicodeSpaces.lexings(of: text, grammar: grammar, execution: execution)
        }
        return AnySequence([AnySequence(written), AnySequence(blanked)].joined())
    }

    // Each heredoc opener is a search to the end of the text for its closer.
    static let maximumHeredocOpeners = 64

    private static func baseReadings(
        databaseTypeId: String,
        queryLanguage: String?,
        declared: SQLLexicalGrammar?,
        session: SQLSessionLexicalFacts?
    ) -> SQLLexicalReadings {
        if let profile = SQLLexicalProfile.curated(forDatabaseTypeId: databaseTypeId)
            ?? queryLanguage.flatMap({ SQLLexicalProfile.curated(forQueryLanguage: $0) }) {
            let readings = profile.readings(for: session)
            return SQLLexicalReadings(execution: readings.first ?? profile.grammar, all: readings)
        }
        if let declared {
            return .single(declared)
        }
        return SQLLexicalReadings(execution: .ansi, all: SQLLexicalProfile.everyKnownReading)
    }

    private static func deduplicated(_ grammars: [SQLLexicalGrammar]) -> [SQLLexicalGrammar] {
        var seen: Set<SQLLexicalGrammar> = []
        return grammars.filter { seen.insert($0).inserted }
    }
}

/// A text read by one grammar.
public struct SQLLexing: Sendable, Hashable {
    public let grammar: SQLLexicalGrammar
    public let text: String

    public init(grammar: SQLLexicalGrammar, text: String) {
        self.grammar = grammar
        self.text = text
    }
}

/// Which lexical facts a text could possibly exercise, found in one pass over its UTF-16 units.
enum SQLLexicalRelevance {
    private static let openBracket = UInt16(UnicodeScalar("[").value)
    private static let at = UInt16(UnicodeScalar("@").value)
    private static let colon = UInt16(UnicodeScalar(":").value)
    private static let capitalE = UInt16(UnicodeScalar("E").value)
    private static let smallE = UInt16(UnicodeScalar("e").value)
    private static let capitalG = UInt16(UnicodeScalar("G").value)
    private static let smallG = UInt16(UnicodeScalar("g").value)
    private static let plus = UInt16(UnicodeScalar("+").value)

    // ı and ſ upper-case to ASCII; İ and the Kelvin sign lower-case to it.
    private static let upperCaseFolds: Set<UInt16> = [0x0131, 0x017F]
    private static let lowerCaseFolds: Set<UInt16> = [0x0130, 0x212A]
    private static let curlyQuotes: Set<UInt16> = [0x2018, 0x2019, 0x201C, 0x201D]
    private static let unicodeLineBreaks: Set<UInt16> = [0x0085, 0x2028, 0x2029]

    static func facts(triggeredBy text: NSString) -> SQLLexicalGrammar {
        let length = text.length
        var facts: SQLLexicalGrammar = [
            .plsqlBlocks, .delimiterDirective, .unterminatedStatements, .terminatedMergeStatements,
            .sqlScriptBlocks, .cqlBatches, .atomicRoutineBodies, .triggerBodies, .compoundStatementBodies,
            .statementsAsValues, .pipeOperatorChains, .databendTokens, .psqlScripts, .transactionShortForms,
        ]
        var blockCommentOpeners = 0
        var index = 0
        while index < length {
            let unit = text.character(at: index)
            let next: UInt16 = index + 1 < length ? text.character(at: index + 1) : 0
            switch unit {
            case SqlLexer.backslash:
                facts.formUnion([
                    .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backslashEscapesInBackticks,
                    .backslashEscapesInAngleQuotes, .escapeStringPrefix, .escapeBytesPrefix, .escapeStringContinuations,
                ])
                if next == SqlLexer.newline || next == SqlLexer.carriageReturn {
                    facts.insert(.backslashContinuesBinaryConstants)
                }
            case SqlLexer.backtick:
                facts.insert(.backtickQuotes)
            case SqlLexer.openAngleQuote:
                facts.insert(.angleQuotedIdentifiers)
            case openBracket:
                facts.formUnion([
                    .bracketQuotedIdentifiers, .doubledClosingBracketEscapes, .bracketedStatementSources,
                ])
            case SqlLexer.singleQuote, SqlLexer.doubleQuote:
                if next == unit, index + 2 < length, text.character(at: index + 2) == unit {
                    facts.insert(.tripleQuotedStrings)
                }
            case SqlDollarQuote.dollar:
                facts.formUnion([
                    .untaggedDollarQuotes, .taggedDollarQuotes, .heredocDollarQuotes, .heredocTagsTakeAnyText,
                    .dollarAndHashInIdentifiers, .parenthesizedParameterNames, .moneyWithoutExponents,
                ])
            case SqlLexer.hash:
                facts.formUnion([
                    .hashLineComments, .dollarAndHashInIdentifiers, .parenthesizedParameterNames, .hashAndAtInIdentifiers,
                ])
            case at:
                facts.formUnion([.parenthesizedParameterNames, .hashAndAtInIdentifiers])
            case colon:
                facts.insert(.parenthesizedParameterNames)
            case SqlLexer.slash:
                facts.formUnion([.slashLineTerminators, .slashRegexLiterals])
                if next == SqlLexer.slash { facts.insert(.doubleSlashLineComments) }
                if next == SqlLexer.star {
                    blockCommentOpeners += 1
                    facts.insert(.executableComments)
                }
            case SqlLexer.dash where next == SqlLexer.dash:
                facts.formUnion([.dashCommentsNeedWhitespace, .withoutDashComments])
                if index > 0, [capitalE, smallE].contains(text.character(at: index - 1)) {
                    facts.formUnion([
                        .exponentSignsNeedNoDigits, .pointedExponentSignsNeedNoDigits,
                        .emptyExponentsEndInOneCharacterTokens,
                    ])
                }
                if index > 1, [plus, SqlLexer.dash].contains(text.character(at: index - 1)),
                   [capitalE, smallE].contains(text.character(at: index - 2)) {
                    facts.formUnion([.pointedExponentSignsNeedNoDigits, .emptyExponentsEndInOneCharacterTokens])
                }
            case SqlLexer.carriageReturn:
                facts.insert(.carriageReturnEndsLineComments)
            case SqlLexer.formFeed:
                facts.insert(.formFeedEndsLineComments)
            case SqlLexer.smallQ, SqlLexer.capitalQ:
                if next == SqlLexer.singleQuote { facts.insert(.alternativeQuoting) }
            case capitalG, smallG:
                facts.insert(.batchSeparatorLines)
            case let space where space >= 0xA0 && SQLNonCodeSpan.spacesBeforeLexing.contains(space):
                facts.insert(.nonASCIISpacesEndNames)
            case let unit where upperCaseFolds.contains(unit):
                facts.insert(.uppercaseFoldedKeywords)
            case let unit where lowerCaseFolds.contains(unit):
                facts.insert(.lowercaseFoldedKeywords)
            case let unit where curlyQuotes.contains(unit):
                facts.insert(.curlyQuotes)
            case SqlLexer.wideDash where next == SqlLexer.dash, SqlLexer.wideSlash where next == SqlLexer.star:
                facts.insert(.wideCommentOpeners)
            case let unit where unicodeLineBreaks.contains(unit):
                facts.insert(.unicodeLineBreaksEndLineComments)
            default:
                break
            }
            if SQLNonCodeSpan.isControlOrSymbolNameUnit(unit) {
                facts.insert(.symbolsAndControlsInNames)
            }
            if unit > 0x7F, TSQLTokens.isCurrencySign(unit) {
                facts.insert(.moneyWithoutExponents)
            }
            index += 1
        }
        if blockCommentOpeners > 1 {
            facts.insert(.nestedBlockComments)
        }
        return facts
    }
}
