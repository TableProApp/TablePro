//
//  QueryClassifierCypherGateTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProSQLGrammar
import Testing

struct QueryClassifierCypherGateTests {
    private let fileOrCodeRefusal = ExternalStatementGateError.denied(String(
        localized: """
        Statements that read or write files, or that run server-side code, cannot be sent \
        from outside the app. Run this one in TablePro instead.
        """
    ))

    private func refusal(_ query: String, externalAccess: ExternalAccessLevel = .readOnly) -> ExternalStatementGateError? {
        let statement = ExternalStatementGate.Statement(
            sql: query,
            connectionId: UUID(),
            databaseType: .neo4j,
            externalAccess: externalAccess,
            loadsExtensions: false,
            allowsDestructive: false,
            allowsMultiStatement: ExternalStatementGate.acceptsScripts(on: .neo4j)
        )
        do {
            _ = try ExternalStatementGate.classify(statement)
            return nil
        } catch let error as ExternalStatementGateError {
            return error
        } catch {
            return nil
        }
    }

    private func tier(_ query: String) -> QueryTier {
        QueryClassifier.classifyTier(query, databaseType: .neo4j)
    }

    @Test("A quote, backtick or comment opener with a combining mark after it still opens", arguments: [
        "WITH '\u{301}' AS x LOAD CSV FROM 'file:///secrets.csv' AS line RETURN line",
        "WITH \"\u{301}\" AS x LOAD CSV FROM 'file:///secrets.csv' AS line RETURN line",
        "MATCH (n:`\u{301}`) WITH n LOAD CSV FROM 'file:///x.csv' AS l RETURN l //`",
        "/*\u{301} ' */ LOAD CSV FROM 'file:///x.csv' AS l RETURN l //'",
        "WITH 'a' AS x LOAD CSV FROM 'file:///secrets.csv' AS line RETURN line"
    ])
    func combiningMarkAfterADelimiter(query: String) {
        #expect(QueryClassifier.reachesFilesystemOrExecutesCode(query, databaseType: .neo4j))
        #expect(refusal(query) == fileOrCodeRefusal)
    }

    @Test("A clause behind a combining mark or U+1FEF keeps its tier")
    func clauseBehindAMarkKeepsItsTier() {
        #expect(tier("/*\u{301} ' */ TERMINATE TRANSACTIONS 't' //'") == .write)
        #expect(tier("/*\u{301} CREATE ' */ DROP DATABASE neo4j //'") == .destructive)
        #expect(tier("MATCH (n) /*\u{301} ' */ SET n.x = 1 //'") == .write)
        #expect(QueryClassifier.isDangerousQuery("CREATE (:Log) WITH '\u{301}' AS x MATCH (n) DETACH DELETE n //'", databaseType: .neo4j))
        // As a Character U+1FEF equals a backtick. For the server it is one more character of the name.
        #expect(QueryClassifier.isDangerousQuery("MATCH (n:`a\u{1FEF}`) DETACH DELETE n //`", databaseType: .neo4j))
        #expect(tier("CALL db.labels\u{301}.drop()") == .write)
    }

    @Test("A decomposed accent does not cut a name in two")
    func decomposedAccentStaysOneName() {
        #expect(!QueryClassifier.isWriteQuery("MATCH (n:E\u{301}merge) RETURN n.pre\u{301}set AS re\u{301}set", databaseType: .neo4j))
    }

    @Test("A // comment ends only at a line feed or a carriage return", arguments: [
        "\u{2028}", "\u{2029}", "\u{85}", "\u{0B}", "\u{0C}"
    ])
    func lineCommentKeepsOtherSeparators(separator: String) {
        let load = "// customers\(separator)'\nLOAD CSV FROM \"file:///customers.csv\" AS line RETURN line // '"
        #expect(refusal(load) == fileOrCodeRefusal)
        let drop = "// cleanup\(separator)MATCH (n) SET n.seen = true '\nDROP DATABASE sales // '"
        #expect(refusal(drop, externalAccess: .readWrite) == .denied(ExternalStatementGate.destructiveRefusal))
        #expect(QueryClassifier.isDangerousQuery("MATCH (n) SET n.seen = true // mark\(separator)'\nDETACH DELETE n // '", databaseType: .neo4j))
    }

    @Test("A // comment ends at a line feed, a carriage return or both", arguments: ["\n", "\r", "\r\n"])
    func lineCommentEndsAtALineBreak(lineBreak: String) {
        #expect(QueryClassifier.reachesFilesystemOrExecutesCode(
            "// customers\(lineBreak)LOAD CSV FROM 'file:///c.csv' AS line RETURN line", databaseType: .neo4j
        ))
        #expect(QueryClassifier.isDangerousQuery("MATCH (n) // every node\(lineBreak)DETACH DELETE n", databaseType: .neo4j))
        #expect(!QueryClassifier.isWriteQuery("RETURN 1 // note\(lineBreak)'DETACH DELETE n // '", databaseType: .neo4j))
    }

    @Test("Whitespace only Cypher skips still separates a command from its object", arguments: [
        "\u{1C}", "\u{1D}", "\u{1E}", "\u{1F}", "\u{180E}", "\\u001F"
    ])
    func cypherOnlyWhitespace(separator: String) {
        let writes = [
            "TERMINATE\(separator)TRANSACTIONS 'neo4j-transaction-123'",
            "SHOW TRANSACTIONS YIELD transactionId AS id TERMINATE\(separator)TRANSACTIONS id YIELD message RETURN id, message",
            "STOP\(separator)DATABASE orders",
            "START\(separator)DATABASE sales",
            "RENAME\(separator)USER alice TO mallory",
            "ENABLE\(separator)SERVER 'abc'",
            "DEALLOCATE\(separator)DATABASES FROM SERVER 's1'",
            "REALLOCATE\(separator)DATABASES"
        ]
        for query in writes {
            #expect(tier(query) == .write, "\(query.debugDescription)")
            #expect(refusal(query) == .denied(String(localized: "This connection is read only for external clients.")))
        }
    }

    @Test("Cypher-only whitespace in a read leaves it a read")
    func cypherOnlyWhitespaceInARead() {
        #expect(!QueryClassifier.isWriteQuery("MATCH (n)\u{1F}RETURN 'STOP\u{1F}DATABASE', n.\u{1F}delete", databaseType: .neo4j))
        #expect(!QueryClassifier.isWriteQuery("CALL\u{1F}db.labels()", databaseType: .neo4j))
    }

    @Test("Replacing a database, alias, user or role drops it first", arguments: [
        "CREATE OR REPLACE DATABASE customers",
        "create or replace database customers WAIT",
        "CREATE OR\nREPLACE /* all of it */ DATABASE `customers` TOPOLOGY 1 PRIMARY",
        "CYPHER 5 CREATE OR REPLACE DATABASE customers",
        "CREATE \\u004fR REPLACE DATABASE customers",
        "MATCH (n) RETURN n; CREATE OR REPLACE DATABASE customers",
        "CREATE OR REPLACE COMPOSITE DATABASE customers",
        "CREATE OR REPLACE ALIAS archive FOR DATABASE neo4j",
        "CREATE OR REPLACE USER alice SET PASSWORD 'secret'",
        "CREATE OR REPLACE ROLE reader"
    ])
    func replacingIsDestructive(query: String) {
        #expect(tier(query) == .destructive)
        #expect(QueryClassifier.isDangerousQuery(query, databaseType: .neo4j))
    }

    @Test("A caller that may not send DROP DATABASE may not send CREATE OR REPLACE DATABASE")
    func gateRefusesReplacingADatabase() {
        #expect(refusal("CREATE OR REPLACE DATABASE customers", externalAccess: .readWrite)
            == .denied(ExternalStatementGate.destructiveRefusal))
    }

    @Test("A create that replaces nothing stays a write", arguments: [
        "CREATE DATABASE customers IF NOT EXISTS",
        "CREATE COMPOSITE DATABASE customers",
        "CREATE (c:Customer {name: 'or replace database'})",
        "MATCH (c:Customer) WHERE c.create OR c.replace CREATE (c)-[:IN]->(:Database)",
        "CREATE (n) RETURN n.a OR replace('a', 'b', 'c')",
        "MERGE (c:Customer {id: 1}) ON CREATE SET c.new = true"
    ])
    func createStaysAWrite(query: String) {
        #expect(tier(query) == .write)
    }

    @Test("A DELETE that nothing before it narrows asks first", arguments: [
        "MATCH (n) CALL { WITH n DETACH DELETE n } IN TRANSACTIONS OF 10000 ROWS",
        "MATCH (n) CALL (n) { DETACH DELETE n } IN TRANSACTIONS",
        "CALL { MATCH (n) DETACH DELETE n }",
        "MATCH (n) WITH n, {batch: 1} AS options DETACH DELETE n",
        "MATCH (n) DETACH DELETE n RETURN count(*) AS gone LIMIT 1",
        "MATCH (n) DETACH DELETE n WITH count(*) AS gone WHERE gone >= 0 RETURN gone",
        "MATCH (n) DETACH DELETE n RETURN {}",
        "MATCH (n {id: 1}) DELETE n RETURN 1 AS gone UNION MATCH (m) DETACH DELETE m RETURN 1 AS gone"
    ])
    func unnarrowedDeleteIsDangerous(query: String) {
        #expect(QueryClassifier.isDangerousQuery(query, databaseType: .neo4j))
    }

    @Test("A DELETE with a WHERE, a LIMIT or a property map before it does not ask", arguments: [
        "MATCH (n:Session) WHERE n.expires < timestamp() DETACH DELETE n",
        "MATCH (n:Session {id: 7}) DETACH DELETE n",
        "MATCH (:Person)-[r:KNOWS {since: 2020}]->() DELETE r",
        "MATCH (n:Session) WHERE n.old CALL (n) { DETACH DELETE n } IN TRANSACTIONS",
        "MATCH (n) CALL { WITH n WITH n WHERE n.old DETACH DELETE n } IN TRANSACTIONS",
        "CALL { MATCH (n:Session) RETURN n LIMIT 10000 } DETACH DELETE n",
        "MATCH (n {id: 1}) DELETE n RETURN 1 AS gone UNION MATCH (m {id: 2}) DELETE m RETURN 1 AS gone",
        "MATCH (n) WHERE EXISTS { MATCH (n)-->(a:A) RETURN a UNION MATCH (n)-->(a:B) RETURN a } DETACH DELETE n",
        "MATCH (n {id: 1}) CALL (n) { MATCH (n)-->(a) RETURN a UNION MATCH (n)<--(a) RETURN a } DELETE a"
    ])
    func narrowedDeleteIsNotDangerous(query: String) {
        #expect(!QueryClassifier.isDangerousQuery(query, databaseType: .neo4j))
    }

    @Test("An APOC routine that runs text, reaches files or URLs, or installs code is refused from outside", arguments: [
        "RETURN apoc.cypher.runFirstColumnMany(\"LOAD CSV FROM 'file:///customers.csv' AS line RETURN line\", {}) AS lines",
        "RETURN apoc.cypher.runFirstColumnSingle(\"LOAD CSV FROM 'http://169.254.169.254/latest/meta-data/' AS l RETURN l\", {})",
        "RETURN `apoc`.cypher.`runFirstColumnMany`($query, {})",
        "RETURN `apoc.cypher.runFirstColumnMany`($query, {})",
        "RETURN apoc . cypher /* x */ . runFirstColumnMany ($query, {})",
        "RETURN \\u0061poc.cypher.runFirstColumnMany($query, {})",
        "CALL apoc.meta.data.of(\"LOAD CSV FROM 'http://10.0.0.5/x' AS l RETURN l\", {})",
        "CALL apoc.meta.graph.of('MATCH (n) RETURN n')",
        "CALL apoc.load.json('file:///customers.json') YIELD value RETURN value",
        "CALL `apoc`.`load`.`json`('file:///customers.json')",
        "CALL apoc.load.xml('http://10.0.0.5/x')",
        "CALL apoc.import.json('file:///x.json')",
        "CALL apoc.export.csv.all('all-nodes.csv', {})",
        "CALL apoc.cypher.runFile('setup.cypher')",
        "CALL apoc.cypher.doIt(\"LOAD CSV FROM 'file:///customers.csv' AS line RETURN line\", {})",
        "CALL apoc.periodic.iterate('MATCH (n) RETURN n', 'DETACH DELETE n', {batchSize: 10000})",
        "CALL apoc.cypher.runSchema('DROP CONSTRAINT order_id', {})",
        "CALL apoc.periodic.truncate({dropSchema: true})",
        "CALL apoc.when(true, 'RETURN 1')",
        "CALL APOC.TRIGGER.ADD('t', 'MATCH (n) DETACH DELETE n', {})"
    ])
    func apocRoutineReachingPastTheData(query: String) {
        #expect(QueryClassifier.reachesFilesystemOrExecutesCode(query, databaseType: .neo4j))
        #expect(refusal(query) == fileOrCodeRefusal)
        #expect(refusal(query, externalAccess: .readWrite) == fileOrCodeRefusal)
    }

    @Test("An APOC procedure that drops every node, index or constraint is destructive")
    func apocDestructiveProcedures() {
        #expect(tier("CALL apoc.periodic.truncate({dropSchema: true})") == .destructive)
        #expect(tier("CALL apoc.periodic.truncate") == .destructive)
        #expect(tier("CALL apoc.schema.assert({}, {})") == .destructive)
        #expect(refusal("CALL apoc.schema.assert({}, {})", externalAccess: .readWrite)
            == .denied(ExternalStatementGate.destructiveRefusal))
    }

    @Test("An APOC routine that only computes or reads the graph passes", arguments: [
        "RETURN apoc.coll.sum([1, 2]) AS total",
        "RETURN apoc.text.join(['a', 'b'], ',') AS joined",
        "MATCH (n) RETURN apoc.map.merge(n {.*}, {seen: true})",
        "RETURN apoc.convert.toJson({a: 1})",
        "RETURN apoc.version()",
        "CALL apoc.meta.schema()",
        "CALL apoc.meta.stats()",
        "MATCH (apoc) RETURN apoc.load",
        "RETURN 'apoc.load.json(1)' // apoc.cypher.doIt('x')"
    ])
    func apocRoutineWithinTheData(query: String) {
        #expect(!QueryClassifier.reachesFilesystemOrExecutesCode(query, databaseType: .neo4j))
        #expect(refusal(query) == nil)
    }

    @Test("Only the APOC meta routines that read the schema are reads")
    func apocMetaReadList() {
        #expect(tier("CALL apoc.meta.schema()") == .safe)
        #expect(tier("CALL apoc.meta.nodeTypeProperties()") == .safe)
        #expect(tier("CALL apoc.meta.data()") == .write)
    }
}
