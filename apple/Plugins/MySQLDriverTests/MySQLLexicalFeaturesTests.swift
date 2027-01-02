import TableProPluginKit
import Testing

struct MySQLLexicalFeaturesTests {
    @Test("NO_BACKSLASH_ESCAPES from the server status turns the backslash off in both string quotes")
    func mySQLSessionState() {
        let off = MySQLLexicalFeatures.features(for: .mysql, noBackslashEscapes: true)
        #expect(!off.contains(.backslashEscapesInSingleQuotes))
        #expect(!off.contains(.backslashEscapesInDoubleQuotes))
        #expect(MySQLLexicalFeatures.features(for: .mysql, noBackslashEscapes: false) == MySQLLexicalFeatures.mySQL)
        #expect(MySQLLexicalFeatures.sessionState(noBackslashEscapes: nil) == nil)
        #expect(MySQLLexicalFeatures.features(for: .databend, noBackslashEscapes: true) == MySQLLexicalFeatures.databend)
    }
}

struct MySQLCommentRulesTests {
    @Test("The server's one answer says how it reads each comment", arguments: [
        ("1102", MySQLCommentRules.mySQL),
        ("1011", MySQLCommentRules.starRocks),
    ])
    func answers(answer: String, rules: MySQLCommentRules) {
        #expect(MySQLCommentRules(probeAnswer: answer) == rules)
    }

    @Test("Any other answer settles nothing", arguments: [nil, "", "0", "1", "11", "102", "1002", "1101", "1111", "1102.0", "x"])
    func oddAnswers(answer: String?) {
        #expect(MySQLCommentRules(probeAnswer: answer) == nil)
    }

    @Test("A server that only says it is MySQL has to be asked")
    func askedServers() {
        #expect(MySQLCommentRules.known(for: .mysql) == nil)
        #expect(MySQLCommentRules.known(for: .mariadb) == .mySQL)
    }

    @Test("The session reports the comment rules only once they are known")
    func sessionState() {
        #expect(MySQLLexicalFeatures.sessionState(noBackslashEscapes: nil, comments: nil) == nil)
        let known = MySQLLexicalFeatures.sessionState(noBackslashEscapes: nil, comments: .starRocks)
        #expect(known?.determined == MySQLCommentRules.facts)
        #expect(known?.enabled.isEmpty == true)
        let both = MySQLLexicalFeatures.sessionState(noBackslashEscapes: false, comments: .mySQL)
        #expect(both?.enabled == MySQLCommentRules.mySQL.features.union(.backslashEscapesInSingleQuotes))
    }

    @Test("A statement is split the way the server answered")
    func features() {
        let starRocks = MySQLLexicalFeatures.features(for: .mysql, noBackslashEscapes: nil, comments: .starRocks)
        #expect(starRocks.isDisjoint(with: MySQLCommentRules.facts))
        #expect(MySQLLexicalFeatures.features(for: .starrocks, noBackslashEscapes: nil) == starRocks)
    }

    @Test("A read runs again after a lost connection by the rules of its server")
    func replay() {
        let read = "SELECT a FROM t # purge(old) next"
        #expect(mysqlStatementIsSafeToReplay(read, comments: .mySQL))
        #expect(!mysqlStatementIsSafeToReplay(read, comments: nil))
    }
}
