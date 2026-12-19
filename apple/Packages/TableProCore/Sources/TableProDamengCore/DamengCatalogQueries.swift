import Foundation
import TableProSQLGrammar

// Every value goes as a bind. Column orders below are what the row readers in this file read.
public struct DamengCatalogQuery: Sendable, Equatable {
    public let sql: String
    public let parameters: [String]

    public init(_ sql: String, parameters: [String] = []) {
        self.sql = sql
        self.parameters = parameters
    }
}

public struct DamengTableRow: Sendable, Equatable {
    public let name: String
    public let type: String
    public let schema: String?
    public let comment: String?
    public let partitionCount: Int?
}

public struct DamengColumnRow: Sendable, Equatable {
    public let table: String
    public let name: String
    public let dataType: String
    public let isNullable: Bool
    public let isPrimaryKey: Bool
    public let defaultValue: String?
    public let comment: String?
}

public struct DamengIdentityRow: Sendable, Equatable {
    public let table: String
    public let column: String
    public let identity: DamengIdentity?
}

public struct DamengIndexRow: Sendable, Equatable {
    public let table: String
    public let name: String
    public let isUnique: Bool
    public let isPrimary: Bool
    // A function key reads as the column it names; DESC keys keep their column.
    public let columns: [String]
}

public struct DamengForeignKeyRow: Sendable, Equatable {
    public let table: String
    public let name: String
    public let column: String
    public let referencedTable: String
    public let referencedColumn: String
    public let referencedSchema: String?
    public let onDelete: String
}

public struct DamengTriggerRow: Sendable, Equatable {
    public let name: String
    public let schema: String?
    public let table: String?
    public let timing: String
    // Nil for a schema or database event trigger.
    public let orientation: String?
    public let event: String
    public let isEnabled: Bool?
    public let definition: String?
}

public struct DamengSequenceRow: Sendable, Equatable {
    public let name: String
    public let schema: String?
    public let minValue: String?
    public let maxValue: String?
    public let increment: String?
    public let cycles: Bool
    public let isOrdered: Bool
    public let cacheSize: String?
    // The high-water mark past every cached value, which is where a recreated sequence has to start.
    public let lastNumber: String?
}

public struct DamengPartitionRow: Sendable, Equatable {
    public let name: String
    public let position: Int?
    public let rowCount: Int?
    public let bound: String?
    public let isComposite: Bool
}

public struct DamengSubpartitionRow: Sendable, Equatable {
    public let parent: String
    public let name: String
    public let position: Int?
}

public struct DamengSourceRow: Sendable, Equatable {
    public let name: String
    public let type: String
    public let text: String
}

public struct DamengSynonymRow: Sendable, Equatable {
    public let name: String
    public let schema: String?
    public let targetSchema: String?
    public let targetName: String
    public let dbLink: String?
}

public struct DamengTableSizeRow: Sendable, Equatable {
    public let table: String
    public let rowCount: Int64?
    public let totalBytes: Int64?
    public let indexBytes: Int64?
}

public struct DamengObjectRow: Sendable, Equatable {
    public let name: String
    public let type: String
    public let status: String?
}

public enum DamengCatalogQueries {
    // MARK: - Tables and columns

    // A partitioned table lists as PARTITIONED TABLE so its partitions nest under it.
    public static func tables(owners: [String]) -> DamengCatalogQuery {
        let list = placeholders(owners.count)
        return DamengCatalogQuery(
            """
            SELECT x.TABLE_NAME, x.TABLE_TYPE, x.OWNER, c.COMMENTS, x.PARTITIONED, p.PARTITION_COUNT
            FROM (
                SELECT OWNER, TABLE_NAME, 'TABLE' AS TABLE_TYPE, PARTITIONED FROM SYS.ALL_TABLES WHERE OWNER IN (\(list))
                UNION ALL
                SELECT OWNER, VIEW_NAME, 'VIEW', 'NO' FROM SYS.ALL_VIEWS WHERE OWNER IN (\(list))
            ) x
            LEFT JOIN SYS.ALL_TAB_COMMENTS c
              ON c.OWNER = x.OWNER AND c.TABLE_NAME = x.TABLE_NAME AND c.TABLE_TYPE = x.TABLE_TYPE
            LEFT JOIN SYS.ALL_PART_TABLES p ON p.OWNER = x.OWNER AND p.TABLE_NAME = x.TABLE_NAME
            ORDER BY 3, 1
            """,
            parameters: owners + owners
        )
    }

    public static func tableRow(_ row: [String?]) -> DamengTableRow? {
        guard let name = row.catalogText(at: 0) else { return nil }
        let isView = row.catalogText(at: 1) == "VIEW"
        let isPartitioned = row.catalogText(at: 4)?.uppercased() == "YES"
        return DamengTableRow(
            name: name,
            type: isView ? "VIEW" : (isPartitioned ? "PARTITIONED TABLE" : "TABLE"),
            schema: row.catalogText(at: 2),
            comment: nonEmpty(row.catalogText(at: 3)),
            partitionCount: isPartitioned ? row.catalogText(at: 5).flatMap { Int($0) } : nil
        )
    }

    // ALL_COL_COMMENTS.OWNER is the schema's owning user; SCHEMA_NAME is the schema.
    public static func columns(schema: String, table: String?) -> DamengCatalogQuery {
        let keyTable = table == nil ? "" : " AND ac.TABLE_NAME = ?"
        let columnTable = table == nil ? "" : " AND c.TABLE_NAME = ?"
        return DamengCatalogQuery(
            """
            SELECT c.TABLE_NAME, c.COLUMN_NAME, c.DATA_TYPE, c.DATA_LENGTH, c.DATA_PRECISION, c.DATA_SCALE,
                   c.CHAR_LENGTH, c.NULLABLE, c.DATA_DEFAULT, com.COMMENTS,
                   CASE WHEN pk.COLUMN_NAME IS NOT NULL THEN 'Y' ELSE 'N' END AS IS_PK
            FROM SYS.ALL_TAB_COLUMNS c
            LEFT JOIN (
                SELECT acc.TABLE_NAME, acc.COLUMN_NAME
                FROM SYS.ALL_CONS_COLUMNS acc
                JOIN SYS.ALL_CONSTRAINTS ac ON ac.OWNER = acc.OWNER AND ac.CONSTRAINT_NAME = acc.CONSTRAINT_NAME
                WHERE ac.CONSTRAINT_TYPE = 'P' AND ac.OWNER = ?\(keyTable)
            ) pk ON pk.TABLE_NAME = c.TABLE_NAME AND pk.COLUMN_NAME = c.COLUMN_NAME
            LEFT JOIN SYS.ALL_COL_COMMENTS com
              ON com.SCHEMA_NAME = c.OWNER AND com.TABLE_NAME = c.TABLE_NAME AND com.COLUMN_NAME = c.COLUMN_NAME
            WHERE c.OWNER = ?\(columnTable)
            ORDER BY c.TABLE_NAME, c.COLUMN_ID
            """,
            parameters: scoped(schema, table) + scoped(schema, table)
        )
    }

    public static func columnRow(_ row: [String?]) -> DamengColumnRow? {
        guard let table = row.catalogText(at: 0), let name = row.catalogText(at: 1) else { return nil }
        return DamengColumnRow(
            table: table,
            name: name,
            dataType: DamengColumnType.spelling(
                dataType: row.catalogText(at: 2) ?? "VARCHAR",
                dataLength: integer(row.catalogText(at: 3)),
                precision: integer(row.catalogText(at: 4)),
                scale: integer(row.catalogText(at: 5)),
                charLength: integer(row.catalogText(at: 6))
            ),
            isNullable: row.catalogText(at: 7) != "N",
            isPrimaryKey: row.catalogText(at: 10) == "Y",
            defaultValue: nonEmpty(row.catalogText(at: 8)),
            comment: nonEmpty(row.catalogText(at: 9))
        )
    }

    // ALL_TAB_COLUMNS has no identity flag. VSYSCOLUMNS is readable without the DBA role, SYSCOLUMNS is not, and
    // IDENT_SEED fails on a table without an identity column, so it runs only on rows the bit selected.
    public static func identityColumns(schema: String, table: String?) -> DamengCatalogQuery {
        let tableFilter = table == nil ? "" : " AND o.OBJECT_NAME = ?"
        let qualified = #"'"' || REPLACE(o.OWNER, '"', '""') || '"."' || REPLACE(o.OBJECT_NAME, '"', '""') || '"'"#
        return DamengCatalogQuery(
            """
            SELECT o.OBJECT_NAME, sc.NAME, IDENT_SEED(\(qualified)), IDENT_INCR(\(qualified))
            FROM SYS.ALL_OBJECTS o
            JOIN SYS.VSYSCOLUMNS sc ON sc.ID = o.OBJECT_ID
            WHERE o.OWNER = ? AND o.OBJECT_TYPE = 'TABLE'\(tableFilter) AND BITAND(sc.INFO2, 1) = 1
            """,
            parameters: scoped(schema, table)
        )
    }

    public static func identityRow(_ row: [String?]) -> DamengIdentityRow? {
        guard let table = row.catalogText(at: 0), let column = row.catalogText(at: 1) else { return nil }
        var identity: DamengIdentity?
        if let seed = row.catalogText(at: 2), let increment = row.catalogText(at: 3),
           Int64(seed) != nil, Int64(increment) != nil {
            identity = DamengIdentity(seed: seed, increment: increment)
        }
        return DamengIdentityRow(table: table, column: column, identity: identity)
    }

    // MARK: - Indexes

    // GENERATED marks the implicit rowid CLUSTER index, which is no index of the user's, and the index behind a PRIMARY
    // KEY or UNIQUE constraint, which is: schema compare rebuilds a table's unique keys from this list. VIRTUAL is a
    // foreign key's helper.
    public static func indexes(schema: String, table: String?) -> DamengCatalogQuery {
        let tableFilter = table == nil ? "" : " AND i.TABLE_NAME = ?"
        return DamengCatalogQuery(
            """
            SELECT i.TABLE_NAME, i.INDEX_NAME, i.UNIQUENESS, ic.COLUMN_NAME,
                   CASE WHEN c.CONSTRAINT_TYPE = 'P' THEN 'Y' ELSE 'N' END AS IS_PK
            FROM SYS.ALL_INDEXES i
            JOIN SYS.ALL_IND_COLUMNS ic ON ic.INDEX_OWNER = i.OWNER AND ic.INDEX_NAME = i.INDEX_NAME
            LEFT JOIN SYS.ALL_CONSTRAINTS c
              ON c.OWNER = i.OWNER AND c.INDEX_NAME = i.INDEX_NAME AND c.CONSTRAINT_TYPE IN ('P', 'U')
            WHERE i.OWNER = ?\(tableFilter)
              AND i.INDEX_TYPE <> 'VIRTUAL'
              AND (i.GENERATED = 'N' OR c.CONSTRAINT_NAME IS NOT NULL)
            ORDER BY i.TABLE_NAME, i.INDEX_NAME, ic.COLUMN_POSITION
            """,
            parameters: scoped(schema, table)
        )
    }

    public static func indexRows(_ rows: [[String?]]) -> [DamengIndexRow] {
        var order: [String] = []
        var first: [String: [String?]] = [:]
        var columns: [String: [String]] = [:]
        for row in rows {
            guard let table = row.catalogText(at: 0), let name = row.catalogText(at: 1) else { continue }
            let key = table + "\u{0}" + name
            if first[key] == nil {
                order.append(key)
                first[key] = row
            }
            if let column = row.catalogText(at: 3) {
                columns[key, default: []].append(column)
            }
        }
        return order.compactMap { key in
            guard let row = first[key], let table = row.catalogText(at: 0), let name = row.catalogText(at: 1) else {
                return nil
            }
            return DamengIndexRow(
                table: table,
                name: name,
                isUnique: row.catalogText(at: 2) == "UNIQUE",
                isPrimary: row.catalogText(at: 4) == "Y",
                columns: columns[key] ?? []
            )
        }
    }

    // The indexes a dump recreates after the rows, one row per key column. A PRIMARY KEY or UNIQUE constraint's index
    // comes with the table, and a VIRTUAL one is the helper DM adds for a foreign key.
    public static func indexDefinitions(schema: String, table: String?) -> DamengCatalogQuery {
        let tableFilter = table == nil ? "" : " AND i.TABLE_NAME = ?"
        return DamengCatalogQuery(
            """
            SELECT i.TABLE_NAME, i.INDEX_NAME, i.UNIQUENESS, ic.COLUMN_NAME, ic.DESCEND, i.INDEX_TYPE, i.GENERATED,
                   INDEXDEF(o.OBJECT_ID, 1)
            FROM SYS.ALL_INDEXES i
            JOIN SYS.ALL_IND_COLUMNS ic ON ic.INDEX_OWNER = i.OWNER AND ic.INDEX_NAME = i.INDEX_NAME
            JOIN SYS.ALL_OBJECTS o ON o.OWNER = i.OWNER AND o.OBJECT_NAME = i.INDEX_NAME AND o.OBJECT_TYPE = 'INDEX'
            WHERE i.OWNER = ?\(tableFilter)
              AND i.INDEX_TYPE <> 'VIRTUAL'
              AND i.GENERATED = 'N'
              AND NOT EXISTS (
                SELECT 1 FROM SYS.ALL_CONSTRAINTS c
                WHERE c.OWNER = i.OWNER AND c.INDEX_NAME = i.INDEX_NAME AND c.CONSTRAINT_TYPE IN ('P', 'U')
              )
            ORDER BY i.TABLE_NAME, i.INDEX_NAME, ic.COLUMN_POSITION
            """,
            parameters: scoped(schema, table)
        )
    }

    public static func indexDefinitionRow(_ row: [String?]) -> (table: String, index: DamengDDLIndexes.Row)? {
        guard let table = row.catalogText(at: 0), let name = row.catalogText(at: 1),
              let column = row.catalogText(at: 3) else { return nil }
        return (table, DamengDDLIndexes.Row(
            name: name,
            isUnique: row.catalogText(at: 2)?.uppercased() == "UNIQUE",
            column: column,
            isDescending: row.catalogText(at: 4)?.uppercased() == "DESC",
            indexType: row.catalogText(at: 5) ?? "NORMAL",
            isGenerated: row.catalogText(at: 6)?.uppercased() == "Y",
            definition: row.catalogText(at: 7)
        ))
    }

    // MARK: - Constraints

    public static func foreignKeys(schema: String, table: String?) -> DamengCatalogQuery {
        let tableFilter = table == nil ? "" : " AND ac.TABLE_NAME = ?"
        return DamengCatalogQuery(
            """
            SELECT ac.TABLE_NAME, ac.CONSTRAINT_NAME, acc.COLUMN_NAME, rc.TABLE_NAME, rcc.COLUMN_NAME,
                   ac.DELETE_RULE, rc.OWNER
            FROM SYS.ALL_CONSTRAINTS ac
            JOIN SYS.ALL_CONS_COLUMNS acc ON acc.OWNER = ac.OWNER AND acc.CONSTRAINT_NAME = ac.CONSTRAINT_NAME
            JOIN SYS.ALL_CONSTRAINTS rc ON rc.OWNER = ac.R_OWNER AND rc.CONSTRAINT_NAME = ac.R_CONSTRAINT_NAME
            JOIN SYS.ALL_CONS_COLUMNS rcc
              ON rcc.OWNER = rc.OWNER AND rcc.CONSTRAINT_NAME = rc.CONSTRAINT_NAME AND rcc.POSITION = acc.POSITION
            WHERE ac.CONSTRAINT_TYPE = 'R' AND ac.OWNER = ?\(tableFilter)
            ORDER BY ac.TABLE_NAME, ac.CONSTRAINT_NAME, acc.POSITION
            """,
            parameters: scoped(schema, table)
        )
    }

    public static func foreignKeyRow(_ row: [String?]) -> DamengForeignKeyRow? {
        guard let table = row.catalogText(at: 0),
              let name = row.catalogText(at: 1),
              let column = row.catalogText(at: 2),
              let referencedTable = row.catalogText(at: 3),
              let referencedColumn = row.catalogText(at: 4) else { return nil }
        return DamengForeignKeyRow(
            table: table,
            name: name,
            column: column,
            referencedTable: referencedTable,
            referencedColumn: referencedColumn,
            referencedSchema: row.catalogText(at: 6),
            onDelete: row.catalogText(at: 5) ?? "NO ACTION"
        )
    }

    // Read by `DamengTableDDL.constraints(from:)`.
    public static func tableConstraints(schema: String, table: String) -> DamengCatalogQuery {
        DamengCatalogQuery(
            """
            SELECT c.CONSTRAINT_NAME, c.CONSTRAINT_TYPE, c.STATUS, c.VALIDATED, c.SEARCH_CONDITION, cc.COLUMN_NAME,
                   i.INDEX_TYPE
            FROM SYS.ALL_CONSTRAINTS c
            LEFT JOIN SYS.ALL_CONS_COLUMNS cc ON cc.OWNER = c.OWNER AND cc.CONSTRAINT_NAME = c.CONSTRAINT_NAME
            LEFT JOIN SYS.ALL_INDEXES i ON i.OWNER = c.OWNER AND i.INDEX_NAME = c.INDEX_NAME
            WHERE c.OWNER = ? AND c.TABLE_NAME = ? AND c.CONSTRAINT_TYPE IN ('P', 'U', 'C')
            ORDER BY c.CONSTRAINT_NAME, cc.POSITION, cc.COLUMN_NAME
            """,
            parameters: [schema, table]
        )
    }

    // MARK: - Comments

    // The relation's own comment first, then its columns in table order.
    public static func comments(schema: String, table: String) -> DamengCatalogQuery {
        DamengCatalogQuery(
            """
            SELECT x.COLUMN_NAME, x.TABLE_TYPE, x.COMMENTS
            FROM (
                SELECT NULL AS COLUMN_NAME, TABLE_TYPE, COMMENTS, 0 AS POSITION
                FROM SYS.ALL_TAB_COMMENTS
                WHERE OWNER = ? AND TABLE_NAME = ? AND COMMENTS IS NOT NULL
                UNION ALL
                SELECT cc.COLUMN_NAME, NULL, cc.COMMENTS, tc.COLUMN_ID
                FROM SYS.ALL_COL_COMMENTS cc
                JOIN SYS.ALL_TAB_COLUMNS tc
                  ON tc.OWNER = cc.SCHEMA_NAME AND tc.TABLE_NAME = cc.TABLE_NAME AND tc.COLUMN_NAME = cc.COLUMN_NAME
                WHERE cc.SCHEMA_NAME = ? AND cc.TABLE_NAME = ? AND cc.COMMENTS IS NOT NULL
            ) x
            ORDER BY x.POSITION
            """,
            parameters: [schema, table, schema, table]
        )
    }

    public static func commentStatements(
        _ rows: [[String?]],
        qualifiedTable: String,
        quote: (String) -> String,
        literal: (String) -> String
    ) -> [String] {
        rows.compactMap { row in
            guard let comment = row.catalogText(at: 2), !comment.isEmpty else { return nil }
            guard let column = row.catalogText(at: 0) else {
                return DamengTableDDL.commentOnRelation(
                    qualifiedName: qualifiedTable,
                    isView: row.catalogText(at: 1) == "VIEW",
                    comment: comment,
                    literal: literal
                )
            }
            return DamengTableDDL.commentOnColumn(
                qualifiedTable: qualifiedTable, column: column, comment: comment, quote: quote, literal: literal
            )
        }
    }

    // MARK: - Views

    // DBMS_METADATA is an optional system package; 0 means it was never created on this server.
    public static let metadataPackageCheck = "SELECT SF_CHECK_SYSTEM_PACKAGE('DBMS_METADATA')"

    // GET_DDL('VIEW') returns the statement as it was written, so a view keeps its column list and options.
    public static func viewDDL(schema: String, view: String) -> DamengCatalogQuery {
        DamengCatalogQuery("SELECT DBMS_METADATA.GET_DDL('VIEW', ?, ?)", parameters: [view, schema])
    }

    // DM keeps a view's, trigger's or routine's CREATE as it was typed, OR REPLACE or not; with it the text runs over
    // the object it came from, which an edit saves back in place.
    public static func replacingCreate(_ ddl: String) -> String {
        let text = ddl.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let create = text.range(of: #"^CREATE\s++"#, options: [.regularExpression, .caseInsensitive]),
              leadingWords(of: text, count: 3).dropFirst() != ["OR", "REPLACE"]
        else { return text }
        return "CREATE OR REPLACE " + text[create.upperBound...]
    }

    // Past comments, which DM keeps between the keywords as they were typed.
    private static func leadingWords(of text: String, count: Int) -> [String] {
        let source = text as NSString
        let grammar = DamengGrammar.execution(backslashEscapes: false)
        var words: [String] = []
        var index = 0
        while index < source.length, words.count < count {
            if let span = SQLNonCodeSpan.span(at: index, in: source, grammar: grammar) {
                guard span.kind.isComment else { break }
                index = max(span.end, index + 1)
                continue
            }
            guard let scalar = UnicodeScalar(source.character(at: index)) else { break }
            if CharacterSet.whitespacesAndNewlines.contains(scalar) {
                index += 1
                continue
            }
            guard CharacterSet.letters.contains(scalar) else { break }
            var end = index
            while end < source.length, let next = UnicodeScalar(source.character(at: end)),
                  CharacterSet.letters.contains(next) {
                end += 1
            }
            words.append(source.substring(with: NSRange(location: index, length: end - index)).uppercased())
            index = end
        }
        return words
    }

    public static func viewText(schema: String, view: String) -> DamengCatalogQuery {
        DamengCatalogQuery(
            "SELECT TEXT FROM SYS.ALL_VIEWS WHERE OWNER = ? AND VIEW_NAME = ?",
            parameters: [schema, view]
        )
    }

    public static func isView(schema: String, name: String) -> DamengCatalogQuery {
        DamengCatalogQuery(
            "SELECT COUNT(*) FROM SYS.ALL_VIEWS WHERE OWNER = ? AND VIEW_NAME = ?",
            parameters: [schema, name]
        )
    }

    // MARK: - Routines and packages

    // DM 8.1 keeps a procedure's and a function's whole CREATE as one TYPE 'PROC' row; an Oracle-shaped build splits
    // it into lines under the object's own type.
    public static func routineSource(schema: String, name: String, isFunction: Bool) -> DamengCatalogQuery {
        DamengCatalogQuery(
            """
            SELECT TEXT FROM SYS.ALL_SOURCE
            WHERE OWNER = ? AND NAME = ? AND TYPE IN ('PROC', ?)
            ORDER BY LINE
            """,
            parameters: [schema, name, isFunction ? "FUNCTION" : "PROCEDURE"]
        )
    }

    public static func sourceText(_ rows: [[String?]]) -> String? {
        let text = rows.compactMap { $0.catalogText(at: 0) }.joined()
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        return text.uppercased().hasPrefix("CREATE") ? replacingCreate(text) : "CREATE OR REPLACE \(text)"
    }

    public static func objects(schema: String, types: [String], name: String? = nil) -> DamengCatalogQuery {
        let nameFilter = name == nil ? "" : " AND OBJECT_NAME = ?"
        return DamengCatalogQuery(
            """
            SELECT OBJECT_NAME, OBJECT_TYPE, STATUS FROM SYS.ALL_OBJECTS
            WHERE OWNER = ? AND OBJECT_TYPE IN (\(placeholders(types.count)))\(nameFilter)
            ORDER BY OBJECT_NAME, OBJECT_TYPE
            """,
            parameters: [schema] + types + (name.map { [$0] } ?? [])
        )
    }

    public static func objectRow(_ row: [String?]) -> DamengObjectRow? {
        guard let name = row.catalogText(at: 0), let type = row.catalogText(at: 1) else { return nil }
        return DamengObjectRow(name: name, type: type, status: row.catalogText(at: 2))
    }

    public static func packageSource(schema: String, name: String) -> DamengCatalogQuery {
        DamengCatalogQuery(
            """
            SELECT NAME, TYPE, TEXT FROM SYS.ALL_SOURCE
            WHERE OWNER = ? AND NAME = ? AND TYPE IN ('PACKAGE', 'PACKAGE BODY')
            ORDER BY TYPE, LINE
            """,
            parameters: [schema, name]
        )
    }

    // The specification, then the body when there is one, each its own statement.
    public static func packageDefinition(_ rows: [[String?]]) -> String? {
        func part(_ type: String) -> String? {
            sourceText(rows.filter { $0.catalogText(at: 1)?.uppercased() == type }.map { [$0.catalogText(at: 2)] })
        }
        let parts = [part("PACKAGE"), part("PACKAGE BODY")].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: "\n\n")
    }

    // MARK: - Synonyms

    public static func synonyms(schema: String, name: String? = nil) -> DamengCatalogQuery {
        let nameFilter = name == nil ? "" : " AND SYNONYM_NAME = ?"
        return DamengCatalogQuery(
            """
            SELECT SYNONYM_NAME, OWNER, TABLE_OWNER, TABLE_NAME, DB_LINK FROM SYS.ALL_SYNONYMS
            WHERE OWNER = ?\(nameFilter)
            ORDER BY SYNONYM_NAME
            """,
            parameters: [schema] + (name.map { [$0] } ?? [])
        )
    }

    public static func synonymRow(_ row: [String?]) -> DamengSynonymRow? {
        guard let name = row.catalogText(at: 0), let target = row.catalogText(at: 3) else { return nil }
        return DamengSynonymRow(
            name: name,
            schema: row.catalogText(at: 1),
            targetSchema: row.catalogText(at: 2),
            targetName: target,
            dbLink: nonEmpty(row.catalogText(at: 4))
        )
    }

    public static func synonymDefinition(_ synonym: DamengSynonymRow, quote: (String) -> String) -> String {
        let name = qualified(synonym.schema, synonym.name, quote: quote)
        var target = qualified(synonym.targetSchema, synonym.targetName, quote: quote)
        if let link = synonym.dbLink {
            target += "@\(quote(link))"
        }
        return "CREATE OR REPLACE SYNONYM \(name) FOR \(target)"
    }

    // MARK: - Triggers

    // ALL_TRIGGERS also lists the REF_CON_TRIG<id> triggers DM generates for a foreign key's actions; ALL_OBJECTS
    // leaves out every generated object, so a trigger has to be there too.
    private static let userTriggerFilter = """
        EXISTS (
            SELECT 1 FROM SYS.ALL_OBJECTS o
            WHERE o.OWNER = t.OWNER AND o.OBJECT_NAME = t.TRIGGER_NAME AND o.OBJECT_TYPE = 'TRIGGER'
          )
        """

    // DM 8.1's own shape (measured): TRIGGERING_TYPE such as 'BEFORE ROW' or 'AFTER EVENT', STATUS Y or N, and
    // TRIGGER_BODY holding the whole CREATE.
    // A table's pane names a trigger by the table's schema when it edits or drops one, so a trigger another schema owns
    // on the table lists under its owner only.
    private static let tableTriggerScope = "t.TABLE_OWNER = ? AND t.TABLE_NAME = ? AND t.OWNER = t.TABLE_OWNER"

    public static func triggers(schema: String, table: String?) -> DamengCatalogQuery {
        let scope = table == nil ? "t.OWNER = ?" : tableTriggerScope
        return DamengCatalogQuery(
            """
            SELECT t.TRIGGER_NAME, t.OWNER, t.TABLE_NAME, t.TRIGGERING_TYPE, t.TRIGGERING_EVENT, t.STATUS,
                   t.TRIGGER_BODY
            FROM SYS.ALL_TRIGGERS t
            WHERE \(scope)
              AND \(userTriggerFilter)
            ORDER BY t.TABLE_NAME, t.TRIGGER_NAME
            """,
            parameters: scoped(schema, table)
        )
    }

    // A build with Oracle's columns: TRIGGER_TYPE, STATUS ENABLED or DISABLED, and a body that may lack its header.
    public static func oracleShapeTriggers(schema: String, table: String?) -> DamengCatalogQuery {
        let scope = table == nil ? "t.OWNER = ?" : tableTriggerScope
        return DamengCatalogQuery(
            """
            SELECT t.TRIGGER_NAME, t.OWNER, t.TABLE_NAME, t.TRIGGER_TYPE, t.TRIGGERING_EVENT, t.STATUS,
                   t.TRIGGER_BODY, t.DESCRIPTION
            FROM SYS.ALL_TRIGGERS t
            WHERE \(scope)
              AND \(userTriggerFilter)
            ORDER BY t.TABLE_NAME, t.TRIGGER_NAME
            """,
            parameters: scoped(schema, table)
        )
    }

    // DM answers a column the build does not have with -2111, or -2207 when the column is read through an alias.
    public static func isMissingColumn(serverCode: Int32) -> Bool {
        serverCode == -2_111 || serverCode == -2_207
    }

    public static func triggerRow(_ row: [String?]) -> DamengTriggerRow? {
        guard let name = row.catalogText(at: 0) else { return nil }
        let type = (row.catalogText(at: 3) ?? "").uppercased()
        let body = row.catalogText(at: 6)?.trimmingCharacters(in: .whitespacesAndNewlines)
        return DamengTriggerRow(
            name: name,
            schema: row.catalogText(at: 1),
            table: row.catalogText(at: 2),
            timing: timing(fromTriggerType: type),
            orientation: orientation(fromTriggerType: type),
            event: row.catalogText(at: 4) ?? "",
            isEnabled: isEnabled(status: row.catalogText(at: 5)),
            definition: triggerDefinition(body: body, description: row.catalogText(at: 7))
        )
    }

    public static func timing(fromTriggerType type: String) -> String {
        let upper = type.uppercased()
        if upper.hasPrefix("INSTEAD OF") { return "INSTEAD OF" }
        if upper.hasPrefix("BEFORE") { return "BEFORE" }
        if upper.hasPrefix("AFTER") { return "AFTER" }
        return upper.split(separator: " ").first.map(String.init) ?? ""
    }

    public static func orientation(fromTriggerType type: String) -> String? {
        let words = Set(type.uppercased().split(separator: " ").map(String.init))
        if words.contains("ROW") { return "ROW" }
        if words.contains("STMT") || words.contains("STATEMENT") { return "STATEMENT" }
        return nil
    }

    public static func isEnabled(status: String?) -> Bool? {
        switch status?.uppercased() {
        case "Y"?, "ENABLED"?: return true
        case "N"?, "DISABLED"?: return false
        default: return nil
        }
    }

    private static let triggerBodyStarts: Set<String> = ["BEGIN", "DECLARE"]

    // DM keeps the CREATE as typed whatever ALTER TRIGGER … ENABLE or DISABLE did since, so a script rebuilt from it
    // would restore the status the trigger was created with. DM8 takes DISABLE right before the body, after any WHEN
    // clause (measured). Nil when the trigger is disabled and its text has no body to put DISABLE before, or when the
    // session's BACKSLASH_ESCAPE is unknown and a quote in the text puts the body in different places under each mode.
    public static func triggerWithStatus(_ ddl: String, enabled: Bool, backslashEscapes: Bool?) -> String? {
        guard let backslashEscapes else {
            let literal = triggerWithStatus(ddl, enabled: enabled, backslashEscapes: false)
            return literal == triggerWithStatus(ddl, enabled: enabled, backslashEscapes: true) ? literal : nil
        }
        let text = ddl as NSString
        let grammar = DamengGrammar.execution(backslashEscapes: backslashEscapes)
        var index = 0
        var depth = 0
        var seenTrigger = false
        var previous: (word: String, range: NSRange)?
        while index < text.length {
            if let span = SQLNonCodeSpan.span(at: index, in: text, grammar: grammar) {
                index = max(span.end, index + 1)
                if !span.kind.isComment { previous = nil }
                continue
            }
            let unit = text.character(at: index)
            if unit == UInt16(UnicodeScalar("(").value) { depth += 1 }
            if unit == UInt16(UnicodeScalar(")").value) { depth = max(0, depth - 1) }
            guard let scalar = UnicodeScalar(unit), CharacterSet.letters.contains(scalar) else {
                index += 1
                continue
            }
            var end = index
            while end < text.length, let next = UnicodeScalar(text.character(at: end)),
                  CharacterSet.alphanumerics.contains(next) || next == "_" || next == "$" || next == "#" {
                end += 1
            }
            let range = NSRange(location: index, length: end - index)
            let word = text.substring(with: range).uppercased()
            index = end
            if word == "TRIGGER" { seenTrigger = true }
            guard seenTrigger, depth == 0, triggerBodyStarts.contains(word) else {
                previous = (word, range)
                continue
            }
            if enabled {
                guard let previous, previous.word == "DISABLE" else { return ddl }
                var end = NSMaxRange(previous.range)
                while end < range.location, let next = UnicodeScalar(text.character(at: end)),
                      CharacterSet.whitespacesAndNewlines.contains(next) {
                    end += 1
                }
                let marker = NSRange(location: previous.range.location, length: end - previous.range.location)
                return text.replacingCharacters(in: marker, with: "")
            }
            if previous?.word == "DISABLE" { return ddl }
            if let previous, previous.word == "ENABLE" {
                return text.replacingCharacters(in: previous.range, with: "DISABLE")
            }
            return text.replacingCharacters(in: NSRange(location: range.location, length: 0), with: "DISABLE ")
        }
        return enabled ? ddl : nil
    }

    static func triggerDefinition(body: String?, description: String?) -> String? {
        guard let body, !body.isEmpty else { return nil }
        if body.trimmingCharacters(in: .whitespacesAndNewlines).uppercased().hasPrefix("CREATE") {
            return replacingCreate(body)
        }
        guard let header = description?.trimmingCharacters(in: .whitespacesAndNewlines), !header.isEmpty else {
            return nil
        }
        return "CREATE OR REPLACE TRIGGER \(header)\n\(body)"
    }

    // MARK: - Sequences

    public static func sequences(schema: String, name: String? = nil) -> DamengCatalogQuery {
        let nameFilter = name == nil ? "" : " AND SEQUENCE_NAME = ?"
        return DamengCatalogQuery(
            """
            SELECT SEQUENCE_NAME, SEQUENCE_OWNER, MIN_VALUE, MAX_VALUE, INCREMENT_BY, CYCLE_FLAG, ORDER_FLAG,
                   CACHE_SIZE, LAST_NUMBER
            FROM SYS.ALL_SEQUENCES
            WHERE SEQUENCE_OWNER = ?\(nameFilter)
            ORDER BY SEQUENCE_NAME
            """,
            parameters: [schema] + (name.map { [$0] } ?? [])
        )
    }

    public static func sequenceRow(_ row: [String?]) -> DamengSequenceRow? {
        guard let name = row.catalogText(at: 0) else { return nil }
        return DamengSequenceRow(
            name: name,
            schema: row.catalogText(at: 1),
            minValue: row.catalogText(at: 2),
            maxValue: row.catalogText(at: 3),
            increment: row.catalogText(at: 4),
            cycles: row.catalogText(at: 5)?.uppercased() == "Y",
            isOrdered: row.catalogText(at: 6)?.uppercased() == "Y",
            cacheSize: row.catalogText(at: 7),
            lastNumber: row.catalogText(at: 8)
        )
    }

    // GET_DDL('SEQUENCE') writes the original START WITH, which a restore would hand out again; LAST_NUMBER is past
    // every value already given. CACHE_SIZE 0 is NOCACHE. Only numbers reach the text.
    public static func sequenceDDL(_ sequence: DamengSequenceRow, quote: (String) -> String) -> String {
        var lines = ["CREATE SEQUENCE \(qualified(sequence.schema, sequence.name, quote: quote))"]
        if let increment = integerText(sequence.increment) { lines.append("    INCREMENT BY \(increment)") }
        if let start = integerText(sequence.lastNumber) { lines.append("    START WITH \(start)") }
        if let maxValue = integerText(sequence.maxValue) { lines.append("    MAXVALUE \(maxValue)") }
        if let minValue = integerText(sequence.minValue) { lines.append("    MINVALUE \(minValue)") }
        lines.append(sequence.cycles ? "    CYCLE" : "    NOCYCLE")
        if let cache = integerText(sequence.cacheSize), cache != "0" {
            lines.append("    CACHE \(cache)")
        } else {
            lines.append("    NOCACHE")
        }
        lines.append(sequence.isOrdered ? "    ORDER" : "    NOORDER")
        return lines.joined(separator: "\n")
    }

    // MARK: - Partitions

    public static func partitions(schema: String, table: String) -> DamengCatalogQuery {
        DamengCatalogQuery(
            """
            SELECT p.PARTITION_NAME, p.PARTITION_POSITION, p.NUM_ROWS, p.HIGH_VALUE, pt.PARTITIONING_TYPE,
                   pt.SUBPARTITIONING_TYPE
            FROM SYS.ALL_TAB_PARTITIONS p
            LEFT JOIN SYS.ALL_PART_TABLES pt ON pt.OWNER = p.TABLE_OWNER AND pt.TABLE_NAME = p.TABLE_NAME
            WHERE p.TABLE_OWNER = ? AND p.TABLE_NAME = ?
            ORDER BY p.PARTITION_POSITION
            """,
            parameters: [schema, table]
        )
    }

    public static func partitionRow(_ row: [String?]) -> DamengPartitionRow? {
        guard let name = row.catalogText(at: 0) else { return nil }
        return DamengPartitionRow(
            name: name,
            position: row.catalogText(at: 1).flatMap { Int($0) },
            rowCount: row.catalogText(at: 2).flatMap { Int($0) },
            bound: partitionBound(highValue: row.catalogText(at: 3), partitioning: row.catalogText(at: 4)),
            isComposite: (row.catalogText(at: 5)?.uppercased()).map { $0 != "NONE" } ?? false
        )
    }

    // Spelled as GET_DDL writes the partition: a HASH partition has no bound.
    public static func partitionBound(highValue: String?, partitioning: String?) -> String? {
        guard let value = highValue?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty else {
            return nil
        }
        switch partitioning?.uppercased() {
        case "RANGE"?: return "VALUES LESS THAN (\(value))"
        case "LIST"?: return "VALUES (\(value))"
        default: return nil
        }
    }

    // ALL_TAB_SUBPARTITIONS has no schema column: its TABLE_OWNER is the user owning the schema, so a same-named
    // table in another schema of that user lists its subpartitions here too (measured). The schema behind each row is
    // in SYSOBJECTS, which only a DBA can read, so such a table lists none rather than another table's.
    public static func subpartitions(schema: String, table: String) -> DamengCatalogQuery {
        DamengCatalogQuery(
            """
            SELECT s.PARTITION_NAME, s.SUBPARTITION_NAME, s.SUBPARTITION_POSITION
            FROM SYS.ALL_TAB_SUBPARTITIONS s
            WHERE s.TABLE_NAME = ?
              AND s.TABLE_OWNER IN (SELECT o.OWNER FROM SYS.ALL_OBJECTS o WHERE o.OBJECT_TYPE = 'SCH' AND o.OBJECT_NAME = ?)
              AND NOT EXISTS (
                SELECT 1 FROM SYS.ALL_OBJECTS t
                JOIN SYS.ALL_OBJECTS h ON h.OBJECT_TYPE = 'SCH' AND h.OBJECT_NAME = t.OWNER
                WHERE t.OBJECT_TYPE = 'TABLE' AND t.OBJECT_NAME = s.TABLE_NAME AND h.OWNER = s.TABLE_OWNER AND t.OWNER <> ?
              )
            ORDER BY s.PARTITION_NAME, s.SUBPARTITION_POSITION
            """,
            parameters: [table, schema, schema]
        )
    }

    public static func subpartitionRow(_ row: [String?]) -> DamengSubpartitionRow? {
        guard let parent = row.catalogText(at: 0), let name = row.catalogText(at: 1) else { return nil }
        return DamengSubpartitionRow(parent: parent, name: name, position: row.catalogText(at: 2).flatMap { Int($0) })
    }

    // MARK: - Table metadata

    public static func tableMetadata(schema: String, table: String?) -> DamengCatalogQuery {
        let tableFilter = table == nil ? "" : " AND t.TABLE_NAME = ?"
        return DamengCatalogQuery(
            """
            SELECT t.TABLE_NAME, t.NUM_ROWS, t.AVG_ROW_LEN, c.COMMENTS
            FROM SYS.ALL_TABLES t
            LEFT JOIN SYS.ALL_TAB_COMMENTS c
              ON c.OWNER = t.OWNER AND c.TABLE_NAME = t.TABLE_NAME AND c.TABLE_TYPE = 'TABLE'
            WHERE t.OWNER = ?\(tableFilter)
            ORDER BY t.TABLE_NAME
            """,
            parameters: scoped(schema, table)
        )
    }

    // TABLE_USED_SPACE counts the pages allocated to the table and its indexes, its CLUSTER index holding the rows;
    // INDEX_USED_SPACE counts one index's. TABLE_ROWCOUNT is exact and reads no rows (400,000 rows in 1.5 ms). Left
    // to a WHERE, INDEX_USED_SPACE still reached an index it refuses (-6803), so the CASE keeps it off those.
    public static func tableSizes(schema: String, table: String?) -> DamengCatalogQuery {
        let tableFilter = table == nil ? "" : " AND t.TABLE_NAME = ?"
        return DamengCatalogQuery(
            """
            SELECT t.TABLE_NAME,
                   TABLE_ROWCOUNT(t.OWNER, t.TABLE_NAME),
                   TABLE_USED_SPACE(t.OWNER, t.TABLE_NAME) * SF_GET_PAGE_SIZE(),
                   (SELECT SUM(CASE WHEN i.INDEX_TYPE IN ('CLUSTER', 'VIRTUAL') THEN 0
                                    ELSE INDEX_USED_SPACE(i.OWNER, i.INDEX_NAME) END)
                    FROM SYS.ALL_INDEXES i
                    WHERE i.OWNER = t.OWNER AND i.TABLE_NAME = t.TABLE_NAME) * SF_GET_PAGE_SIZE()
            FROM SYS.ALL_TABLES t
            WHERE t.OWNER = ?\(tableFilter) AND t.TEMPORARY = 'N'
            """,
            parameters: scoped(schema, table)
        )
    }

    public static func tableSizeRow(_ row: [String?]) -> DamengTableSizeRow? {
        guard let table = row.catalogText(at: 0) else { return nil }
        return DamengTableSizeRow(
            table: table,
            rowCount: row.catalogText(at: 1).flatMap { Int64($0) },
            totalBytes: row.catalogText(at: 2).flatMap { Int64($0) },
            indexBytes: row.catalogText(at: 3).flatMap { Int64($0) } ?? 0
        )
    }

    public static func exactRowCount(schema: String, table: String) -> DamengCatalogQuery {
        DamengCatalogQuery("SELECT TABLE_ROWCOUNT(?, ?)", parameters: [schema, table])
    }

    // The SQL a listing tab runs and shows, so it carries the schema as text. `escapedSchema` is already escaped.
    public static func allTablesListing(escapedSchema: String) -> String {
        """
        SELECT t.OWNER AS SCHEMA_NAME,
               t.TABLE_NAME AS NAME,
               CASE WHEN t.PARTITIONED = 'YES' THEN 'PARTITIONED TABLE' ELSE 'TABLE' END AS KIND,
               TABLE_ROWCOUNT(t.OWNER, t.TABLE_NAME) AS ROW_COUNT,
               TABLE_USED_SPACE(t.OWNER, t.TABLE_NAME) * SF_GET_PAGE_SIZE() AS TOTAL_BYTES,
               c.COMMENTS
        FROM SYS.ALL_TABLES t
        LEFT JOIN SYS.ALL_TAB_COMMENTS c
          ON c.OWNER = t.OWNER AND c.TABLE_NAME = t.TABLE_NAME AND c.TABLE_TYPE = 'TABLE'
        WHERE t.OWNER = '\(escapedSchema)' AND t.TEMPORARY = 'N'
        ORDER BY t.TABLE_NAME
        """
    }

    // MARK: - Helpers

    public static func nonEmpty(_ value: String?) -> String? {
        guard let value = value?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty else { return nil }
        return value
    }

    public static func qualified(_ schema: String?, _ name: String, quote: (String) -> String) -> String {
        guard let schema, !schema.isEmpty else { return quote(name) }
        return "\(quote(schema)).\(quote(name))"
    }

    static func placeholders(_ count: Int) -> String {
        Array(repeating: "?", count: max(count, 1)).joined(separator: ", ")
    }

    private static func scoped(_ schema: String, _ table: String?) -> [String] {
        [schema] + (table.map { [$0] } ?? [])
    }

    private static func integer(_ text: String?) -> Int? {
        text.flatMap { Int($0.trimmingCharacters(in: .whitespaces)) }
    }

    private static func integerText(_ text: String?) -> String? {
        guard let value = text?.trimmingCharacters(in: .whitespaces), Int64(value) != nil else { return nil }
        return value
    }
}
