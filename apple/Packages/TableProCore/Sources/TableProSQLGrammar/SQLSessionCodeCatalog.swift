import Foundation
import TableProSQLQuoting

// What a statement on Oracle or DM8 can name that runs code its text does not show, or that keeps rows for the session.
// Measured on Oracle 23 Free and DM8: a function called by its bare name from a query or an UPDATE, a trigger on the
// table a write names, and a view over a function each ran ALTER SESSION SET CURRENT_SCHEMA or SET SCHEMA.
public struct SQLSessionCodeCatalog: Sendable, Equatable {
    // The schema the rows describe, as the session reported it while reading them.
    public let schema: String?
    // Functions, packages, object types, whose static methods a query can call, and DM8 classes in the schema, and
    // synonyms there or public that reach one.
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
        let codeTypes = isDameng ? "'FUNCTION', 'PACKAGE', 'TYPE', 'CLASS'" : "'FUNCTION', 'PACKAGE', 'TYPE'"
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
               AND d.REFERENCED_TYPE IN (\(codeTypes), 'VIEW', 'SYNONYM')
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

    // What moves when the current schema's own objects, the triggers that reach its tables or the database, the session
    // temporary tables or the users change: a count catches a create or a drop, and LAST_DDL_TIME a replace. One row
    // each, tagged, read before every statement that may reach code, so it names the owner and never scans the
    // dictionary's other schemas. LAST_DDL_TIME keeps whole seconds, so a replace in the second the catalog was read
    // leaves the marker as it was: while the newest DDL is that recent, the `R` row carries the server's clock to the
    // microsecond, and no two markers match.
    public static func markerQuery(forDatabaseTypeId typeId: String, systemSchemas: [String]) -> String {
        let current = "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')"
        let isDameng = typeId == "Dameng"
        let literals = systemSchemas.map { SQLQuoting.stringLiteral($0) }.joined(separator: ", ")
        let excluded = literals.isEmpty ? "" : " WHERE u.USERNAME NOT IN (\(literals))"
        let userOwned = literals.isEmpty ? "" : " AND t.OWNER NOT IN (\(literals))"
        let users = isDameng
            ? """
              (SELECT USERNAME FROM SYS.ALL_USERS UNION
                SELECT OBJECT_NAME FROM SYS.ALL_OBJECTS WHERE OBJECT_TYPE = 'SCH') u
              """
            : "SYS.ALL_USERS u"
        let triggers = """
            SYS.ALL_TRIGGERS g, SYS.ALL_OBJECTS o
             WHERE o.OWNER = g.OWNER AND o.OBJECT_NAME = g.TRIGGER_NAME AND o.OBJECT_TYPE = 'TRIGGER'
               AND (g.TABLE_OWNER = \(current) OR g.BASE_OBJECT_TYPE NOT IN ('TABLE', 'VIEW'))
            """
        let temporary = """
            SYS.ALL_TABLES t, SYS.ALL_OBJECTS o
             WHERE o.OWNER = t.OWNER AND o.OBJECT_NAME = t.TABLE_NAME AND o.OBJECT_TYPE = 'TABLE'
               AND t.TEMPORARY = 'Y' AND t.DURATION = 'SYS$SESSION'\(userOwned)
            """
        let recent = "o.LAST_DDL_TIME >= SYSDATE - 1 / 86400"
        return """
            SELECT 'O', COUNT(*), MAX(o.LAST_DDL_TIME) FROM SYS.ALL_OBJECTS o WHERE o.OWNER = \(current)
            UNION ALL
            SELECT 'T', COUNT(*), MAX(o.LAST_DDL_TIME) FROM \(triggers)
            UNION ALL
            SELECT 'G', COUNT(*), MAX(o.LAST_DDL_TIME) FROM \(temporary)
            UNION ALL
            SELECT 'U', COUNT(*), CAST(NULL AS DATE) FROM \(users)\(excluded)
            UNION ALL
            SELECT 'R', CASE WHEN EXISTS (SELECT 1 FROM SYS.ALL_OBJECTS o WHERE o.OWNER = \(current) AND \(recent))
                  OR EXISTS (SELECT 1 FROM \(triggers) AND \(recent))
                  OR EXISTS (SELECT 1 FROM \(temporary) AND \(recent))
                THEN TO_NUMBER(TO_CHAR(SYSTIMESTAMP, 'HH24MISSFF6')) ELSE 0 END, CAST(NULL AS DATE)\(isDameng ? "" : " FROM SYS.DUAL")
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
        guard !sessionTemporary.isEmpty, !scan.headsRowless else {
            return SQLCodeReach(runsCode: runsCode, writesSessionRows: false)
        }
        // A procedure or block may fill a temporary table its text never names, as may code a write sets off.
        let writes = scan.headsRead
            ? readCallsCode(scan)
            : runsCode || !scan.headsKnownWrite || !scan.names.isDisjoint(with: sessionTemporary)
        return SQLCodeReach(runsCode: runsCode, writesSessionRows: writes)
    }

    // A function a query calls can fill a temporary table through an autonomous transaction, and so can a view over
    // one. Nobody read another schema's objects, and a function there needs no parentheses when it takes no arguments,
    // so any name qualified by one counts, a table there too.
    private func readCallsCode(_ scan: SQLSessionCodeScan) -> Bool {
        !scan.names.isDisjoint(with: code) || !scan.names.isDisjoint(with: views)
            || !scan.names.isDisjoint(with: otherSchemas)
    }

    // Oracle and DM8 share the built-ins this reads. A type that takes a length, as in a CAST, is no call.
    private static func callsUnlistedFunction(_ statement: String, grammar: SQLLexicalGrammar) -> Bool {
        SQLReadOnlyFunctionCalls.callsUnlistedFunction(
            statement, databaseTypeId: "Oracle", readings: .single(grammar), typeNames: lengthTypes
        )
    }

    private static let lengthTypes: Set<String> = [
        "BINARY", "BIT", "CHAR", "CHARACTER", "DATETIME", "DEC", "DECIMAL", "FLOAT", "INTERVAL", "NCHAR", "NUMBER",
        "NUMERIC", "NVARCHAR", "NVARCHAR2", "RAW", "TIME", "TIMESTAMP", "VARBINARY", "VARCHAR", "VARCHAR2"
    ]

    // Session commands and transaction control run no code, so they skip the catalog read: a COMMIT never waits on it,
    // nor has a timeout in it close the session first.
    public static func mayReachCode(_ statement: String, grammar: SQLLexicalGrammar) -> Bool {
        !SQLSessionCodeScan(statement, grammar: grammar).headsRowless
    }

    // A statement after DDL in the same script, which may have made code or a temporary table this catalog lacks. A read
    // counts as filling a table when it calls code the catalog lists, calls any function it does not, or follows DDL
    // that may have made code reachable without a call, such as a view or a function called with no parentheses.
    public func reachAfterCatalogChange(
        of statement: String,
        grammar: SQLLexicalGrammar,
        after change: SQLScriptCatalogChange
    ) -> SQLCodeReach {
        let scan = SQLSessionCodeScan(statement, grammar: grammar)
        guard change.createdSessionTable || !sessionTemporary.isEmpty, !scan.headsRowless else {
            return SQLCodeReach(runsCode: true, writesSessionRows: false)
        }
        guard scan.headsRead else { return SQLCodeReach(runsCode: true, writesSessionRows: true) }
        let writes = change.createdCode || readCallsCode(scan)
            || Self.callsUnlistedFunction(statement, grammar: grammar)
        return SQLCodeReach(runsCode: true, writesSessionRows: writes)
    }

    // A temporary table only ON COMMIT PRESERVE ROWS keeps rows past the transaction.
    public static func createsSessionTable(_ statement: String, grammar: SQLLexicalGrammar) -> Bool {
        let scan = SQLSessionCodeScan(statement, grammar: grammar)
        return scan.head == "CREATE" && scan.names.isSuperset(of: ["TEMPORARY", "PRESERVE", "ROWS"])
    }

    private static let codeObjectWords: Set<String> = ["CLASS", "FUNCTION", "PACKAGE", "SYNONYM", "TYPE", "VIEW"]

    // Code a later read can reach by a name alone: a CREATE of code, a view or a synonym, and a block or call, whose
    // dynamic SQL may create any of them. A table with a column named TYPE counts too, which costs only a report.
    public static func createsCode(_ statement: String, grammar: SQLLexicalGrammar) -> Bool {
        let scan = SQLSessionCodeScan(statement, grammar: grammar)
        if scan.head == "CREATE" { return !scan.names.isDisjoint(with: codeObjectWords) }
        return !scan.headsRead && !scan.headsRowless && !scan.headsKnownWrite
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

// What the DDL a script ran before a statement may have made that the catalog read before the script lacks.
public struct SQLScriptCatalogChange: Sendable, Equatable {
    public var createdSessionTable: Bool
    public var createdCode: Bool

    public init(createdSessionTable: Bool = false, createdCode: Bool = false) {
        self.createdSessionTable = createdSessionTable
        self.createdCode = createdCode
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

// What one read of a schema's catalog returned. A read the row limit cut is no catalog: the rows it lost may be the very
// code that moves the schema.
public enum SQLSessionCodeCatalogRead: Sendable, Equatable {
    case rows([[String?]])
    case truncated
}

// The catalog of each schema a session has been on. An entry is trusted while the change marker read before it still
// answers the same, so code another session creates in the schema is seen by the next statement. What the marker does not
// cover, public synonyms and other schemas' code, is read again once the entry is a minute old. DDL that may have
// created, replaced or dropped one of the session's own forgets them all.
public final class SQLSessionCodeCatalogCache: @unchecked Sendable {
    private struct Entry {
        // Nil for a catalog the row limit cut, so every statement in the schema counts as running code until it changes.
        let catalog: SQLSessionCodeCatalog?
        let marker: [[String?]]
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

    // `marker` runs `SQLSessionCodeCatalog.markerQuery` and `read` runs `SQLSessionCodeCatalog.query`, both on the
    // session. Nil when the catalog could not be read whole. The marker is read before the catalog, so DDL that lands
    // between the two moves it and the next statement reads the catalog again. A read that a forget overtook answers
    // this caller and is not kept.
    public func catalog(
        forSchema schema: String?,
        marker readMarker: () async throws -> [[String?]],
        read: () async throws -> SQLSessionCodeCatalogRead
    ) async throws -> SQLSessionCodeCatalog? {
        let (started, age) = lock.withLock { (generation, stopwatch()) }
        let marker = Self.normalized(try await readMarker())
        if let schema, let cached = cached(forSchema: schema), cached.marker == marker { return cached.catalog }
        let catalog: SQLSessionCodeCatalog?
        switch try await read() {
        case .rows(let rows): catalog = SQLSessionCodeCatalog(rows: rows)
        case .truncated: catalog = nil
        }
        guard let key = catalog?.schema ?? schema else { return catalog }
        lock.withLock {
            if generation == started { entries[key] = Entry(catalog: catalog, marker: marker, age: age) }
        }
        return catalog
    }

    public func forgetAll() {
        lock.withLock {
            generation &+= 1
            entries = [:]
        }
    }

    private func cached(forSchema schema: String) -> Entry? {
        lock.withLock {
            guard let entry = entries[schema], entry.age() < lifetime else { return nil }
            return entry
        }
    }

    // A UNION ALL promises no row order.
    private static func normalized(_ rows: [[String?]]) -> [[String?]] {
        rows.sorted { ($0.first ?? nil) ?? "" < ($1.first ?? nil) ?? "" }
    }
}
