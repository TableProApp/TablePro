//
//  QueryClassifier+Cypher.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar

extension QueryClassifier {
    // By the language the engine declares, so every graph engine that speaks Cypher is read as Cypher.
    static func speaksCypher(_ databaseType: DatabaseType) -> Bool {
        PluginMetadataRegistry.shared.queryLanguage(for: databaseType) == .custom("cypher")
    }

    static func cypherClassification(_ text: String) -> QueryClassification {
        cypherReadings(of: text).reduce(.safe) { worst, reading in
            worst.escalated(with: cypherClassification(code: cypherCode(reading)))
                .escalated(with: cypherRoutineClassification(names: cypherCode(reading, keepingQuotedNames: true)))
        }
    }

    static func cypherDeletesUnfiltered(_ text: String) -> Bool {
        cypherReadings(of: text).contains { reading in
            cypherCode(reading).split(separator: ";").contains { cypherDeletesUnfiltered(statement: Array($0)) }
        }
    }

    // Only what stands before a DELETE narrows it: a WHERE, a LIMIT, or a `{` inside a pattern's parentheses or
    // brackets, which is a property map. Outside them a `{` opens a subquery or a map. A UNION branch starts from what
    // held where its block opened.
    private static func cypherDeletesUnfiltered(statement code: [Character]) -> Bool {
        var narrowed = false
        var depth = 0
        var blocks: [Bool] = []
        var index = 0
        for word in cypherClauseWords(in: code) {
            for character in code[index ..< word.end] {
                switch character {
                case "(", "[":
                    depth += 1
                case ")", "]":
                    depth -= 1
                case "{":
                    if depth > 0 { narrowed = true }
                    blocks.append(narrowed)
                case "}":
                    _ = blocks.popLast()
                default:
                    continue
                }
            }
            index = word.end
            switch word.text {
            case "WHERE", "LIMIT":
                narrowed = true
            case "UNION":
                narrowed = blocks.last ?? false
            case "DELETE" where !narrowed:
                return true
            default:
                continue
            }
        }
        return false
    }

    // Neo4j's parser decodes `\uXXXX` before it lexes, so `\u0044ELETE` is DELETE and `\u0060` closes a backtick
    // name. A server that does not decode reads the text as written, so both readings are tiered.
    private static func cypherReadings(of text: String) -> [String] {
        let decoded = cypherDecodingUnicodeEscapes(text)
        return decoded == text ? [text] : [text, decoded]
    }

    private static func cypherClassification(code: [Character]) -> QueryClassification {
        var result = QueryClassification.safe
        for word in cypherClauseWords(in: code) {
            switch word.text {
            case "DROP", "DENY", "REVOKE":
                result = result.escalated(to: .destructive)
            case "CREATE" where cypherReplaces(in: code, after: word.end):
                // Neo4j drops what it replaces first, as `DROP ... IF EXISTS` would.
                result = result.escalated(to: .destructive)
            case "CREATE", "INSERT", "MERGE", "SET", "REMOVE", "DELETE", "FOREACH", "GRANT":
                result = result.escalated(to: .write)
            case let admin where cypherAdminObjects[admin] != nil:
                // Only before the object it administers, so a variable named `start` stays a read.
                if let next = cypherNextWord(in: code, after: word.end), cypherAdminObjects[admin]?.contains(next) == true {
                    result = result.escalated(to: .write)
                }
            case "LOAD":
                result = result.markingUnsafeSurface()
            case "CALL":
                if let procedure = cypherProcedureName(in: code, after: word.end),
                   !cypherReadProcedures.contains(where: procedure.hasPrefix) {
                    result = result.escalated(to: .write)
                }
            default:
                continue
            }
        }
        return result
    }

    private static func cypherReplaces(in code: [Character], after end: Int) -> Bool {
        var index = end
        return cypherWord(in: code, from: &index) == "OR" && cypherWord(in: code, from: &index) == "REPLACE"
    }

    // APOC runs Cypher given as text, reaches files, URLs and other servers, and installs code, in call and in function
    // position alike. An `apoc.` routine therefore reaches past the data unless its family only computes on values or
    // works on the graph, which also covers a family a newer APOC adds.
    private static func cypherRoutineClassification(names code: [Character]) -> QueryClassification {
        var result = QueryClassification.safe
        for routine in cypherRoutines(in: code) where routine.hasPrefix("apoc.") {
            if cypherApocDestructiveRoutines.contains(routine) {
                result = result.escalated(to: .destructive)
            }
            let contained = cypherApocContainedRoutines.contains(routine)
                || cypherApocContainedFamilies.contains(where: routine.hasPrefix)
            if !contained || cypherApocTextRoutines.contains(routine) {
                result = result.markingUnsafeSurface()
            }
        }
        return result
    }

    // APOC Core 5 families whose routines compute on values or read and change the graph, and nothing more.
    static let cypherApocContainedFamilies: [String] = [
        "apoc.agg.", "apoc.algo.", "apoc.any.", "apoc.bitwise.", "apoc.coll.", "apoc.convert.", "apoc.create.",
        "apoc.data.", "apoc.date.", "apoc.hashing.", "apoc.json.", "apoc.label.", "apoc.lock.", "apoc.map.",
        "apoc.math.", "apoc.merge.", "apoc.meta.", "apoc.neighbors.", "apoc.node.", "apoc.nodes.", "apoc.number.",
        "apoc.path.", "apoc.refactor.", "apoc.rel.", "apoc.schema.", "apoc.scoring.", "apoc.stats.", "apoc.temporal.",
        "apoc.text.", "apoc.util."
    ]

    static let cypherApocContainedRoutines: Set<String> = ["apoc.help", "apoc.version"]

    // Each takes the graph it describes as a Cypher query.
    static let cypherApocTextRoutines: Set<String> = ["apoc.meta.data.of", "apoc.meta.graph.of"]

    // `truncate` deletes every node and relationship, and with `dropSchema` every index and constraint. `assert` drops
    // each index and constraint the call does not list.
    static let cypherApocDestructiveRoutines: Set<String> = ["apoc.periodic.truncate", "apoc.schema.assert"]

    // Each routine the text invokes: a name before `(`, and the procedure after CALL, which may go without one.
    private static func cypherRoutines(in code: [Character]) -> [String] {
        var routines: [String] = []
        var index = 0
        var followsCall = false
        while index < code.count {
            guard code[index].isLetter || code[index] == "_" else {
                index += 1
                continue
            }
            let name = cypherQualifiedName(in: code, from: &index)
            let next = code[index...].first { !$0.isWhitespace }
            if followsCall || next == "(" { routines.append(name) }
            followsCall = name == "call"
        }
        return routines
    }

    // Lower case and dotted, read as the server reads a routine name: blanks and comments may stand around each dot.
    private static func cypherQualifiedName(in code: [Character], from index: inout Int) -> String {
        var segments: [String] = []
        while true {
            let start = index
            while index < code.count, cypherContinuesName(code[index]) { index += 1 }
            segments.append(String(code[start ..< index]))
            var probe = index
            while probe < code.count, code[probe].isWhitespace { probe += 1 }
            guard probe < code.count, code[probe] == "." else { break }
            probe += 1
            while probe < code.count, code[probe].isWhitespace { probe += 1 }
            guard probe < code.count, code[probe].isLetter || code[probe] == "_" else { break }
            index = probe
        }
        return segments.joined(separator: ".").lowercased()
    }

    static let cypherAdminObjects: [String: Set<String>] = [
        "ALTER": ["USER", "CURRENT", "DATABASE", "SERVER", "ALIAS"],
        "RENAME": ["USER", "ROLE", "SERVER"],
        "START": ["DATABASE"],
        "STOP": ["DATABASE"],
        "TERMINATE": ["TRANSACTION", "TRANSACTIONS"],
        "ENABLE": ["SERVER"],
        "DEALLOCATE": ["DATABASE", "DATABASES"],
        "REALLOCATE": ["DATABASE", "DATABASES"]
    ]

    static let cypherReadProcedures: [String] = [
        "db.labels", "db.relationshiptypes", "db.propertykeys", "db.schema.", "db.info", "db.ping",
        "db.indexes", "db.constraints", "db.index.fulltext.query", "db.index.vector.query",
        "dbms.components", "dbms.showcurrentuser", "dbms.procedures", "dbms.functions", "apoc.meta.schema",
        "apoc.meta.stats", "apoc.meta.nodetypeproperties", "apoc.meta.reltypeproperties"
    ]

    // Cypher Manual, clauses index (Cypher 25, Neo4j 2026.04): the clauses a query opens with. Administration opens
    // with any other word, including the ones a later server adds.
    static let cypherHeadClauses: Set<String> = [
        "MATCH", "OPTIONAL", "RETURN", "WITH", "UNWIND", "FOR", "CALL", "MERGE", "CREATE", "INSERT", "FOREACH",
        "FINISH", "LET", "FILTER", "WHEN", "SHOW"
    ]

    // Clauses upper case, procedures lower case as `cypherReadProcedures` compares them.
    static func cypherDataCommands(_ text: String) -> [DataCommand]? {
        var commands: [DataCommand] = []
        for reading in cypherReadings(of: text) {
            let code = cypherCode(reading)
            for statement in code.split(separator: ";") where statement.contains(where: { !$0.isWhitespace }) {
                guard let named = cypherDataCommands(statement: Array(statement)) else { return [.refused] }
                commands += named
            }
        }
        guard commands.isEmpty else { return commands }
        return cypherClassification(text).tier == .safe ? [.read] : [.refused]
    }

    private static func cypherDataCommands(statement code: [Character]) -> [DataCommand]? {
        guard let head = cypherHeadClause(in: code), cypherHeadClauses.contains(head) else { return nil }
        let words = cypherClauseWords(in: code)
        var commands: [DataCommand] = []
        for (position, word) in words.enumerated() {
            let previous = position > 0 ? words[position - 1].text : nil
            switch word.text {
            case "DROP", "DENY", "REVOKE", "GRANT", "LOAD":
                return nil
            case "CREATE" where previous == "ON":
                // MERGE's `ON CREATE SET`.
                guard cypherNextWord(in: code, after: word.end) == "SET" else { return nil }
            case "CREATE":
                // `CREATE INDEX`, `CREATE USER`, `CREATE OR REPLACE DATABASE` name an object where a pattern goes.
                guard cypherCreatesPattern(in: code, after: word.end) else { return nil }
                commands.append(.named("CREATE"))
            case "DELETE":
                commands.append(.named(previous == "DETACH" ? "DETACH DELETE" : "DELETE"))
            case "MERGE", "SET", "REMOVE", "FOREACH", "INSERT":
                commands.append(.named(word.text))
            case "CALL":
                guard let procedure = cypherProcedureName(in: code, after: word.end) else { continue }
                guard !procedure.isEmpty, !procedure.split(separator: ".").contains("_q") else { return nil }
                if !cypherReadProcedures.contains(where: procedure.hasPrefix) {
                    commands.append(.named(procedure))
                }
            case let admin where cypherAdminObjects[admin] != nil:
                if let next = cypherNextWord(in: code, after: word.end), cypherAdminObjects[admin]?.contains(next) == true {
                    return nil
                }
            default:
                continue
            }
        }
        return commands
    }

    // The first clause after the prefixes a query may carry: `CYPHER` with its version and options, `EXPLAIN` or
    // `PROFILE`, and `USE` with its graph.
    private static func cypherHeadClause(in code: [Character]) -> String? {
        var index = 0
        while let word = cypherWord(in: code, from: &index) {
            switch word {
            case "CYPHER":
                cypherSkipQueryOptions(in: code, from: &index)
            case "EXPLAIN", "PROFILE":
                continue
            case "USE":
                cypherSkipGraph(in: code, from: &index)
            default:
                return word
            }
        }
        return nil
    }

    private static func cypherWord(in code: [Character], from index: inout Int) -> String? {
        while index < code.count, code[index].isWhitespace { index += 1 }
        let start = index
        while index < code.count, cypherContinuesName(code[index]) { index += 1 }
        return start < index ? String(code[start ..< index]).uppercased() : nil
    }

    // `CYPHER 25 runtime=slotted`: a version, then `name=value` options.
    private static func cypherSkipQueryOptions(in code: [Character], from index: inout Int) {
        while index < code.count, code[index].isWhitespace { index += 1 }
        while index < code.count, code[index].isNumber || code[index] == "." { index += 1 }
        while true {
            var probe = index
            guard cypherWord(in: code, from: &probe) != nil else { return }
            while probe < code.count, code[probe].isWhitespace { probe += 1 }
            guard probe < code.count, code[probe] == "=" else { return }
            probe += 1
            guard cypherWord(in: code, from: &probe) != nil else { return }
            index = probe
        }
    }

    // A graph name, dotted or quoted, or a call such as `graph.byName('x')`.
    private static func cypherSkipGraph(in code: [Character], from index: inout Int) {
        while index < code.count, code[index].isWhitespace { index += 1 }
        while index < code.count, cypherContinuesName(code[index]) || code[index] == "." { index += 1 }
        var probe = index
        while probe < code.count, code[probe].isWhitespace { probe += 1 }
        guard probe < code.count, code[probe] == "(" else { return }
        var depth = 0
        while probe < code.count {
            if code[probe] == "(" { depth += 1 }
            if code[probe] == ")" { depth -= 1 }
            probe += 1
            if depth == 0 { break }
        }
        index = probe
    }

    // A pattern, or a path name assigned one: `CREATE (n)`, `CREATE p = (a)-[:R]->(b)`.
    private static func cypherCreatesPattern(in code: [Character], after end: Int) -> Bool {
        guard let start = code[end...].firstIndex(where: { !$0.isWhitespace }) else { return false }
        if code[start] == "(" { return true }
        let name = code[start...].prefix { cypherContinuesName($0) }
        guard !name.isEmpty,
              let equals = code[(start + name.count)...].firstIndex(where: { !$0.isWhitespace }),
              code[equals] == "="
        else { return false }
        return equals + 1 == code.count || !"=~>".contains(code[equals + 1])
    }

    // JavaCC's unicode-escape rule: a backslash after an even run of backslashes, one or more `u`, four hex digits.
    static func cypherDecodingUnicodeEscapes(_ text: String) -> String {
        let units = Array(text.utf16)
        let backslash = UInt16(UInt8(ascii: "\\"))
        let letterU = UInt16(UInt8(ascii: "u"))
        var decoded: [UInt16] = []
        decoded.reserveCapacity(units.count)
        var backslashRun = 0
        var index = 0
        while index < units.count {
            let unit = units[index]
            if unit == backslash, backslashRun.isMultiple(of: 2), index + 1 < units.count, units[index + 1] == letterU {
                var hexStart = index + 1
                while hexStart < units.count, units[hexStart] == letterU { hexStart += 1 }
                if hexStart + 4 <= units.count,
                   let scalar = UInt16(String(decoding: units[hexStart ..< hexStart + 4], as: UTF16.self), radix: 16) {
                    decoded.append(scalar)
                    backslashRun = 0
                    index = hexStart + 4
                    continue
                }
            }
            backslashRun = unit == backslash ? backslashRun + 1 : 0
            decoded.append(unit)
            index += 1
        }
        return String(decoding: decoded, as: UTF16.self)
    }

    // Strings and comments blanked, and each backtick name replaced by `_q`, which no clause or procedure matches, or kept
    // for reading routine names with what cannot stand in a name as `_`. One Character per scalar, the unit Neo4j's lexer
    // reads: a combining mark joins the quote, backtick or slash before it into one Character, and U+1FEF compares equal
    // to a backtick. Cypher has no `--` comment, so `(a)-- (b)` is a pattern, and a `//` comment ends only at CR or LF.
    // The server also skips U+001C to U+001F and U+180E between tokens, which `isWhitespace` does not.
    private static func cypherCode(_ text: String, keepingQuotedNames: Bool = false) -> [Character] {
        let scalars = Array(text.unicodeScalars)
        var code: [Character] = []
        code.reserveCapacity(scalars.count)
        var index = 0
        while index < scalars.count {
            let scalar = scalars[index]
            let next = index + 1 < scalars.count ? scalars[index + 1] : nil
            switch scalar {
            case "'", "\"":
                index += 1
                while index < scalars.count, scalars[index] != scalar {
                    index += scalars[index] == "\\" ? 2 : 1
                }
                code.append(" ")
            case "`":
                index += 1
                var name: [Character] = []
                while index < scalars.count {
                    if scalars[index] == "`" {
                        guard index + 1 < scalars.count, scalars[index + 1] == "`" else { break }
                        index += 1
                    }
                    let character = Character(scalars[index])
                    name.append(cypherContinuesName(character) || character == "." ? character : "_")
                    index += 1
                }
                code += keepingQuotedNames && !name.isEmpty ? name : ["_", "q"]
            case "/" where next == "/":
                while index < scalars.count, scalars[index] != "\n", scalars[index] != "\r" { index += 1 }
                code.append("\n")
            case "/" where next == "*":
                index += 2
                while index + 1 < scalars.count, !(scalars[index] == "*" && scalars[index + 1] == "/") {
                    index += 1
                }
                index += 1
                code.append(" ")
            case "\u{1C}" ... "\u{1F}", "\u{180E}":
                code.append(" ")
            default:
                code.append(Character(scalar))
            }
            index += 1
        }
        return code
    }

    // A mark continues a name, as a Java identifier part does, so `re` U+0301 `set` is one name and not `re` and SET.
    private static func cypherContinuesName(_ character: Character) -> Bool {
        character.isLetter || character.isNumber || character == "_" || character.unicodeScalars.allSatisfy {
            $0.properties.generalCategory == .nonspacingMark || $0.properties.generalCategory == .spacingMark
        }
    }

    // A word after `.`, `:` or `$`, or before `:`, is a property, a label, a parameter or a map key.
    private static func cypherClauseWords(in code: [Character]) -> [(text: String, end: Int)] {
        var words: [(text: String, end: Int)] = []
        var index = 0
        while index < code.count {
            guard code[index].isLetter || code[index] == "_" else {
                index += 1
                continue
            }
            let start = index
            while index < code.count, cypherContinuesName(code[index]) { index += 1 }
            if let before = code[..<start].last(where: { !$0.isWhitespace }), ".:$".contains(before) { continue }
            if code[index...].first(where: { !$0.isWhitespace }) == ":" { continue }
            words.append((String(code[start ..< index]).uppercased(), index))
        }
        return words
    }

    private static func cypherNextWord(in code: [Character], after end: Int) -> String? {
        guard let start = code[end...].firstIndex(where: { !$0.isWhitespace }) else { return nil }
        let word = code[start...].prefix { cypherContinuesName($0) }
        return word.isEmpty ? nil : String(word).uppercased()
    }

    // Nil for a `CALL { ... }` or `CALL (x) { ... }` subquery, whose own clauses are tiered.
    private static func cypherProcedureName(in code: [Character], after end: Int) -> String? {
        guard let start = code[end...].firstIndex(where: { !$0.isWhitespace }), code[start] != "{" else { return nil }
        if code[start] == "(" {
            let afterScope = code[start...].firstIndex(of: ")").flatMap { close in
                code[(close + 1)...].first { !$0.isWhitespace }
            }
            return afterScope == "{" ? nil : ""
        }
        let name = code[start...].prefix { cypherContinuesName($0) || $0 == "." }
        return String(name).lowercased()
    }
}
