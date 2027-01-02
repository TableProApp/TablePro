import Foundation

/// What TablePro knows about one engine's lexing: the grammar it splits with, and the facts it cannot settle alone.
///
/// A fact lands in ``undetermined`` for one of two reasons. Either the server decides it per session, as MySQL's
/// `NO_BACKSLASH_ESCAPES`, PostgreSQL's `standard_conforming_strings` and Dameng's `BACKSLASH_ESCAPE` do, or nobody has
/// measured it against a live server. Either way a gate reads both values, which is always the safe direction: an
/// extra reading can only raise the statement count and the tier. `scripts/probes/check-sql-lexical-grammar.sh` re-measures
/// the facts marked measured below.
public struct SQLLexicalProfile: Sendable, Hashable {
    public let grammar: SQLLexicalGrammar

    /// Whole grammars the engine may be running instead of ``grammar``, as Spanner does per database.
    public let alternatives: [SQLLexicalGrammar]

    public let undetermined: SQLLexicalGrammar

    // The facts that tell ``grammar`` and ``alternatives`` apart and never change while a connection lasts: StarRocks
    // and Doris answer a connection whose type is MySQL.
    public let decidedByServer: SQLLexicalGrammar

    private let readingsByServer: [SQLLexicalGrammar: [SQLLexicalGrammar]]

    /// Every combination of the undetermined facts over ``grammar`` and each alternative, ``grammar`` first.
    public let readings: [SQLLexicalGrammar]

    public init(
        grammar: SQLLexicalGrammar,
        alternatives: [SQLLexicalGrammar] = [],
        undetermined: SQLLexicalGrammar = [],
        decidedByServer: SQLLexicalGrammar = []
    ) {
        self.grammar = grammar
        self.alternatives = alternatives
        self.undetermined = undetermined
        self.decidedByServer = decidedByServer
        self.readings = Self.readings(of: grammar, alternatives: alternatives, undetermined: undetermined)
        let open = undetermined.subtracting(decidedByServer)
        let bases = decidedByServer.isEmpty ? [] : [grammar] + alternatives
        self.readingsByServer = Dictionary(
            bases.map { ($0.intersection(decidedByServer), Self.readings(of: $0, alternatives: [], undetermined: open)) },
            uniquingKeysWith: { first, _ in first }
        )
    }

    // Narrower than ``readings`` only once `session` settled every fact in ``decidedByServer`` as a known server does.
    public func readings(for session: SQLSessionLexicalFacts?) -> [SQLLexicalGrammar] {
        guard !decidedByServer.isEmpty, let session, session.determined.isSuperset(of: decidedByServer) else {
            return readings
        }
        return readingsByServer[session.enabled.intersection(decidedByServer)] ?? readings
    }

    private static func readings(
        of grammar: SQLLexicalGrammar,
        alternatives: [SQLLexicalGrammar],
        undetermined: SQLLexicalGrammar
    ) -> [SQLLexicalGrammar] {
        let bits = (0..<UInt64.bitWidth).map { SQLLexicalGrammar(rawValue: 1 << $0) }.filter { undetermined.contains($0) }
        var subsets: [SQLLexicalGrammar] = [[]]
        for bit in bits {
            subsets += subsets.map { $0.union(bit) }
        }
        var seen: Set<SQLLexicalGrammar> = [grammar]
        var result = [grammar]
        for base in [grammar] + alternatives {
            for subset in subsets {
                let reading = base.subtracting(undetermined).union(subset)
                if seen.insert(reading).inserted {
                    result.append(reading)
                }
            }
        }
        return result
    }

    public static func curated(forDatabaseTypeId typeId: String) -> SQLLexicalProfile? {
        profiles[typeId]
    }

    /// A query language several engines share, named as a plugin's `EditorLanguage.custom` names it, so an engine
    /// TablePro does not curate still lexes as its language does.
    public static func curated(forQueryLanguage language: String) -> SQLLexicalProfile? {
        language == "cypher" ? cypherProfile : nil
    }

    /// The database type ids the curated table covers.
    public static var curatedDatabaseTypeIds: Set<String> {
        Set(profiles.keys)
    }

    /// Every reading of every curated engine, the readings a gate has to take for an engine it knows nothing about.
    /// A PL/SQL unit grammar is left out: it chooses statement boundaries rather than token rules, and an unknown
    /// engine keeps the routine-body boundaries every non-Oracle engine has. So is T-SQL's statement that needs no
    /// terminator, which would make every `open`, `close` or `return` column an unknown engine names a statement of its
    /// own; an engine that runs statements without one says so through its plugin. A `MERGE` that keeps its `;` is left
    /// out for the same reason: an engine that refuses one without it says so through its plugin. So is a CQL batch,
    /// which would read one statement where an unknown engine may run several. So are the two single body forms, which
    /// would cut the `BEGIN ... END` body of an engine that has the usual one. So is MySQL's compound statement body,
    /// which would hold a `LOOP` or a `WHILE ... DO` open past the `;` an unknown engine ends it at. So is a statement
    /// inside another, which would make every `update` or `access` column an unknown engine names a write, and Snowflake's
    /// pipe operator, which would cut a statement at the `->>` that is JSON's operator on an unknown engine. So are
    /// psql's `COPY` rows, which would hide lines an unknown engine runs as statements.
    public static let everyKnownReading: [SQLLexicalGrammar] = {
        var seen: Set<SQLLexicalGrammar> = []
        var result: [SQLLexicalGrammar] = []
        for typeId in profiles.keys.sorted() {
            guard let profile = profiles[typeId] else { continue }
            for reading in profile.readings {
                let unitless = reading.subtracting([
                    .plsqlBlocks, .delimiterDirective, .unterminatedStatements, .terminatedMergeStatements,
                    .sqlScriptBlocks, .cqlBatches, .atomicRoutineBodies, .triggerBodies, .compoundStatementBodies,
                    .statementsAsValues, .bracketedStatementSources, .pipeOperatorChains, .psqlScripts,
                    // An unknown engine reads `BT` and `ET` as names, not as transaction control.
                    .transactionShortForms,
                    // A regex is SurrealQL's, and reading one elsewhere would refuse every `/` near a literal.
                    .slashRegexLiterals,
                ])
                if seen.insert(unitless).inserted {
                    result.append(unitless)
                }
            }
        }
        return result
    }()

    // MARK: - Grammars

    /// PostgreSQL 17.11, measured: a backslash is literal under `standard_conforming_strings`, block comments nest,
    /// `$tag$` takes non-ASCII and case-sensitive tags, `E'\''` escapes, a `'...'` after a line break continues an
    /// `E'...'` with its escapes, a vertical tab before the break too, a carriage return ends `--`, and `#` and `//`
    /// are operators. From its grammar: a routine's body is a literal or `BEGIN ATOMIC ... END`.
    static let postgreSQL: SQLLexicalGrammar = [
        .taggedDollarQuotes, .nestedBlockComments, .escapeStringPrefix, .escapeStringContinuations,
        .carriageReturnEndsLineComments, .atomicRoutineBodies, .psqlScripts,
    ]

    /// CockroachDB, from its scanner: PostgreSQL's grammar, and a `b'...'` byte literal read by the routine that reads
    /// `e'...'`, so `b'\''` escapes and a `'...'` after a line break continues either one. It takes only blanks
    /// between the two, not a comment or a vertical tab, and refuses a text where PostgreSQL's rule joins and its own
    /// does not, since two literals cannot stand side by side. Not measured.
    static let cockroachDB: SQLLexicalGrammar = postgreSQL.union(.escapeBytesPrefix)

    /// MySQL 8.4.11 and MariaDB 11.8.9, measured: a backslash escapes in `'` and `"` strings and is literal in a
    /// backtick identifier, block comments do not nest, `#` is a comment, `/*! */` runs, `--` needs whitespace after
    /// it, and only a line feed ends a line comment. From the MySQL 8.4 manual, and by hand on MariaDB 13.0.2 (the probe
    /// does not check it): a routine's body is one statement, which may be a compound one.
    static let mySQL: SQLLexicalGrammar = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backtickQuotes, .hashLineComments,
        .executableComments, .dashCommentsNeedWhitespace, .delimiterDirective, .compoundStatementBodies,
    ]

    // StarRocks 3.5.21 and 4.1.10, measured: `#` starts no comment, `--` needs no whitespace after it, `/*! */` is a
    // plain comment and a carriage return ends `--`. The rest is MySQL's.
    static let starRocks: SQLLexicalGrammar = mySQL
        .subtracting([.hashLineComments, .executableComments, .dashCommentsNeedWhitespace])
        .union(.carriageReturnEndsLineComments)

    // Doris 2.1.7 and 4.1.6, measured: as StarRocks, but block comments nest and `#` is an error.
    static let doris: SQLLexicalGrammar = starRocks.union(.nestedBlockComments)

    /// SQLite 3.54, measured: brackets and backticks quote identifiers, `]]` does not escape, a backslash is literal,
    /// a Tcl-style `$name(...)` parameter swallows quotes and semicolons, and only a line feed ends `--`. From its
    /// grammar: only a trigger has a body.
    static let sqlite: SQLLexicalGrammar = [
        .backtickQuotes, .bracketQuotedIdentifiers, .parenthesizedParameterNames, .triggerBodies,
    ]

    /// DuckDB 2.0.0, measured: lexes strings, comments and dollar quotes as PostgreSQL does, except that a backtick
    /// quotes a name and a `'...'` after a line break is a string of its own, not part of an `E'...'`. 1.5.4 continues
    /// the `E'...'` as PostgreSQL does, a registry plugin built before 2.0 links 1.5, and `enable_legacy_parser` brings
    /// 1.5's parser back on 2.0, so a gate reads both. It has no `BEGIN ... END` body, so it takes PostgreSQL's
    /// narrower fact. Both versions turn the non-ASCII spaces into blanks before they lex, outside the quotes their
    /// pre-lexing pass sees.
    static let duckDB: SQLLexicalGrammar = [
        .taggedDollarQuotes, .nestedBlockComments, .escapeStringPrefix, .backtickQuotes,
        .carriageReturnEndsLineComments, .atomicRoutineBodies, .nonASCIISpacesEndNames, .symbolsAndControlsInNames,
    ]

    /// Oracle 23.26, measured: a backslash is literal, block comments do not nest, `q'[...]'` is a literal, `$` and
    /// `#` continue an identifier, and only a line feed ends `--`.
    static let oracle: SQLLexicalGrammar = [
        .alternativeQuoting, .slashLineTerminators, .dollarAndHashInIdentifiers, .plsqlBlocks, .wideCommentOpeners,
    ]

    /// DM8 V8, measured in compatibility modes 0, 2, 4 and 7: `q'[...]'` is a literal, `//` is a comment, block
    /// comments do not nest, `$` and `#` continue an identifier, a carriage return ends a line comment, and a
    /// backslash is literal unless the server runs with `BACKSLASH_ESCAPE = 1`, which the plugin detects at connect.
    static let dameng: SQLLexicalGrammar = [
        .alternativeQuoting, .doubleSlashLineComments, .dollarAndHashInIdentifiers, .carriageReturnEndsLineComments,
    ]

    /// Azure SQL Edge 15.0 (the SQL Server 2019 engine), measured: brackets quote identifiers and `]]` escapes, block
    /// comments nest, a backslash is literal, a carriage return ends `--`, and T-SQL has no `$$`, `#` or `//` comment.
    /// A `GO` line is sqlcmd's, not the server's: sent to it, Azure SQL Edge answers Msg 102 and runs nothing. A
    /// statement needs no `;`: `SELECT 1` followed by `DROP TABLE t` runs both. A `MERGE` is the exception, and one
    /// sent without its `;` fails the whole batch with Msg 10713. An exponent takes its sign with no digit after it:
    /// `1E+DELETE` runs the `DELETE`. Whether it takes the first `-` of a `--` that way is not measured.
    public static let sqlServer: SQLLexicalGrammar = [
        .bracketQuotedIdentifiers, .doubledClosingBracketEscapes, .nestedBlockComments,
        .carriageReturnEndsLineComments, .batchSeparatorLines, .unterminatedStatements, .terminatedMergeStatements,
        .hashAndAtInIdentifiers,
    ]

    /// Spanner's GoogleSQL dialect on the emulator, measured, and BigQuery by the ZetaSQL grammar the two share: a
    /// backslash escapes in every quote including backticks, `'''` and `"""` literals, `#` comments, flat block
    /// comments.
    static let googleSQL: SQLLexicalGrammar = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backslashEscapesInBackticks,
        .backtickQuotes, .tripleQuotedStrings, .hashLineComments,
    ]

    /// Spanner's PostgreSQL dialect on the emulator, measured: lexes as PostgreSQL does.
    static let spannerPostgreSQL: SQLLexicalGrammar = [
        .taggedDollarQuotes, .nestedBlockComments, .escapeStringPrefix, .atomicRoutineBodies,
    ]

    /// ClickHouse, from its syntax reference: a backslash escapes in strings and in both quoted identifier forms, `#`
    /// and `--` are comments, and `$heredoc$` bodies are literals. `//` is a comment too: the reference leaves it out,
    /// but its `Lexer.cpp` reads it to the end of the line and has no `//` operator, so no reading takes it for code.
    /// Not measured.
    static let clickHouse: SQLLexicalGrammar = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backslashEscapesInBackticks,
        .backtickQuotes, .hashLineComments, .doubleSlashLineComments, .taggedDollarQuotes, .heredocDollarQuotes,
        .curlyQuotes,
    ]

    /// Snowflake, from its reference: a backslash escapes in single-quoted strings, `$$` bodies are literals, `//`
    /// is a comment, and the pipe operator `->>` chains statements that run in order, so `SHOW TABLES ->> DROP TABLE t`
    /// runs both. Not measured.
    static let snowflake: SQLLexicalGrammar = [
        .backslashEscapesInSingleQuotes, .untaggedDollarQuotes, .doubleSlashLineComments, .pipeOperatorChains,
    ]

    /// Databend, from its tokenizer: a backslash escapes in `'` and `"`, backticks quote identifiers, `$$` bodies
    /// are literals, and a form feed ends `--` as a line feed does. A hint's body, a stage name and a comment of an
    /// older release follow rules no fact here holds, so a gate also reads the server's own tokens, measured on 1.2.880
    /// and 1.2.958 by `scripts/probes/check-databend-lexing.sh`.
    static let databend: SQLLexicalGrammar = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backtickQuotes, .untaggedDollarQuotes,
        .formFeedEndsLineComments, .databendTokens,
    ]

    /// CQL for Cassandra and ScyllaDB, from the reference: `$$` bodies are literals, `//` is a comment, and a
    /// `BEGIN BATCH ... APPLY BATCH` holds the `;` after each statement inside it. Not measured.
    static let cql: SQLLexicalGrammar = [.untaggedDollarQuotes, .doubleSlashLineComments, .cqlBatches]

    /// SurrealQL, from its reference and lexer: a backslash escapes in both quotes and in a backtick identifier, which
    /// has no doubled-backtick form and is how the plugin's `SurrealQL.quoteIdentifier` writes a name, `⟨⟩` quotes an
    /// identifier too, `#`, `//` and `--` are comments, and a statement is a value. Not measured.
    static let surrealQL: SQLLexicalGrammar = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backslashEscapesInBackticks,
        .backtickQuotes, .angleQuotedIdentifiers, .backslashEscapesInAngleQuotes, .hashLineComments,
        .doubleSlashLineComments, .statementsAsValues, .slashRegexLiterals,
    ]

    // Cypher, from the Neo4j manual: a backslash escapes in both quotes, backticks quote names, `//` is a comment and
    // `--` is a pattern. Not measured.
    static let cypher: SQLLexicalGrammar = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backtickQuotes, .doubleSlashLineComments,
        .withoutDashComments,
    ]

    private static let cypherProfile = SQLLexicalProfile(
        grammar: cypher,
        undetermined: keywordFolds.union(.carriageReturnEndsLineComments)
    )

    // Only SQL Server was measured to read a keyword in ASCII alone, so elsewhere a gate also reads the case folds.
    private static let keywordFolds: SQLLexicalGrammar = [.uppercaseFoldedKeywords, .lowercaseFoldedKeywords]

    // Neither of MySQL's empty exponent rules was measured on a server.
    private static let mySQLEmptyExponents: SQLLexicalGrammar = [
        .pointedExponentSignsNeedNoDigits, .emptyExponentsEndInOneCharacterTokens,
    ]

    static let mySQLServerFacts: SQLLexicalGrammar = [
        .hashLineComments, .dashCommentsNeedWhitespace, .executableComments, .nestedBlockComments,
    ]

    /// DynamoDB, from the driver's statement forms: a request is `<Action> {JSON}`, and a backslash escapes inside a
    /// JSON string. PartiQL, the other form, documents only a doubled quote, so plain ANSI is kept as an alternative
    /// and a gate reads both. Not measured.
    static let dynamoDB: SQLLexicalGrammar = [.backslashEscapesInDoubleQuotes]

    static let sapHana: SQLLexicalGrammar = [.dollarAndHashInIdentifiers, .sqlScriptBlocks]

    // InfluxQL escapes with a backslash in both quotes (measured on 2.9.1 and 3.12.2), Flux comments with `//`, and
    // 3.x SQL is plain ANSI, the alternative a gate also reads.
    static let influxDB: SQLLexicalGrammar = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .doubleSlashLineComments,
    ]

    /// Engines whose statements are commands or JSON documents rather than SQL. Their splitting is what it has always
    /// been: a backslash escapes inside any quote, as it does in JSON and in `redis-cli`.
    static let commandLine: SQLLexicalGrammar = [
        .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .backslashEscapesInBackticks,
        .backtickQuotes,
    ]

    private static let profiles: [String: SQLLexicalProfile] = {
        Dictionary(uniqueKeysWithValues: measuredProfiles.map { typeId, profile in
            guard typeId != "SQL Server" else { return (typeId, profile) }
            let folded = SQLLexicalProfile(
                grammar: profile.grammar,
                alternatives: profile.alternatives,
                undetermined: profile.undetermined.union(keywordFolds),
                decidedByServer: profile.decidedByServer
            )
            return (typeId, folded)
        })
    }()

    private static let measuredProfiles: [String: SQLLexicalProfile] = {
        let postgreSQLFamily = SQLLexicalProfile(grammar: postgreSQL, undetermined: [.backslashEscapesInSingleQuotes])
        // OceanBase 4.3.5 answers a MySQL connection too and ends `--` at a carriage return, measured.
        let mySQLFamily = SQLLexicalProfile(
            grammar: mySQL,
            alternatives: [starRocks, doris],
            undetermined: mySQLEmptyExponents.union([
                .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .carriageReturnEndsLineComments,
            ]),
            decidedByServer: mySQLServerFacts
        )
        let mySQLCompatible = SQLLexicalProfile(
            grammar: mySQL,
            undetermined: mySQLEmptyExponents.union([
                .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .dashCommentsNeedWhitespace,
                .executableComments, .carriageReturnEndsLineComments,
            ]),
            decidedByServer: mySQLServerFacts
        )
        let sqliteFamily = SQLLexicalProfile(grammar: sqlite)
        let cqlFamily = SQLLexicalProfile(grammar: cql, undetermined: [.carriageReturnEndsLineComments])
        let commandLineFamily = SQLLexicalProfile(grammar: commandLine)
        let trinoFamily = SQLLexicalProfile(grammar: .ansi, undetermined: [.carriageReturnEndsLineComments])
        return [
            "PostgreSQL": postgreSQLFamily,
            "Greenplum": postgreSQLFamily,
            "AlloyDB": postgreSQLFamily,
            "Citus": postgreSQLFamily,
            "PGlite": postgreSQLFamily,
            "KingbaseES": SQLLexicalProfile(
                grammar: postgreSQL,
                undetermined: [
                    .backslashEscapesInSingleQuotes, .alternativeQuoting, .plsqlBlocks,
                    .slashLineTerminators, .dollarAndHashInIdentifiers, .escapeStringContinuations,
                ]
            ),
            "Redshift": SQLLexicalProfile(
                grammar: postgreSQL,
                undetermined: [
                    .backslashEscapesInSingleQuotes, .nestedBlockComments, .escapeStringPrefix,
                    .escapeStringContinuations,
                ]
            ),
            "CockroachDB": SQLLexicalProfile(
                grammar: cockroachDB.union(.bracketedStatementSources),
                undetermined: [.nestedBlockComments, .taggedDollarQuotes, .carriageReturnEndsLineComments]
            ),
            "MySQL": SQLLexicalProfile(
                grammar: mySQL,
                alternatives: [starRocks, doris],
                undetermined: mySQLEmptyExponents.union([
                    .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .taggedDollarQuotes,
                    .carriageReturnEndsLineComments,
                ]),
                decidedByServer: mySQLServerFacts
            ),
            "MariaDB": mySQLFamily,
            "TiDB": SQLLexicalProfile(
                grammar: mySQL,
                alternatives: [starRocks, doris],
                undetermined: mySQLCompatible.undetermined,
                decidedByServer: mySQLServerFacts
            ),
            "OceanBase": mySQLCompatible,
            "StarRocks": SQLLexicalProfile(
                grammar: starRocks,
                alternatives: [mySQL, doris],
                undetermined: mySQLEmptyExponents.union([
                    .backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes, .carriageReturnEndsLineComments,
                ]),
                decidedByServer: mySQLServerFacts
            ),
            "Databend": SQLLexicalProfile(
                grammar: databend,
                undetermined: [
                    .hashLineComments, .nestedBlockComments, .carriageReturnEndsLineComments, .formFeedEndsLineComments,
                ]
            ),
            "SQLite": sqliteFamily,
            "libSQL": sqliteFamily,
            "Turso": sqliteFamily,
            "Cloudflare D1": sqliteFamily,
            // DuckDB blanks a non-ASCII space only where its own pre-lexing pass is outside a quote, and that pass reads
            // quotes its own way: after `a$$`, `E'\''` or `/* ' */` it keeps the space, a name character again
            // (measured by hand on 1.5.4 and 2.0.0; the probe checks the execution reading only). So a gate reads both.
            "DuckDB": SQLLexicalProfile(
                grammar: duckDB,
                undetermined: [.escapeStringContinuations, .nonASCIISpacesEndNames, .symbolsAndControlsInNames]
            ),
            "Oracle": SQLLexicalProfile(grammar: oracle),
            "Dameng": SQLLexicalProfile(
                grammar: dameng,
                undetermined: [.backslashEscapesInSingleQuotes, .backslashEscapesInDoubleQuotes]
            ),
            "SQL Server": SQLLexicalProfile(
                grammar: sqlServer,
                undetermined: [.exponentSignsNeedNoDigits, .backslashContinuesBinaryConstants, .moneyWithoutExponents]
            ),
            "ClickHouse": SQLLexicalProfile(
                grammar: clickHouse,
                undetermined: [
                    .nestedBlockComments, .taggedDollarQuotes, .heredocDollarQuotes, .heredocTagsTakeAnyText,
                    .curlyQuotes, .carriageReturnEndsLineComments,
                ]
            ),
            "Snowflake": SQLLexicalProfile(
                grammar: snowflake,
                undetermined: [.nestedBlockComments, .carriageReturnEndsLineComments]
            ),
            "BigQuery": SQLLexicalProfile(grammar: googleSQL, undetermined: [.carriageReturnEndsLineComments]),
            "Spanner": SQLLexicalProfile(
                grammar: googleSQL,
                alternatives: [spannerPostgreSQL],
                undetermined: [.carriageReturnEndsLineComments]
            ),
            "Trino": trinoFamily,
            "Presto": trinoFamily,
            "Teradata": SQLLexicalProfile(
                grammar: [.transactionShortForms],
                undetermined: [.nestedBlockComments, .carriageReturnEndsLineComments]
            ),
            "SAP HANA": SQLLexicalProfile(
                grammar: sapHana,
                undetermined: [.nestedBlockComments, .carriageReturnEndsLineComments]
            ),
            "Cassandra": cqlFamily,
            "ScyllaDB": cqlFamily,
            "DynamoDB": SQLLexicalProfile(
                grammar: dynamoDB,
                alternatives: [.ansi],
                undetermined: [.carriageReturnEndsLineComments]
            ),
            "SurrealDB": SQLLexicalProfile(
                grammar: surrealQL,
                undetermined: [
                    .backslashEscapesInBackticks, .backslashEscapesInAngleQuotes, .carriageReturnEndsLineComments,
                    .unicodeLineBreaksEndLineComments,
                ]
            ),
            "Neo4j": cypherProfile,
            "InfluxDB": SQLLexicalProfile(
                grammar: influxDB,
                alternatives: [.ansi],
                undetermined: [.nestedBlockComments, .carriageReturnEndsLineComments]
            ),
            "Redis": commandLineFamily,
            "MongoDB": commandLineFamily,
            "etcd": commandLineFamily,
            "Elasticsearch": commandLineFamily,
            "Typesense": commandLineFamily,
            "Weaviate": commandLineFamily,
            "Qdrant": commandLineFamily,
            "Memcached": commandLineFamily,
            "Kafka": commandLineFamily,
            "Firestore": commandLineFamily,
            "Firebase Realtime Database": commandLineFamily,
            "Bigtable": commandLineFamily,
        ]
    }()
}
