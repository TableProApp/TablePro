import Foundation

/// Where one SQL engine ends a string, a quoted identifier and a comment, as plain data.
///
/// Every reader that walks SQL text takes one of these rather than an engine name, so the statement scanner, the
/// folding scanner, the import parser and the classifiers cannot disagree about where a literal ends. The value
/// carries no behaviour of its own: ``SQLNonCodeSpan`` reads it.
///
/// Which grammar an engine has is ``SQLLexicalProfile``'s question, and which one a gate must read is
/// ``SQLLexicalReadings``'s.
public struct SQLLexicalGrammar: OptionSet, Hashable, Sendable {
    public let rawValue: UInt64

    public init(rawValue: UInt64) {
        self.rawValue = rawValue
    }

    /// `'a\'b'` is one literal: a backslash keeps a single-quoted string open.
    public static let backslashEscapesInSingleQuotes = SQLLexicalGrammar(rawValue: 1 << 0)

    /// `"a\"b"` is one token: a backslash keeps a double-quoted string or identifier open.
    public static let backslashEscapesInDoubleQuotes = SQLLexicalGrammar(rawValue: 1 << 1)

    /// A backslash keeps a backtick-quoted identifier open.
    public static let backslashEscapesInBackticks = SQLLexicalGrammar(rawValue: 1 << 2)

    /// `` `name` `` is a quoted identifier.
    public static let backtickQuotes = SQLLexicalGrammar(rawValue: 1 << 3)

    /// `[name]` is a quoted identifier rather than an array or a subscript.
    public static let bracketQuotedIdentifiers = SQLLexicalGrammar(rawValue: 1 << 4)

    /// `'''...'''` and `"""..."""` are literals a lone quote inside cannot end.
    public static let tripleQuotedStrings = SQLLexicalGrammar(rawValue: 1 << 5)

    /// `E'...'` is a literal a backslash escapes in, whatever plain literals do.
    public static let escapeStringPrefix = SQLLexicalGrammar(rawValue: 1 << 6)

    /// Oracle's `q'[...]'` literal, whose body runs to the matching delimiter followed by a quote.
    public static let alternativeQuoting = SQLLexicalGrammar(rawValue: 1 << 7)

    /// `$$...$$` is a literal whose body nothing inside can end. `$name` stays a variable.
    public static let untaggedDollarQuotes = SQLLexicalGrammar(rawValue: 1 << 8)

    /// `$$...$$` and `$tag$...$tag$` are literals whose body nothing inside can end.
    public static let taggedDollarQuotes = SQLLexicalGrammar(rawValue: 1 << 9)

    /// `/* /* */ */` is one comment: a block comment closes only when every comment opened inside it has.
    public static let nestedBlockComments = SQLLexicalGrammar(rawValue: 1 << 10)

    /// `#` starts a comment that runs to the end of the line.
    public static let hashLineComments = SQLLexicalGrammar(rawValue: 1 << 11)

    /// `//` starts a comment that runs to the end of the line.
    public static let doubleSlashLineComments = SQLLexicalGrammar(rawValue: 1 << 12)

    /// MySQL's `/*! ... */` and `/*M! ... */`: the server runs the body, so it is code rather than a comment.
    public static let executableComments = SQLLexicalGrammar(rawValue: 1 << 13)

    /// A line holding only `/` ends the statement, as SQL*Plus reads it.
    public static let slashLineTerminators = SQLLexicalGrammar(rawValue: 1 << 14)

    /// `$` and `#` continue an identifier, so `V$SESSION` is one word, and `$` may start a conditional compilation
    /// directive such as `$IF`.
    public static let dollarAndHashInIdentifiers = SQLLexicalGrammar(rawValue: 1 << 15)

    /// A `;` inside a PL/SQL unit belongs to the unit, which ``PLSQLUnitTracker`` decides.
    public static let plsqlBlocks = SQLLexicalGrammar(rawValue: 1 << 16)

    /// A script line `DELIMITER //` changes the statement terminator, as the `mysql` client reads it.
    public static let delimiterDirective = SQLLexicalGrammar(rawValue: 1 << 17)

    /// `--` starts a comment only when a space or a control character follows it, so `1--1` is arithmetic.
    public static let dashCommentsNeedWhitespace = SQLLexicalGrammar(rawValue: 1 << 18)

    /// SQLite's Tcl-style parameter: `$name(...)` runs to the `)`, quotes and semicolons included.
    public static let parenthesizedParameterNames = SQLLexicalGrammar(rawValue: 1 << 19)

    /// `]]` inside `[...]` stands for one `]` rather than closing the identifier.
    public static let doubledClosingBracketEscapes = SQLLexicalGrammar(rawValue: 1 << 20)

    /// A carriage return on its own ends a line comment, as a line feed does.
    public static let carriageReturnEndsLineComments = SQLLexicalGrammar(rawValue: 1 << 21)

    /// A line holding only `GO` ends the batch, as sqlcmd and SQL Server Management Studio read it; the server never
    /// sees it. The line may add a repeat count and a `--` comment, and nothing else.
    public static let batchSeparatorLines = SQLLexicalGrammar(rawValue: 1 << 22)

    /// A statement ends where the engine's parser can begin another, with or without a `;`, so `SELECT 1` followed by
    /// `DROP TABLE t` is two statements. ``SQLUnterminatedStatements`` finds where they begin.
    public static let unterminatedStatements = SQLLexicalGrammar(rawValue: 1 << 23)

    /// The `;` that ends a `MERGE` belongs to it, because the engine refuses a `MERGE` without one, as T-SQL does.
    public static let terminatedMergeStatements = SQLLexicalGrammar(rawValue: 1 << 24)

    public static let sqlScriptBlocks = SQLLexicalGrammar(rawValue: 1 << 25)

    /// `BEGIN BATCH ... APPLY BATCH` is one statement whose `;`s belong to it, as CQL reads a batch; see
    /// ``CQLBatchTracker``. Only the curated CQL grammar carries it, so the kit has no feature for it.
    public static let cqlBatches = SQLLexicalGrammar(rawValue: 1 << 26)

    /// `#` and `@` continue a name after its first character, so T-SQL's `Part#` and `c@d` are one name each. Only the
    /// curated T-SQL grammar carries it, so the kit has no feature for it.
    public static let hashAndAtInIdentifiers = SQLLexicalGrammar(rawValue: 1 << 27)

    /// `⟨name⟩`, U+27E8 to U+27E9, is a quoted identifier, as SurrealQL reads it. Curated only.
    public static let angleQuotedIdentifiers = SQLLexicalGrammar(rawValue: 1 << 28)

    /// A backslash keeps an angle-quoted identifier open. Curated only, as the quote itself is.
    public static let backslashEscapesInAngleQuotes = SQLLexicalGrammar(rawValue: 1 << 29)

    /// CockroachDB's `b'...'` byte literal, which a backslash escapes in as it does in `E'...'`. `B'...'` is a bit
    /// string and takes no escape. Curated only.
    public static let escapeBytesPrefix = SQLLexicalGrammar(rawValue: 1 << 30)

    /// A number's `e` takes the sign after it whether or not a digit follows, as T-SQL reads `1E+`, so the `--` of
    /// `1E--1` is that sign and a minus rather than a comment. Curated only.
    public static let exponentSignsNeedNoDigits = SQLLexicalGrammar(rawValue: 1 << 31)

    /// A form feed ends a line comment, as Databend's tokenizer reads `--[^\n\f]*`. Curated only.
    public static let formFeedEndsLineComments = SQLLexicalGrammar(rawValue: 1 << 32)

    /// The only body written outside a literal is the `BEGIN ATOMIC ... END` of a `CREATE FUNCTION` or a
    /// `CREATE PROCEDURE`, as PostgreSQL writes it, so any other `begin` in a definition is a name. Curated only.
    public static let atomicRoutineBodies = SQLLexicalGrammar(rawValue: 1 << 33)

    /// The only body is the `BEGIN ... END` of a `CREATE TRIGGER`, as in SQLite. Curated only.
    public static let triggerBodies = SQLLexicalGrammar(rawValue: 1 << 34)

    /// A statement may stand wherever a value may, as in SurrealQL, so `SELECT * FROM t WHERE (DELETE t)` deletes.
    /// ``SQLEmbeddedStatements`` finds them. Only the curated SurrealQL grammar carries it, so the kit has no feature
    /// for it.
    public static let statementsAsValues = SQLLexicalGrammar(rawValue: 1 << 35)

    /// A statement in brackets is a table, as on CockroachDB, so `SELECT * FROM [DELETE FROM t RETURNING id]` deletes.
    /// ``SQLEmbeddedStatements`` finds them. Only the curated CockroachDB grammar carries it, so the kit has no feature
    /// for it.
    public static let bracketedStatementSources = SQLLexicalGrammar(rawValue: 1 << 36)

    /// `->>` chains statements the engine runs in order, as Snowflake's pipe operator does, so `SHOW TABLES ->> DROP
    /// TABLE t` is two statements. ``SQLPipeOperatorChain`` finds each one. Only the curated Snowflake grammar carries
    /// it, so the kit has no feature for it.
    public static let pipeOperatorChains = SQLLexicalGrammar(rawValue: 1 << 37)

    // `--` is code, as in Cypher's `(a)--(b)`. Only the curated Cypher grammar carries it, so the kit has no feature.
    public static let withoutDashComments = SQLLexicalGrammar(rawValue: 1 << 38)

    /// A `'...'` after a line break carries on an `E'...'`, or CockroachDB's `b'...'`, with its backslash escapes, as
    /// PostgreSQL's `quotecontinue` reads it, so `E'x'` + line break + `'\'; ...'` is one literal. Curated only.
    public static let escapeStringContinuations = SQLLexicalGrammar(rawValue: 1 << 39)

    /// A gate also reads the text the way Databend's own tokenizer does, as ``DatabendStatementReadings`` writes it out,
    /// since no other fact here says that a hint's body is tokens or that a stage name keeps a quote. Curated only.
    public static let databendTokens = SQLLexicalGrammar(rawValue: 1 << 40)

    /// A script reads as psql reads it: `COPY ... FROM STDIN` takes the lines after its own as rows, up to a line
    /// holding only `\.`, and pg_dump's `\restrict` and `\unrestrict` lines run nothing, as no meta-command runs here.
    /// See ``SQLPsqlScript``. Curated only.
    public static let psqlScripts = SQLLexicalGrammar(rawValue: 1 << 41)

    /// The non-ASCII spaces ``SQLNonCodeSpan/spacesBeforeLexing`` lists end a name, as DuckDB turns them into spaces
    /// before it lexes where its pre-lexing pass sees no quote, so `x` + U+200B + `E'...'` is a name and an escape
    /// string. PostgreSQL reads every byte from 0x80 up as part of a name. Measured on DuckDB 1.5.4 and 2.0.0 and
    /// PostgreSQL 17.11. That pass reads quotes its own way, so DuckDB's profile also doubts this fact. Curated only.
    public static let nonASCIISpacesEndNames = SQLLexicalGrammar(rawValue: 1 << 42)

    // `BT` and `ET` begin and end a transaction, as Teradata reads them; anywhere else they are names. Curated only.
    public static let transactionShortForms = SQLLexicalGrammar(rawValue: 1 << 43)

    /// A routine's body is one statement, as MySQL's `routine_body` reads it, and a compound one holds the `;`s inside
    /// it: `IF ... END IF`, `WHILE ... END WHILE`, `LOOP ... END LOOP` and `REPEAT ... END REPEAT` as `BEGIN ... END`
    /// does. A `SET` outside the return type starts the body, so a `begin` after it is a name. Measured on MariaDB
    /// 13.0.2. Curated only.
    public static let compoundStatementBodies = SQLLexicalGrammar(rawValue: 1 << 44)

    // A binary constant goes on after a backslash and a line break, as T-SQL's `\` rule splits `0xabc\` + `def`.
    // Curated only.
    public static let backslashContinuesBinaryConstants = SQLLexicalGrammar(rawValue: 1 << 45)

    // A number after a currency sign is money and takes no exponent, so `$1EXEC` is `$1` and `EXEC`. Curated only.
    public static let moneyWithoutExponents = SQLLexicalGrammar(rawValue: 1 << 46)

    // After a number with a point, `e` takes its sign with no digit after it, as MySQL's lexer reads `1.e-`, so the
    // `--` of `1.e-- 1` is that sign and a minus. Curated only.
    public static let pointedExponentSignsNeedNoDigits = SQLLexicalGrammar(rawValue: 1 << 47)

    // An empty exponent's sign stays a sign only before a one-character token, as MariaDB reads `1.e+-- 1`.
    // Curated only.
    public static let emptyExponentsEndInOneCharacterTokens = SQLLexicalGrammar(rawValue: 1 << 48)

    // A keyword may be spelled with a letter whose upper case is ASCII, `ıNTO` for `INTO`. Curated only.
    public static let uppercaseFoldedKeywords = SQLLexicalGrammar(rawValue: 1 << 49)

    // A keyword may be spelled with a letter whose lower case is ASCII, `İNTO`, or a Kelvin sign for a `K`. Curated only.
    public static let lowercaseFoldedKeywords = SQLLexicalGrammar(rawValue: 1 << 50)

    // ASCII controls and non-ASCII symbols are name characters, as DuckDB 2.0's tokenizer reads them. Curated only.
    public static let symbolsAndControlsInNames = SQLLexicalGrammar(rawValue: 1 << 51)

    // `$tag$` is a ClickHouse heredoc: the tag runs to the next `$` and holds only ASCII letters, digits and `_`, a
    // `$` whose closer never comes is code, and a `$` inside a letter-led word continues it. Curated only.
    public static let heredocDollarQuotes = SQLLexicalGrammar(rawValue: 1 << 52)

    // `‘...’` is a string and `“...”` a quoted name, with no escape, as ClickHouse reads them. Curated only.
    public static let curlyQuotes = SQLLexicalGrammar(rawValue: 1 << 53)

    // U+0085, U+2028 and U+2029 end a line comment, as SurrealDB's lexer is taken to read them. Curated only.
    public static let unicodeLineBreaksEndLineComments = SQLLexicalGrammar(rawValue: 1 << 54)

    // `/.../` is a regex literal where a value stands, as in SurrealQL, so a quote inside one quotes nothing.
    // Curated only.
    public static let slashRegexLiterals = SQLLexicalGrammar(rawValue: 1 << 55)

    // A heredoc's tag is any text up to the next `$`, as ClickHouse releases before the word-only rule read `$--$`.
    // Curated only.
    public static let heredocTagsTakeAnyText = SQLLexicalGrammar(rawValue: 1 << 56)

    // A full-width `／` or `－` may start a comment, as in Oracle's `／* ... */` and `－- ...`. Measured on 11.2.
    // Curated only.
    public static let wideCommentOpeners = SQLLexicalGrammar(rawValue: 1 << 57)

    /// Standard SQL: quotes close only on a doubled quote, `--` and flat `/* */` are the only comments.
    public static let ansi: SQLLexicalGrammar = []

    public var dollarQuoteStyle: SqlDollarQuote.Style? {
        if contains(.heredocDollarQuotes) { return .heredoc }
        if contains(.taggedDollarQuotes) { return .tagged }
        if contains(.untaggedDollarQuotes) { return .untagged }
        return nil
    }

    /// A single body form holds no other body, so nothing nests inside it.
    public var hasSingleBodyForm: Bool {
        !isDisjoint(with: [.atomicRoutineBodies, .triggerBodies])
    }

    public func backslashEscapes(inQuote quote: UInt16) -> Bool {
        switch quote {
        case SqlLexer.singleQuote:
            return contains(.backslashEscapesInSingleQuotes)
        case SqlLexer.doubleQuote:
            return contains(.backslashEscapesInDoubleQuotes)
        case SqlLexer.backtick:
            return contains(.backslashEscapesInBackticks)
        default:
            return false
        }
    }

    public func isQuote(_ character: UInt16) -> Bool {
        character == SqlLexer.singleQuote
            || character == SqlLexer.doubleQuote
            || (character == SqlLexer.backtick && contains(.backtickQuotes))
    }
}
