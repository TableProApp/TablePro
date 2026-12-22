import Foundation
import TableProSQLQuoting

// What a statement on Oracle or DM8 can name that runs code its text does not show, or that keeps rows for the session.
// Measured on Oracle 23 Free and DM8: a function called by its bare name from a query or an UPDATE, a trigger on the
// table a write names, and a view over a function each ran ALTER SESSION SET CURRENT_SCHEMA or SET SCHEMA.
public struct SQLSessionCodeCatalog: Sendable, Equatable {
    // The schema the rows describe, as the session reported it while reading them.
    public let schema: String?
    // Functions, packages and DM8 classes in the schema, and synonyms there or public that reach one.
    let code: Set<String>
    // Tables and views a trigger fires on, views a write through reaches one, and synonyms in the schema or public
    // that reach one.
    let triggered: Set<String>
    // Views over a function, a package, a type or another view, and synonyms in the schema or public that reach a view.
    let views: Set<String>
    // Global temporary tables whose rows last for the session, in any schema the session can write to, and the views
    // and synonyms that reach one.
    let sessionTemporary: Set<String>
    // Users and DM8 schemas outside the system ones but the current one: a name qualified by one reaches objects
    // nobody read.
    let otherSchemas: Set<String>
    // A trigger on DDL or on the database, which any statement but a read can fire.
    let hasStatementTriggers: Bool

    public init(rows: [[String?]]) {
        var schema: String?
        var buckets: [String: Set<String>] = [:]
        var owners: [String] = []
        for row in rows where row.count >= 2 {
            guard let kind = row[0], let name = row[1] else { continue }
            if kind == "S" {
                schema = name
            } else if kind == "U" {
                owners.append(name)
            } else {
                buckets[kind, default: []].insert(name.uppercased())
            }
        }
        self.schema = schema
        code = buckets["F"] ?? []
        triggered = buckets["T"] ?? []
        views = buckets["V"] ?? []
        sessionTemporary = buckets["G"] ?? []
        // The current owner goes by its exact spelling before the fold, so `"hr"` stays unread beside `HR`.
        otherSchemas = Set(owners.filter { $0 != schema }.map { $0.uppercased() })
        hasStatementTriggers = !(buckets["D"] ?? []).isEmpty
    }

    // Owners are named, since an object called ALL_OBJECTS in the schema would otherwise answer instead. DM8 keeps a
    // schema apart from its user and has no SYS.DUAL. `systemSchemas` are left out of the `U` rows, and their views,
    // triggered tables and temporary tables out of the public synonyms: every catalog query names them, and none
    // reaches code that moves the schema. Their packages stay, since DBMS_SQL can run any statement.
    public static func query(forDatabaseTypeId typeId: String, systemSchemas: [String]) -> String {
        let current = "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')"
        let isDameng = typeId == "Dameng"
        let codeTypes = isDameng ? "'FUNCTION', 'PACKAGE', 'CLASS'" : "'FUNCTION', 'PACKAGE'"
        let literals = systemSchemas.map { SQLQuoting.stringLiteral($0) }.joined(separator: ", ")
        let excluded = literals.isEmpty ? "" : " WHERE u.USERNAME NOT IN (\(literals))"
        let userOwned = { (column: String) in literals.isEmpty ? "" : " AND \(column) NOT IN (\(literals))" }
        // DM8 names its own with `##`, such as the ##PLAN_TABLE in SYSDBA that the public PLAN_TABLE reaches.
        let sessionTable = "t.TEMPORARY = 'Y' AND t.DURATION = 'SYS$SESSION' AND t.TABLE_NAME NOT LIKE '##%'"
        let schemaRows = isDameng
            ? """
              SELECT 'U', u.USERNAME FROM (SELECT USERNAME FROM SYS.ALL_USERS UNION
                SELECT OBJECT_NAME FROM SYS.ALL_OBJECTS WHERE OBJECT_TYPE = 'SCH') u\(excluded)
              UNION ALL
              SELECT 'S', \(current)
              """
            : """
              SELECT 'U', u.USERNAME FROM SYS.ALL_USERS u\(excluded)
              UNION ALL
              SELECT 'S', \(current) FROM SYS.DUAL
              """
        return """
            SELECT 'F', o.OBJECT_NAME FROM SYS.ALL_OBJECTS o
             WHERE o.OWNER = \(current) AND o.OBJECT_TYPE IN (\(codeTypes))
            UNION ALL
            SELECT 'F', s.SYNONYM_NAME FROM SYS.ALL_SYNONYMS s
             WHERE s.OWNER IN (\(current), 'PUBLIC')
               AND (s.DB_LINK IS NOT NULL OR EXISTS (SELECT 1 FROM SYS.ALL_OBJECTS t WHERE t.OWNER = s.TABLE_OWNER
                    AND t.OBJECT_NAME = s.TABLE_NAME AND t.OBJECT_TYPE IN (\(codeTypes), 'SYNONYM')))
            UNION ALL
            SELECT 'T', g.TABLE_NAME FROM SYS.ALL_TRIGGERS g
             WHERE g.TABLE_OWNER = \(current) AND g.BASE_OBJECT_TYPE IN ('TABLE', 'VIEW')
            UNION ALL
            SELECT 'T', s.SYNONYM_NAME FROM SYS.ALL_SYNONYMS s
             WHERE s.OWNER IN (\(current), 'PUBLIC')\(userOwned("s.TABLE_OWNER"))
               AND EXISTS (SELECT 1 FROM SYS.ALL_TRIGGERS g
                    WHERE g.TABLE_OWNER = s.TABLE_OWNER AND g.TABLE_NAME = s.TABLE_NAME)
            UNION ALL
            SELECT 'T', d.NAME FROM SYS.ALL_DEPENDENCIES d
             WHERE d.OWNER = \(current) AND d.TYPE = 'VIEW' AND EXISTS (SELECT 1 FROM SYS.ALL_TRIGGERS g
                    WHERE g.TABLE_OWNER = d.REFERENCED_OWNER AND g.TABLE_NAME = d.REFERENCED_NAME)
            UNION ALL
            SELECT 'D', g.TRIGGER_NAME FROM SYS.ALL_TRIGGERS g
             WHERE g.BASE_OBJECT_TYPE NOT IN ('TABLE', 'VIEW')
            UNION ALL
            SELECT 'V', d.NAME FROM SYS.ALL_DEPENDENCIES d
             WHERE d.OWNER = \(current) AND d.TYPE = 'VIEW' AND d.REFERENCED_NAME <> 'DUAL'
               AND d.REFERENCED_TYPE IN (\(codeTypes), 'TYPE', 'VIEW', 'SYNONYM')
            UNION ALL
            SELECT 'V', s.SYNONYM_NAME FROM SYS.ALL_SYNONYMS s
             WHERE s.OWNER IN (\(current), 'PUBLIC')\(userOwned("s.TABLE_OWNER"))
               AND (s.DB_LINK IS NOT NULL OR EXISTS (SELECT 1 FROM SYS.ALL_OBJECTS t WHERE t.OWNER = s.TABLE_OWNER
                    AND t.OBJECT_NAME = s.TABLE_NAME AND t.OBJECT_TYPE IN ('VIEW', 'SYNONYM')))
            UNION ALL
            SELECT 'G', t.TABLE_NAME FROM SYS.ALL_TABLES t
             WHERE \(sessionTable)\(userOwned("t.OWNER"))
            UNION ALL
            SELECT 'G', d.NAME FROM SYS.ALL_DEPENDENCIES d
             WHERE d.OWNER = \(current) AND d.TYPE = 'VIEW' AND EXISTS (SELECT 1 FROM SYS.ALL_TABLES t
                    WHERE t.OWNER = d.REFERENCED_OWNER AND t.TABLE_NAME = d.REFERENCED_NAME AND \(sessionTable))
            UNION ALL
            SELECT 'G', s.SYNONYM_NAME FROM SYS.ALL_SYNONYMS s
             WHERE s.OWNER IN (\(current), 'PUBLIC')\(userOwned("s.TABLE_OWNER"))
               AND EXISTS (SELECT 1 FROM SYS.ALL_TABLES t
                    WHERE t.OWNER = s.TABLE_OWNER AND t.TABLE_NAME = s.TABLE_NAME AND \(sessionTable))
            UNION ALL
            \(schemaRows)
            """
    }

    // Reports too much rather than too little: a needless read of the schema costs a round trip, and a missed move runs
    // the next statement in the wrong schema. A column named like a function counts as the function.
    public func reach(of statement: String, grammar: SQLLexicalGrammar) -> SQLCodeReach {
        let scan = SQLSessionCodeScan(statement, grammar: grammar)
        let runsCode = scan.reachesRemoteObject
            || !scan.names.isDisjoint(with: code)
            || !scan.names.isDisjoint(with: views)
            || !scan.names.isDisjoint(with: otherSchemas)
            || (!scan.headsRead && !scan.headsRowless
                && (hasStatementTriggers || !scan.names.isDisjoint(with: triggered)))
        return SQLCodeReach(runsCode: runsCode, writesSessionRows: writesSessionRows(scan, runsCode: runsCode))
    }

    // A procedure or block may fill a temporary table its text never names, as may code a write sets off. A function
    // a query calls can too, through an autonomous transaction.
    private func writesSessionRows(_ scan: SQLSessionCodeScan, runsCode: Bool) -> Bool {
        guard !sessionTemporary.isEmpty, !scan.headsRowless else { return false }
        if scan.headsRead { return !scan.names.isDisjoint(with: code) || !scan.names.isDisjoint(with: views) }
        return runsCode || !scan.headsKnownWrite || !scan.names.isDisjoint(with: sessionTemporary)
    }

    // Session commands and transaction control run no code, so they skip the catalog read: a COMMIT never waits on it,
    // nor has a timeout in it close the session first.
    public static func mayReachCode(_ statement: String, grammar: SQLLexicalGrammar) -> Bool {
        !SQLSessionCodeScan(statement, grammar: grammar).headsRowless
    }

    // A statement after DDL in the same script, which may have made code or a temporary table this catalog lacks.
    public func reachAfterCatalogChange(
        of statement: String,
        grammar: SQLLexicalGrammar,
        createdSessionTable: Bool
    ) -> SQLCodeReach {
        let scan = SQLSessionCodeScan(statement, grammar: grammar)
        let writes = !scan.headsRead && !scan.headsRowless
        return SQLCodeReach(runsCode: true, writesSessionRows: writes && (createdSessionTable || !sessionTemporary.isEmpty))
    }

    // A temporary table only ON COMMIT PRESERVE ROWS keeps rows past the transaction.
    public static func createsSessionTable(_ statement: String, grammar: SQLLexicalGrammar) -> Bool {
        let scan = SQLSessionCodeScan(statement, grammar: grammar)
        return scan.head == "CREATE" && scan.names.isSuperset(of: ["TEMPORARY", "PRESERVE", "ROWS"])
    }

    // Without a catalog the statement is taken to run code, and a write to fill a temporary table.
    public static func unreadReach(of statement: String, grammar: SQLLexicalGrammar) -> SQLCodeReach {
        let scan = SQLSessionCodeScan(statement, grammar: grammar)
        return SQLCodeReach(runsCode: true, writesSessionRows: !scan.headsRead && !scan.headsRowless)
    }

    // Statements that cannot create, replace or drop a function, trigger, view, synonym or table. A block or a call can.
    private static let catalogKeepingHeads: Set<String> = [
        "COMMENT", "COMMIT", "DELETE", "DESC", "DESCRIBE", "EXPLAIN", "INSERT", "LOCK", "MERGE", "ROLLBACK",
        "SAVEPOINT", "SELECT", "SET", "SHOW", "TRUNCATE", "UPDATE", "VALUES", "WITH"
    ]

    // Whether a statement opening with `head` may leave the catalog read for its schema out of date.
    public static func mayChange(afterStatementHeadedBy head: String?) -> Bool {
        guard let head else { return true }
        return !catalogKeepingHeads.contains(head.uppercased())
    }
}

public struct SQLCodeReach: Sendable, Equatable {
    // The statement may run code the text does not show, so the session it leaves has to be read again.
    public var runsCode: Bool
    // The statement may write rows that only this session keeps.
    public var writesSessionRows: Bool

    public init(runsCode: Bool, writesSessionRows: Bool) {
        self.runsCode = runsCode
        self.writesSessionRows = writesSessionRows
    }

    public static let none = SQLCodeReach(runsCode: false, writesSessionRows: false)

    public func union(_ other: SQLCodeReach) -> SQLCodeReach {
        SQLCodeReach(
            runsCode: runsCode || other.runsCode,
            writesSessionRows: writesSessionRows || other.writesSessionRows
        )
    }
}

// The names a statement holds, unquoted in capitals and quoted in capitals too, since DM8 set up with CASE_SENSITIVE=N
// matches either way and a wrong match only costs a read.
struct SQLSessionCodeScan {
    // A WITH list counts by the statement it belongs to, which on DM8 can be an INSERT or an UPDATE.
    private static let readHeads: Set<String> = ["DESC", "DESCRIBE", "EXPLAIN", "SELECT", "SHOW"]
    // Session commands and transaction control, and ALTER SESSION, which neither fire a trigger nor call code.
    private static let rowlessHeads: Set<String> = ["COMMIT", "LOCK", "ROLLBACK", "SAVEPOINT", "SET"]
    // Writes that touch only what they name, unless a trigger runs.
    private static let namedWriteHeads: Set<String> = [
        "ALTER", "COMMENT", "COMMIT", "CREATE", "DELETE", "DROP", "GRANT", "INSERT", "LOCK", "MERGE", "RENAME", "REVOKE",
        "ROLLBACK", "SAVEPOINT", "SET", "TRUNCATE", "UPDATE"
    ]
    private static let doubleQuote = UInt16(UnicodeScalar("\"").value)
    private static let hash = UInt16(UnicodeScalar("#").value)
    private static let at = UInt16(UnicodeScalar("@").value)

    private(set) var names: Set<String> = []
    // A name behind a database link resolves on another server, which nobody read. Both engines continue a name
    // through `#` and `$`.
    private(set) var reachesRemoteObject = false
    private(set) var head: String?
    private var second: String?

    var headsRead: Bool { head.map(Self.readHeads.contains) ?? false }
    var headsKnownWrite: Bool { head.map(Self.namedWriteHeads.contains) ?? false }
    var headsRowless: Bool {
        guard let head else { return false }
        return Self.rowlessHeads.contains(head) || (head == "ALTER" && second == "SESSION")
    }

    init(_ statement: String, grammar: SQLLexicalGrammar) {
        let text = statement as NSString
        var words: [(start: Int, word: String)] = []
        var index = 0
        while index < text.length {
            if let span = SQLNonCodeSpan.span(at: index, in: text, grammar: grammar) {
                if span.kind == .quoted, text.character(at: span.start) == Self.doubleQuote {
                    let inner = NSRange(location: span.start + 1, length: max(0, span.contentEnd - span.start - 1))
                    names.insert(
                        text.substring(with: inner).replacingOccurrences(of: "\"\"", with: "\"", options: .literal)
                            .uppercased()
                    )
                }
                index = max(span.end, index + 1)
                continue
            }
            if text.character(at: index) == Self.at { reachesRemoteObject = true }
            let start = index
            while index < text.length, Self.continuesName(text.character(at: index)) { index += 1 }
            guard index > start else {
                index += 1
                continue
            }
            guard !Self.isDigit(text.character(at: start)) else { continue }
            let word = text.substring(with: NSRange(location: start, length: index - start)).uppercased()
            if head == nil {
                head = word
            } else if second == nil {
                second = word
            }
            words.append((start, word))
            names.insert(word)
        }
        if head == "WITH" {
            // A list this reader cannot follow leaves the statement neither a read nor a known write.
            let main = SQLCommonTableExpressions.read(statement, grammar: grammar)?.mainStatement
            head = main.flatMap { location in words.first { $0.start >= location }?.word }
        }
    }

    private static func continuesName(_ unit: UInt16) -> Bool {
        unit == hash || SQLFunctionCallScanner.isIdentifierUnit(unit)
    }

    private static func isDigit(_ unit: UInt16) -> Bool {
        (0x30...0x39).contains(unit)
    }
}

// The catalog of each schema a session has been on, kept a minute so a function or trigger another session creates is
// seen. DDL that may have created, replaced or dropped one of the session's own forgets them all.
public final class SQLSessionCodeCatalogCache: @unchecked Sendable {
    private struct Entry {
        let catalog: SQLSessionCodeCatalog
        let age: @Sendable () -> Duration
    }

    private let lock = NSLock()
    private let lifetime: Duration
    private let stopwatch: @Sendable () -> @Sendable () -> Duration
    private var entries: [String: Entry] = [:]
    private var generation: UInt64 = 0

    public init<C: Clock<Duration>>(lifetime: Duration = .seconds(60), clock: C = ContinuousClock()) {
        self.lifetime = lifetime
        stopwatch = {
            let start = clock.now
            return { start.duration(to: clock.now) }
        }
    }

    // `read` runs `SQLSessionCodeCatalog.query` on the session. A read that a forget overtook answers this caller and
    // is not kept.
    public func catalog(
        forSchema schema: String?,
        read: () async throws -> [[String?]]
    ) async throws -> SQLSessionCodeCatalog {
        if let schema, let cached = cached(forSchema: schema) { return cached }
        let (started, age) = lock.withLock { (generation, stopwatch()) }
        let catalog = SQLSessionCodeCatalog(rows: try await read())
        guard let key = catalog.schema ?? schema else { return catalog }
        lock.withLock {
            if generation == started { entries[key] = Entry(catalog: catalog, age: age) }
        }
        return catalog
    }

    public func forgetAll() {
        lock.withLock {
            generation &+= 1
            entries = [:]
        }
    }

    private func cached(forSchema schema: String) -> SQLSessionCodeCatalog? {
        lock.withLock {
            guard let entry = entries[schema], entry.age() < lifetime else { return nil }
            return entry.catalog
        }
    }
}
