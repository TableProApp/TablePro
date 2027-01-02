import Foundation
@testable import TableProSQLGrammar
import Testing

struct SQLServerCommentRulesTests {
    private static let mySQLServer = SQLSessionLexicalFacts(
        determined: SQLLexicalProfile.mySQLServerFacts,
        enabled: SQLLexicalProfile.mySQLServerFacts.subtracting(.nestedBlockComments)
    )
    private static let starRocksServer = SQLSessionLexicalFacts(
        determined: SQLLexicalProfile.mySQLServerFacts, enabled: []
    )

    private static func readings(_ typeId: String, _ session: SQLSessionLexicalFacts?) -> SQLLexicalReadings {
        SQLLexicalReadings.resolve(databaseTypeId: typeId, declared: nil, session: session)
    }

    private static func statementCounts(_ sql: String, _ readings: SQLLexicalReadings) throws -> Set<Int> {
        let lexings = try #require(readings.lexings(of: sql))
        return Set(lexings.map { SQLStatementClassifier.statements(of: $0.text, grammar: $0.grammar).count })
    }

    @Test("A hash doesn't start a comment on StarRocks, and dashes need no blank")
    func starRocksComments() throws {
        let grammar = try #require(SQLLexicalProfile.curated(forDatabaseTypeId: "StarRocks")).grammar
        #expect(SQLStatementScanner.executableStatements(in: "SELECT 1 # 2; SELECT 3", grammar: grammar).count == 2)
        #expect(SQLStatementScanner.executableStatements(in: "SELECT 1 --1; SELECT 3", grammar: grammar).count == 1)
    }

    @Test("A connection of a MySQL type is read both ways until its server answers", arguments: ["MySQL", "MariaDB", "TiDB"])
    func bothWaysUntilKnown(typeId: String) throws {
        for sql in ["SELECT 1 # 2; SELECT 3", "SELECT 1 --1; SELECT 3"] {
            #expect(try Self.statementCounts(sql, Self.readings(typeId, nil)) == [1, 2])
        }
    }

    @Test("Once the server answered, comments are read its way alone", arguments: ["MySQL", "MariaDB", "TiDB"])
    func oneWayOnceKnown(typeId: String) throws {
        let (mySQL, starRocks) = (Self.readings(typeId, Self.mySQLServer), Self.readings(typeId, Self.starRocksServer))
        #expect(try Self.statementCounts("SELECT 1 # 2; SELECT 3", mySQL) == [1])
        #expect(try Self.statementCounts("SELECT 1 --1; SELECT 3", mySQL) == [2])
        #expect(try Self.statementCounts("SELECT 1 # 2; SELECT 3", starRocks) == [2])
        #expect(try Self.statementCounts("SELECT 1 --1; SELECT 3", starRocks) == [1])
    }

    @Test("StarRocks and OceanBase connections read comments their own way alone once the server answered")
    func otherTypesOnceKnown() throws {
        let starRocks = Self.readings("StarRocks", Self.starRocksServer)
        #expect(try Self.statementCounts("SELECT 1 --1; SELECT 3", Self.readings("StarRocks", nil)) == [1, 2])
        #expect(try Self.statementCounts("SELECT 1 --1; SELECT 3", starRocks) == [1])
        #expect(try Self.statementCounts("SELECT 1 # 2; SELECT 3", starRocks) == [2])
        let oceanBase = Self.readings("OceanBase", Self.mySQLServer)
        #expect(try Self.statementCounts("SELECT 1 --1; SELECT 3", Self.readings("OceanBase", nil)) == [1, 2])
        #expect(try Self.statementCounts("SELECT 1 --1; SELECT 3", oceanBase) == [2])
    }

    @Test("Block comments nest on Doris, so they are read both ways until the server answers")
    func nestedBlockComments() throws {
        let sql = "SELECT 1 /* /* */; SELECT 2 -- */"
        #expect(try Self.statementCounts(sql, Self.readings("MySQL", nil)) == [1, 2])
        #expect(try Self.statementCounts(sql, Self.readings("MySQL", Self.mySQLServer)) == [2])
        #expect(try Self.statementCounts(sql, Self.readings("MySQL", Self.starRocksServer)) == [2])
    }

    @Test("A session that settled only some of the server's facts narrows nothing")
    func partOfTheFactsNarrowsNothing() {
        let part = SQLSessionLexicalFacts(
            determined: [.hashLineComments, .backslashEscapesInSingleQuotes],
            enabled: [.hashLineComments, .backslashEscapesInSingleQuotes]
        )
        #expect(Set(Self.readings("MySQL", part).all) == Set(Self.readings("MySQL", nil).all))
    }

    @Test("The server's facts leave the backslash and the carriage return read both ways")
    func otherFactsStayOpen() {
        let all = Self.readings("MySQL", Self.mySQLServer).all
        for fact in [SQLLexicalGrammar.backslashEscapesInSingleQuotes, .carriageReturnEndsLineComments] {
            #expect(Set(all.map { $0.contains(fact) }) == [true, false])
        }
    }

    @Test("A mix of facts no known server has narrows nothing")
    func mixedFacts() {
        let mixed = SQLSessionLexicalFacts(
            determined: SQLLexicalProfile.mySQLServerFacts, enabled: [.hashLineComments]
        )
        #expect(Set(Self.readings("MySQL", mixed).all).isSuperset(of: Self.readings("MySQL", nil).all))
    }

    @Test("Ordinary MySQL text with comments reads as what it is once the server answered", arguments: [
        "# delete old rows\nSELECT * FROM events",
        "SELECT a--1 FROM t",
        "SELECT * FROM t # drop this later",
    ])
    func ordinaryReads(sql: String) {
        let readings = Self.readings("MySQL", Self.mySQLServer)
        #expect(!SQLStatementClassifier.isWrite(sql, databaseTypeId: "MySQL", readings: readings))
    }
}
