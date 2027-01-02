import Foundation
import os
@testable import TablePro
import TableProPluginKit
import TableProSQLGrammar
import Testing

private final class AnsweringDriver: PluginDriverStub, @unchecked Sendable {
    private let answer: OSAllocatedUnfairLock<PluginSessionLexicalState?>

    init(_ state: PluginSessionLexicalState?) {
        answer = OSAllocatedUnfairLock(initialState: state)
    }

    var sessionLexicalState: PluginSessionLexicalState? {
        get { answer.withLock { $0 } }
        set { answer.withLock { $0 = newValue } }
    }
}

struct ServerLexicalFactsTests {
    private static let facts: SQLLexicalFeatures = [
        .hashLineComments, .dashCommentsNeedWhitespace, .executableComments, .nestedBlockComments,
    ]
    private static let mySQL = PluginSessionLexicalState(
        determined: facts, enabled: facts.subtracting(.nestedBlockComments)
    )
    private static let starRocks = PluginSessionLexicalState(determined: facts, enabled: [])
    private static let script = "SELECT 1 # 2; SELECT 3"

    private let servers = ServerLexicalFacts()

    private func connect(_ driver: AnsweringDriver, type: DatabaseType = .mysql) -> UUID {
        let connection = TestFixtures.makeConnection(database: "app", type: type)
        servers.follow(
            PluginDriverAdapter(connection: connection, pluginDriver: driver),
            databaseType: type,
            connectionId: connection.id
        )
        return connection.id
    }

    private func isMultiStatement(on connectionId: UUID) -> Bool {
        QueryClassifier.isMultiStatement(
            Self.script,
            databaseType: .mysql,
            readings: SQLLexicalResolver.readings(for: .mysql, connectionId: connectionId, servers: servers)
        )
    }

    @Test("A connection reads comments the way its own server does")
    func perConnection() {
        let (mySQL, starRocks) = (connect(AnsweringDriver(Self.mySQL)), connect(AnsweringDriver(Self.starRocks)))
        #expect(!isMultiStatement(on: mySQL))
        #expect(isMultiStatement(on: starRocks))
    }

    @Test("A server that has not answered, or a connection nobody knows, is read every way")
    func unanswered() {
        #expect(isMultiStatement(on: connect(AnsweringDriver(nil))))
        #expect(isMultiStatement(on: UUID()))
    }

    @Test("The driver is asked each time, since it may reconnect to another server")
    func reconnect() {
        let driver = AnsweringDriver(Self.mySQL)
        let connectionId = connect(driver)
        #expect(!isMultiStatement(on: connectionId))
        driver.sessionLexicalState = nil
        #expect(isMultiStatement(on: connectionId))
        driver.sessionLexicalState = Self.starRocks
        #expect(isMultiStatement(on: connectionId))
    }

    @Test("A connection that closed leaves no answer behind")
    func closed() {
        let connectionId = connect(AnsweringDriver(Self.mySQL))
        servers.follow(nil, databaseType: nil, connectionId: connectionId)
        #expect(isMultiStatement(on: connectionId))
    }

    @Test("Without a connection, text is read every way a connected server of that type reads it")
    func withoutConnection() {
        func isMultiStatement() -> Bool {
            let readings = SQLLexicalResolver.readings(inUseFor: .mysql, servers: servers)
            return QueryClassifier.isMultiStatement(Self.script, databaseType: .mysql, readings: readings)
        }
        #expect(isMultiStatement())
        _ = connect(AnsweringDriver(Self.mySQL))
        #expect(!isMultiStatement())
        _ = connect(AnsweringDriver(Self.starRocks))
        #expect(isMultiStatement())
    }

    @Test("Ordinary MySQL text with comments reads as what it is once the server answered", arguments: [
        "# delete old rows\nSELECT * FROM events",
        "SELECT a--1 FROM t",
        "SELECT * FROM t # drop this later",
    ])
    func ordinaryText(sql: String) {
        let readings = SQLLexicalResolver.readings(
            for: .mysql, connectionId: connect(AnsweringDriver(Self.mySQL)), servers: servers
        )
        #expect(QueryClassifier.classifyTier(sql, databaseType: .mysql, readings: readings) == .safe)
        #expect(!QueryClassifier.isMultiStatement(sql, databaseType: .mysql, readings: readings))
    }

    @Test("Another engine keeps its own readings")
    func otherEngines() {
        let connectionId = connect(AnsweringDriver(Self.mySQL), type: .postgresql)
        #expect(
            SQLLexicalResolver.readings(for: .postgresql, connectionId: connectionId, servers: servers)
                == SQLLexicalResolver.readings(for: .postgresql)
        )
    }
}
