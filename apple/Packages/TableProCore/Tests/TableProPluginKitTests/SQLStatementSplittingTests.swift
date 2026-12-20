//
//  SQLStatementSplittingTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

struct SQLStatementSplittingTests {
    @Test("The engine's own features keep a dollar-quoted body, a nested comment and a bracket whole")
    func featuresKeepEngineLiteralsWhole() {
        #expect(SQLStatementSplitting.statements(in: "SELECT $$a;b$$; SELECT 2", lexicalFeatures: .taggedDollarQuotes)
            == ["SELECT $$a;b$$", "SELECT 2"])
        #expect(SQLStatementSplitting.statements(in: "SELECT $$a;b$$", lexicalFeatures: .untaggedDollarQuotes)
            == ["SELECT $$a;b$$"])
        #expect(SQLStatementSplitting.statements(in: "SELECT $t$a;b$t$", lexicalFeatures: .untaggedDollarQuotes)
            .count == 2)
        #expect(SQLStatementSplitting.statements(in: "SELECT 1 /* /* */ ; */", lexicalFeatures: .nestedBlockComments)
            == ["SELECT 1 /* /* */ ; */"])
        #expect(SQLStatementSplitting.statements(in: "SELECT [a;b]", lexicalFeatures: .bracketQuotedIdentifiers)
            == ["SELECT [a;b]"])
    }

    @Test("A backslash keeps a string open only where the features say so")
    func featuresDecideTheBackslash() {
        #expect(SQLStatementSplitting.statements(in: "SELECT 'a\\'; SELECT 2", lexicalFeatures: []).count == 2)
        #expect(SQLStatementSplitting.statements(
            in: "SELECT 'a\\'; SELECT 2'",
            lexicalFeatures: .backslashEscapesInSingleQuotes
        ).count == 1)
    }

    // Measured on DuckDB 1.5.4 and 2.0.0, the engine whose plugin reads E'...' through the kit.
    @Test("A prefix glued to a name is part of it, and the non-ASCII spaces DuckDB blanks end the name")
    func prefixAfterAName() {
        let duckDB: SQLLexicalFeatures = [.taggedDollarQuotes, .nestedBlockComments, .escapeStringPrefix, .backtickQuotes]
        for glue in ["$", "\u{E9}", "\u{2019}", "\u{FF0C}"] {
            #expect(SQLStatementSplitting.statements(
                in: "SELECT x\(glue)e'\\'; DROP TABLE t; SELECT 'x'",
                lexicalFeatures: duckDB
            ).count == 3, "\(glue)")
        }
        for space in ["\u{00A0}", "\u{200B}", "\u{2060}", "\u{3000}", "\u{FEFF}"] {
            #expect(SQLStatementSplitting.statements(
                in: "SELECT varchar\(space)E'\\''; DROP TABLE t; SELECT 'x'",
                lexicalFeatures: duckDB
            ).count == 3, "\(space.unicodeScalars.first.map { String($0.value, radix: 16) } ?? "")")
        }
        #expect(SQLStatementSplitting.statements(
            in: "SELECT 1 AS a,\u{200B}$$'$$; DROP TABLE t; SELECT 'x'",
            lexicalFeatures: duckDB
        ).count == 3)
        let oracle: SQLLexicalFeatures = [.alternativeQuoting, .dollarAndHashInIdentifiers]
        #expect(SQLStatementSplitting.statements(in: "SELECT x#q'['; SELECT 2 --]'", lexicalFeatures: oracle).count == 2)
        #expect(SQLStatementSplitting.statements(in: "SELECT x#q'['; SELECT 2 --]'", lexicalFeatures: .alternativeQuoting)
            .count == 1)
    }

    @Test("A DuckDB name holds an ASCII control character, so no dollar quote or E'...' starts after one")
    func controlCharacterInADuckDBName() {
        let duckDB: SQLLexicalFeatures = [.taggedDollarQuotes, .nestedBlockComments, .escapeStringPrefix, .backtickQuotes]
        for control in ["\u{01}", "\u{08}", "\u{0E}", "\u{1F}", "\u{7F}"] {
            #expect(SQLStatementSplitting.statements(
                in: "SELECT 1 AS x\(control)$$; DROP TABLE t; --$$",
                lexicalFeatures: duckDB
            ).count == 2)
            #expect(SQLStatementSplitting.statements(
                in: "SELECT x\(control)e'\\'; DROP TABLE t; --'",
                lexicalFeatures: duckDB
            ).count == 2)
        }
        for space in ["\t", "\u{0B}", "\u{0C}", " "] {
            #expect(SQLStatementSplitting.statements(
                in: "SELECT 1 AS x,\(space)$$; DROP TABLE t; --$$",
                lexicalFeatures: duckDB
            ).count == 1)
        }
        #expect(SQLStatementSplitting.statements(
            in: "SELECT 1 AS x\u{01}$$; DROP TABLE t; --$$",
            lexicalFeatures: .taggedDollarQuotes
        ).count == 1)
    }

    @Test("SQLite's $name(...) parameter keeps a semicolon, and a $ inside a name starts none")
    func featuresReadParenthesizedParameters() {
        #expect(SQLStatementSplitting.statements(in: "SELECT $a(;)", lexicalFeatures: .parenthesizedParameterNames)
            == ["SELECT $a(;)"])
        #expect(SQLStatementSplitting.statements(
            in: "SELECT x$y(\"')\"); SELECT 2 --\"",
            lexicalFeatures: .parenthesizedParameterNames
        ) == ["SELECT x$y(\"')\")", "SELECT 2 --\""])
    }

    @Test("Leading comments are read by the engine's own comment rules")
    func featuresStripTheEnginesComments() {
        #expect(SQLStatementSplitting.stripLeadingComments("# a\nSELECT 1", lexicalFeatures: .hashLineComments)
            == "SELECT 1")
        #expect(SQLStatementSplitting.stripLeadingComments("# a\nSELECT 1", lexicalFeatures: []) == "# a\nSELECT 1")
        #expect(SQLStatementSplitting.stripLeadingComments(
            "/*!40101 SET x = 1 */",
            lexicalFeatures: .executableComments
        ) == "/*!40101 SET x = 1 */")
    }

    @Test("A batch splits on the semicolons that are separators")
    func splitsOnSeparators() {
        #expect(SQLStatementSplitting.statements(in: "SELECT 1; SELECT 2;") == ["SELECT 1", "SELECT 2"])
        #expect(SQLStatementSplitting.statements(in: "SELECT ';'") == ["SELECT ';'"])
        #expect(SQLStatementSplitting.statements(in: "   ;  ; ").isEmpty)
    }

    @Test("A comment in front of a statement is dropped")
    func leadingCommentsAreDropped() {
        #expect(SQLStatementSplitting.statements(in: "-- note\nSELECT 1") == ["SELECT 1"])
        #expect(SQLStatementSplitting.statements(in: "/* note */ SELECT 1") == ["SELECT 1"])
        #expect(SQLStatementSplitting.statements(in: "# note\nSELECT 1") == ["SELECT 1"])
        #expect(SQLStatementSplitting.statements(in: "/* only a comment */").isEmpty)
    }

    @Test("The * of a comment's opener does not close it, and the / of its closer opens nothing")
    func commentOpenerDoesNotCloseItself() {
        #expect(SQLStatementSplitting.stripLeadingComments("/*/ -- */ COMMIT") == "COMMIT")
        #expect(SQLStatementSplitting.stripLeadingComments("/**/ COMMIT") == "COMMIT")
        #expect(SQLStatementSplitting.statements(in: "/*/ ; */ COMMIT") == ["COMMIT"])
        #expect(SQLStatementSplitting.statements(in: "SELECT 2 /**/* 3; COMMIT") == ["SELECT 2 /**/* 3", "COMMIT"])
    }

    /// `/*!40101 ... */` is SQL, not a comment: MySQL runs the body on any server at or above the
    /// version, MariaDB spells its own `/*M!100301 ... */`, and mysqldump writes its entire
    /// preamble that way. Dropping them as comments left the MySQL driver blind to every `SET` a
    /// restore ran, so it read the session as holding nothing.
    @Test("A version-gated comment is kept, because the server executes it")
    func executableCommentsAreKept() {
        #expect(
            SQLStatementSplitting.statements(in: "/*!40101 SET NAMES utf8 */;")
                == ["/*!40101 SET NAMES utf8 */"]
        )
        #expect(
            SQLStatementSplitting.statements(in: "/*M!100301 SET @x = 1 */;")
                == ["/*M!100301 SET @x = 1 */"]
        )
        #expect(
            SQLStatementSplitting.statements(in: "/*! SET @x = 1 */; SELECT 1")
                == ["/*! SET @x = 1 */", "SELECT 1"]
        )
    }

    @Test("A run version-gated comment lexes its body as code, and a lowercase /*m! is a plain comment")
    func executableCommentBodyIsCode() {
        let mySQL: SQLLexicalFeatures = [.executableComments, .hashLineComments, .dashCommentsNeedWhitespace]
        #expect(
            SQLStatementSplitting.statements(in: "/*! /* ' */ SELECT 1 */; SELECT 2", lexicalFeatures: mySQL)
                == ["/*! /* ' */ SELECT 1 */", "SELECT 2"]
        )
        #expect(
            SQLStatementSplitting.statements(in: "/*! SELECT 1 # '\n */; SELECT 2", lexicalFeatures: mySQL)
                == ["/*! SELECT 1 # '\n */", "SELECT 2"]
        )
        #expect(
            SQLStatementSplitting.statements(in: "/*m! note */ CREATE TEMPORARY TABLE t (a INT)", lexicalFeatures: mySQL)
                == ["CREATE TEMPORARY TABLE t (a INT)"]
        )
    }

    @Test("Every control character after -- starts a MySQL comment, U+007F among them")
    func deleteAfterDashesStartsAComment() {
        for control in ["\u{01}", "\u{7F}"] {
            #expect(
                SQLStatementSplitting.statements(
                    in: "SELECT 1 --\(control)'\n; SELECT 2 -- '", lexicalFeatures: .dashCommentsNeedWhitespace
                ).count == 2
            )
        }
    }

    /// Keeping it must not make it read as a transaction statement here. The keyword is no longer
    /// the first word of the statement, and closing already requires the whole statement to be
    /// one. `MySQLSessionFootprint` reads the body itself, because MySQL does run it; every other
    /// caller treats the whole thing as a statement it does not recognise.
    ///
    /// `/*! */ COMMIT` is the case that tells the two implementations apart: stripping the
    /// comment left a bare `COMMIT` and read as `.closes`.
    @Test("A transaction keyword around a version-gated comment does not close a transaction")
    func executableCommentsNeverClose() {
        #expect(SQLTransactionTracking.effect(of: "BEGIN; /*! */ COMMIT") == .opens)
        #expect(SQLTransactionTracking.effect(of: "/*! */ COMMIT") == .unchanged)
        #expect(SQLTransactionTracking.effect(of: "BEGIN; /*!40101 COMMIT */") == .opens)
        #expect(SQLTransactionTracking.effect(of: "/*!40101 COMMIT */") == .unchanged)
    }
}
