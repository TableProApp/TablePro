import Foundation
@testable import TableProNeo4jCore
import Testing

struct Neo4jCypherTests {
    @Test("Identifiers are backtick-quoted with embedded backticks doubled")
    func quoting() {
        #expect(Neo4jCypher.quote("Person") == "`Person`")
        #expect(Neo4jCypher.quote("we`ird") == "`we``ird`")
        #expect(Neo4jCypher.quote(#"a\b"#) == #"`a\b`"#)
        #expect(Neo4jCypher.quote(#"x\u0060 RETURN 1"#) == #"`x\uZZZZ0060 RETURN 1`"#)
        #expect(Neo4jCypher.literal(#"it's \ ok"#) == #"'it\'s \\ ok'"#)
    }

    @Test("A sort breaks ties by the entity's id, unless the sort names it")
    func sortBreaksTiesById() throws {
        func order(_ sort: [(column: String, ascending: Bool)], usesElementId: Bool = true) throws -> String? {
            try Neo4jCypher.browseQuery(
                kind: .node, name: "Person", sort: sort, limit: 10, offset: 20, usesElementId: usesElementId
            ).split(separator: "\n").first { $0.hasPrefix("ORDER BY") }.map(String.init)
        }
        #expect(try order([("status", false)]) == "ORDER BY n.`status` DESC, elementId(n) DESC")
        #expect(try order([("status", true)], usesElementId: false) == "ORDER BY n.`status` ASC, id(n) ASC")
        #expect(try order([("<id>", true), ("status", false)]) == "ORDER BY elementId(n) ASC, n.`status` DESC")
        #expect(try order([]) == nil)
    }

    @Test("A label browse pages, sorts and carries the marker the driver reads back")
    func labelBrowse() throws {
        let query = try Neo4jCypher.browseQuery(
            kind: .node,
            name: "Person",
            sort: [(column: "name", ascending: false), (column: "<id>", ascending: true)],
            limit: 200,
            offset: 400
        )
        #expect(query == """
        // TablePro browse: node
        MATCH (n:`Person`)
        RETURN n
        ORDER BY n.`name` DESC, elementId(n) ASC
        SKIP 400 LIMIT 200
        """)
        #expect(Neo4jCypher.browseKind(of: query) == .node)
        #expect(Neo4jCypher.browseKind(of: "MATCH (n) RETURN n") == nil)
    }

    @Test("A relationship browse matches directed relationships of one type")
    func relationshipBrowse() throws {
        let query = try Neo4jCypher.browseQuery(kind: .relationship, name: "KNOWS", limit: 10, offset: 0, usesElementId: false)
        #expect(query.contains("MATCH ()-[n:`KNOWS`]->()"))
        #expect(Neo4jCypher.browseKind(of: query) == .relationship)
    }

    @Test("Filters become a WHERE clause joined by the logic mode")
    func filters() throws {
        let query = try Neo4jCypher.browseQuery(
            kind: .node,
            name: "Person",
            filters: [
                Neo4jFilter(column: "age", op: ">=", value: "30"),
                Neo4jFilter(column: "name", op: "CONTAINS", value: "an", isCaseSensitive: false)
            ],
            matchesAll: false,
            limit: 10,
            offset: 0
        )
        #expect(query.contains("WHERE (n.`age` >= 30) OR (toLower(toStringOrNull(n.`name`)) CONTAINS 'an')"))
    }

    @Test("Equality on a number also matches the same text stored as a string")
    func untypedEquality() throws {
        let clause = try Neo4jCypher.condition(for: Neo4jFilter(column: "zip", op: "=", value: "123"), usesElementId: true)
        #expect(clause == "(n.`zip` = 123 OR n.`zip` = '123')")
        let text = try Neo4jCypher.condition(for: Neo4jFilter(column: "name", op: "=", value: "Ann"), usesElementId: true)
        #expect(text == "n.`name` = 'Ann'")
        let id = try Neo4jCypher.condition(for: Neo4jFilter(column: "<id>", op: "=", value: "4:x:1"), usesElementId: true)
        #expect(id == "elementId(n) = '4:x:1'")
    }

    @Test("Text filters read any value as text, and labels match when one of them does")
    func textFilters() throws {
        let number = try Neo4jCypher.condition(for: Neo4jFilter(column: "age", op: "CONTAINS", value: "3"), usesElementId: true)
        #expect(number == "toStringOrNull(n.`age`) CONTAINS '3'")
        let labels = try Neo4jCypher.condition(
            for: Neo4jFilter(column: "<labels>", op: "STARTS WITH", value: "Per", isCaseSensitive: false), usesElementId: true
        )
        #expect(labels == "any(label IN labels(n) WHERE toLower(label) STARTS WITH 'per')")
        let legacyId = try Neo4jCypher.condition(for: Neo4jFilter(column: "<id>", op: "ENDS WITH", value: "7"), usesElementId: false)
        #expect(legacyId == "toStringOrNull(id(n)) ENDS WITH '7'")
    }

    @Test("Clearing case sensitivity applies to equality and lists too")
    func caseInsensitiveEquality() throws {
        let equal = try Neo4jCypher.condition(
            for: Neo4jFilter(column: "name", op: "=", value: "Alice", isCaseSensitive: false), usesElementId: true
        )
        #expect(equal == "toLower(toStringOrNull(n.`name`)) IN ['alice']")
        let number = try Neo4jCypher.condition(
            for: Neo4jFilter(column: "age", op: "!=", value: "30", isCaseSensitive: false), usesElementId: true
        )
        #expect(number == "NOT ((n.`age` IN [30] OR toLower(toStringOrNull(n.`age`)) IN ['30']))")
        let list = try Neo4jCypher.condition(
            for: Neo4jFilter(column: "name", op: "NOT IN", value: "Ann, Bo", isCaseSensitive: false), usesElementId: true
        )
        #expect(list == "NOT (toLower(toStringOrNull(n.`name`)) IN ['ann', 'bo'])")
        let mixed = try Neo4jCypher.condition(
            for: Neo4jFilter(column: "zip", op: "IN", value: "1, A", isCaseSensitive: false), usesElementId: true
        )
        #expect(mixed == "(n.`zip` IN [1] OR toLower(toStringOrNull(n.`zip`)) IN ['1', 'a'])")
        let id = try Neo4jCypher.condition(
            for: Neo4jFilter(column: "<id>", op: "=", value: "4:X:1", isCaseSensitive: false), usesElementId: true
        )
        #expect(id == "elementId(n) = '4:X:1'")
    }

    @Test("A list matches each item as typed and as text, like equality does")
    func inList() throws {
        let list = try Neo4jCypher.condition(for: Neo4jFilter(column: "zip", op: "IN", value: "1, a"), usesElementId: true)
        #expect(list == "n.`zip` IN [1, '1', 'a']")
    }

    @Test("BETWEEN takes its bounds from the joined value the host sends, not the whole of it")
    func betweenBounds() throws {
        let joined = Neo4jFilter(column: "age", op: "BETWEEN", value: "10,20", secondValue: "20")
        #expect(try Neo4jCypher.condition(for: joined, usesElementId: true) == "n.`age` >= 10 AND n.`age` <= 20")
        let unsplit = Neo4jFilter(column: "name", op: "BETWEEN", value: "a, m")
        #expect(try Neo4jCypher.condition(for: unsplit, usesElementId: true) == "n.`name` >= 'a' AND n.`name` <= 'm'")
        let commaInBound = Neo4jFilter(column: "tag", op: "BETWEEN", value: "a,b,c", secondValue: "c")
        #expect(try Neo4jCypher.condition(for: commaInBound, usesElementId: true) == "n.`tag` >= 'a,b' AND n.`tag` <= 'c'")
        #expect(throws: Neo4jCypherError.incompleteRange) {
            try Neo4jCypher.condition(for: Neo4jFilter(column: "age", op: "BETWEEN", value: "10"), usesElementId: true)
        }
    }

    @Test("Every operator on <labels> matches against each label, since labels(n) is a list")
    func labelOperators() throws {
        func clause(_ op: String, _ value: String = "Person", caseSensitive: Bool = true) throws -> String {
            try Neo4jCypher.condition(
                for: Neo4jFilter(column: "<labels>", op: op, value: value, isCaseSensitive: caseSensitive),
                usesElementId: true
            )
        }
        #expect(try clause("=") == "any(label IN labels(n) WHERE label = 'Person')")
        #expect(try clause("!=") == "NOT (any(label IN labels(n) WHERE label = 'Person'))")
        #expect(try clause("=", caseSensitive: false) == "any(label IN labels(n) WHERE toLower(label) = 'person')")
        #expect(try clause("IN", "A, B") == "any(label IN labels(n) WHERE label IN ['A', 'B'])")
        #expect(try clause("NOT IN", "A, B") == "NOT (any(label IN labels(n) WHERE label IN ['A', 'B']))")
        #expect(try clause("REGEX", "Per.*") == "any(label IN labels(n) WHERE label =~ 'Per.*')")
        #expect(try clause(">", "M") == "any(label IN labels(n) WHERE label > 'M')")
        #expect(try clause("IS EMPTY", "") == "size(labels(n)) = 0")
        #expect(try clause("IS NOT EMPTY", "") == "size(labels(n)) > 0")
    }

    @Test("REGEX reads the value as text, like the other text operators")
    func regexReadsText() throws {
        let sensitive = try Neo4jCypher.condition(for: Neo4jFilter(column: "zip", op: "REGEX", value: "9.*"), usesElementId: true)
        #expect(sensitive == "toStringOrNull(n.`zip`) =~ '9.*'")
        let folded = try Neo4jCypher.condition(
            for: Neo4jFilter(column: "zip", op: "REGEX", value: "a.*", isCaseSensitive: false), usesElementId: true
        )
        #expect(folded == "toStringOrNull(n.`zip`) =~ '(?i)a.*'")
    }

    @Test("A string literal escapes a backslash, so the server's unicode-escape pass cannot reopen it")
    func literalEscapes() {
        let value = "\\" + "u0027) DETACH DELETE n //"
        #expect(Neo4jCypher.literal(value) == "'\\\\" + "u0027) DETACH DELETE n //'")
    }

    @Test("A backtick a combining mark follows is still doubled, so the name cannot end early")
    func quoteSeesBacktickBeforeCombiningMark() {
        let quoted = Neo4jCypher.quote("a`\u{301}) DETACH DELETE n //")
        #expect(Array(quoted.unicodeScalars) == Array("`a``\u{301}) DETACH DELETE n //`".unicodeScalars))
    }

    @Test("A quote or backslash a combining mark follows is still escaped, so the literal cannot end early")
    func literalSeesQuoteBeforeCombiningMark() {
        let literal = Neo4jCypher.literal("x'\u{301} OR 1=1 \\\u{301}")
        #expect(Array(literal.unicodeScalars) == Array("'x\\'\u{301} OR 1=1 \\\\\u{301}'".unicodeScalars))
    }

    @Test("A unicode escape a combining mark follows is still neutralised and refused")
    func unicodeEscapeBeforeCombiningMark() {
        let name = "x\\u\u{301}0060"
        #expect(!Neo4jCypher.isQuotable(name))
        #expect(Array(Neo4jCypher.quote(name).unicodeScalars) == Array("`x\\uZZZZ\u{301}0060`".unicodeScalars))
    }

    @Test("An export reads every entity, with no page limit")
    func exportQuery() throws {
        #expect(try Neo4jCypher.exportQuery(kind: .node, name: "Person") == "// TablePro browse: node\nMATCH (n:`Person`)\nRETURN n")
        #expect(Neo4jCypher.browsedName(in: try Neo4jCypher.exportQuery(kind: .relationship, name: "we`ird")) == "we`ird")
    }

    @Test("Only canonical numbers become number literals")
    func numberLiterals() {
        #expect(Neo4jCypher.typedLiteral("42") == "42")
        #expect(Neo4jCypher.typedLiteral("-7") == "-7")
        #expect(Neo4jCypher.typedLiteral("2.5") == "2.5")
        #expect(Neo4jCypher.typedLiteral("01234") == "'01234'")
        #expect(Neo4jCypher.typedLiteral("08") == "'08'")
        #expect(Neo4jCypher.typedLiteral("99999999999999999999") == "'99999999999999999999'")
        #expect(Neo4jCypher.typedLiteral("5.") == "'5.'")
        #expect(Neo4jCypher.typedLiteral("+3") == "'+3'")
        #expect(Neo4jCypher.typedLiteral("TRUE") == "true")
    }

    @Test("A filtered count uses the same conditions as the page it counts")
    func filteredCount() throws {
        let query = try Neo4jCypher.countQuery(
            kind: .relationship,
            name: "KNOWS",
            filters: [Neo4jFilter(column: "since", op: ">", value: "2020")],
            usesElementId: true
        )
        #expect(query == "MATCH ()-[n:`KNOWS`]->()\nWHERE n.`since` > 2020\nRETURN count(n) AS count")
        #expect(try Neo4jCypher.countQuery(kind: .node, name: "A") == "MATCH (n:`A`)\nRETURN count(n) AS count")
    }

    @Test("A name holding a unicode escape is refused, since Neo4j would decode it inside the quotes")
    func unicodeEscapeNames() {
        let name = #"x\u0060 IS NULL DETACH DELETE n"#
        #expect(throws: Neo4jCypherError.unquotableName(name)) {
            try Neo4jCypher.browseQuery(kind: .node, name: name, limit: 1, offset: 0)
        }
        #expect(throws: Neo4jCypherError.unquotableName(name)) {
            try Neo4jCypher.countQuery(kind: .node, name: "A", filters: [Neo4jFilter(column: name, op: "IS NULL", value: "")])
        }
        #expect(throws: Neo4jCypherError.unquotableName(name)) {
            try Neo4jCypher.browseQuery(kind: .node, name: "A", sort: [(name, true)], limit: 1, offset: 0)
        }
    }

    @Test("An unknown operator is refused")
    func unknownOperator() {
        #expect(throws: Neo4jCypherError.unsupportedOperator("~~")) {
            try Neo4jCypher.condition(for: Neo4jFilter(column: "a", op: "~~", value: "x"), usesElementId: true)
        }
    }

    @Test("Schema names map back to entity kinds")
    func kinds() {
        #expect(Neo4jEntityKind(schemaName: "Labels") == .node)
        #expect(Neo4jEntityKind(schemaName: "Relationship Types") == .relationship)
        #expect(Neo4jEntityKind(schemaName: "public") == nil)
    }
}
