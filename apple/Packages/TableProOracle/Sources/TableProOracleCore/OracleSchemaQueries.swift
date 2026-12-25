import Foundation

public struct OracleTableRow: Sendable, Equatable {
    public let name: String
    public let isView: Bool
    // Apart from the count: an interval-partitioned table is partitioned and reports no usable count.
    public let isPartitioned: Bool
    public let partitionCount: Int?
    // Nil from a one-schema listing, which does not project the owner.
    public let schema: String?
    public let comment: String?

    public init(
        name: String,
        isView: Bool,
        isPartitioned: Bool = false,
        partitionCount: Int? = nil,
        schema: String? = nil,
        comment: String? = nil
    ) {
        self.name = name
        self.isView = isView
        self.isPartitioned = isPartitioned
        self.partitionCount = partitionCount
        self.schema = schema
        self.comment = comment
    }
}

public struct OraclePartitionRow: Sendable, Equatable {
    public let name: String
    public let position: Int?
    public let rowCount: Int?
    public let isSubpartitioned: Bool
}

public struct OracleColumnRow: Sendable, Equatable {
    public let name: String
    public let typeSpelling: OracleColumnTypeSpelling
    public let isNullable: Bool
    public let isPrimaryKey: Bool
    /// The exact SQL that follows `DEFAULT`, or nil when the column has no default. ``OracleColumnDefault`` decides it.
    public let defaultValue: String?
    public let identityGeneration: OracleIdentityGeneration?
    public let isVirtual: Bool
    /// The expression of a virtual column, nil for every other column. ``OracleColumnDefault`` decides it.
    public let generationExpression: String?
    public let comment: String?

    public init(
        name: String,
        typeSpelling: OracleColumnTypeSpelling,
        isNullable: Bool,
        isPrimaryKey: Bool,
        defaultValue: String?,
        identityGeneration: OracleIdentityGeneration? = nil,
        isVirtual: Bool = false,
        generationExpression: String? = nil,
        comment: String? = nil
    ) {
        self.name = name
        self.typeSpelling = typeSpelling
        self.isNullable = isNullable
        self.isPrimaryKey = isPrimaryKey
        self.defaultValue = defaultValue
        self.identityGeneration = identityGeneration
        self.isVirtual = isVirtual
        self.generationExpression = generationExpression
        self.comment = comment
    }

    /// Without `CHAR_LENGTH` and `CHAR_USED`, a character type is spelled from its byte length as a `BYTE` column.
    public init(
        name: String,
        dataType: String,
        dataLength: String?,
        precision: String?,
        scale: String?,
        isNullable: Bool,
        isPrimaryKey: Bool,
        defaultValue: String?,
        identityGeneration: OracleIdentityGeneration? = nil,
        isVirtual: Bool = false,
        generationExpression: String? = nil
    ) {
        self.init(
            name: name,
            typeSpelling: OracleColumnTypeSpelling(
                dataType: dataType,
                dataLength: dataLength.flatMap(OracleSchemaQueries.integer),
                precision: precision.flatMap(OracleSchemaQueries.integer),
                scale: scale.flatMap(OracleSchemaQueries.integer)
            ),
            isNullable: isNullable,
            isPrimaryKey: isPrimaryKey,
            defaultValue: defaultValue,
            identityGeneration: identityGeneration,
            isVirtual: isVirtual,
            generationExpression: generationExpression
        )
    }

    /// `DATA_TYPE` as the dictionary reports it.
    public var dataType: String {
        typeSpelling.dataType
    }

    /// `DATA_LENGTH`, in bytes for every type.
    public var dataLength: String? {
        typeSpelling.dataLength.map(String.init)
    }

    public var precision: String? {
        typeSpelling.precision.map(String.init)
    }

    public var scale: String? {
        typeSpelling.scale.map(String.init)
    }

    /// The declared type, the spelling `CREATE TABLE` takes back.
    public var displayType: String {
        typeSpelling.declaration
    }

    /// See ``OracleColumnTypeSpelling/classificationTypeName``.
    public var classificationTypeName: String? {
        typeSpelling.classificationTypeName
    }

    /// The declared length of a `VARCHAR2`, `CHAR`, `NVARCHAR2` or `NCHAR` column, nil for every other type.
    public var charLength: Int? {
        typeSpelling.characterLength
    }
}

/// How an identity column takes its value, as `ALL_TAB_IDENTITY_COLS.GENERATION_TYPE` spells it. `ALWAYS` refuses any
/// value a statement supplies (ORA-32795 on insert, ORA-32796 on update); `BY DEFAULT` takes one.
public enum OracleIdentityGeneration: String, Sendable, Equatable {
    case always = "ALWAYS"
    case byDefault = "BY DEFAULT"
}

public struct OracleIndexRow: Sendable, Equatable {
    public let name: String
    public let isUnique: Bool
    public let columnName: String
    public let isPrimary: Bool
}

public struct OracleForeignKeyRow: Sendable, Equatable {
    public let constraintName: String
    public let columnName: String
    public let referencedTable: String
    public let referencedColumn: String
    public let referencedSchema: String?
    public let deleteRule: String
}

public enum OracleSchemaQueries {
    public static let ping = "SELECT 1 FROM \(OracleDictionary.dual)"
    public static let currentSchema = "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM \(OracleDictionary.dual)"
    public static let serverVersion = "SELECT BANNER FROM \(OracleDictionary.versionView) WHERE ROWNUM = 1"
    public static let users = "SELECT USERNAME FROM \(OracleDictionary.allUsers) ORDER BY USERNAME"
    public static let commitTransaction = "COMMIT"
    public static let rollbackTransaction = "ROLLBACK"

    // By code unit: a grapheme match skips a quote followed by a combining mark.
    public static func escapeLiteral(_ value: String) -> String {
        value.replacingOccurrences(of: "'", with: "''", options: .literal)
    }

    public static func quoteIdentifier(_ name: String) -> String {
        "\"\(name.replacingOccurrences(of: "\"", with: "\"\"", options: .literal))\""
    }

    public static func setCurrentSchema(_ schema: String) -> String {
        "ALTER SESSION SET CURRENT_SCHEMA = \(quoteIdentifier(schema))"
    }

    // The count comes from `partitionCounts(owners:)`: joining `ALL_PART_TABLES` here made every hard
    // parse of a 100-schema listing cost 0.5 to 2.4 s of server CPU, against 0.1 to 0.3 s without it.
    // Being partitioned is projected apart from the count, since an interval-partitioned table has
    // partitions and no count to state.
    public static func tables(schema: String) -> String {
        tableListing(ownerMatch: "= '\(escapeLiteral(schema))'", projectsOwner: false)
    }

    // ORA-01795: an IN list holds at most 1,000 expressions.
    public static let maxOwnersPerTableListing = 1_000

    // Names the owners so the read skips SYS and the other Oracle-maintained schemas the host drops.
    public static func tables(inSchemas schemas: [String]) -> [String] {
        stride(from: 0, to: schemas.count, by: maxOwnersPerTableListing).map { start in
            let chunk = schemas[start..<min(start + maxOwnersPerTableListing, schemas.count)]
            let owners = chunk.map { "'\(escapeLiteral($0))'" }.joined(separator: ", ")
            return tableListing(ownerMatch: "IN (\(owners))", projectsOwner: true)
        }
    }

    // One comment join over both kinds, on the projected owner: for a non-DBA reader on 23ai it added about 30% to
    // the listing's buffer gets, where a join per branch added 65 to 90% and a literal owner 100%.
    // A one-schema listing answers a NULL owner so its comment stays in the column a schema-set row has it.
    private static func tableListing(ownerMatch: String, projectsOwner: Bool) -> String {
        """
        SELECT x.table_name, x.table_type, x.is_partitioned, x.partition_count, \(projectsOwner ? "x.owner" : "NULL AS owner"), c.comments
        FROM (
            SELECT t.table_name, 'BASE TABLE' AS table_type,
                   CASE WHEN t.partitioned = 'YES' THEN 'Y' ELSE 'N' END AS is_partitioned,
                   NULL AS partition_count,
                   t.owner
            FROM \(OracleDictionary.allTables) t
            WHERE t.owner \(ownerMatch)
            UNION ALL
            SELECT view_name, 'VIEW', 'N', NULL, owner FROM \(OracleDictionary.allViews) WHERE owner \(ownerMatch)
        ) x
        LEFT JOIN \(OracleDictionary.allTabComments) c
          ON c.owner = x.owner AND c.table_name = x.table_name
         AND c.table_type = CASE x.table_type WHEN 'VIEW' THEN 'VIEW' ELSE 'TABLE' END
        ORDER BY \(projectsOwner ? "5, 1" : "1")
        """
    }

    // An interval-partitioned table's count is a placeholder for the range the server extends on demand, so it
    // reports none.
    public static func partitionCounts(owners: [String]) -> [String] {
        stride(from: 0, to: owners.count, by: maxOwnersPerTableListing).map { start in
            let chunk = owners[start..<min(start + maxOwnersPerTableListing, owners.count)]
            let list = chunk.map { "'\(escapeLiteral($0))'" }.joined(separator: ", ")
            return """
                SELECT owner, table_name, CASE WHEN interval IS NULL THEN partition_count END AS partition_count
                FROM \(OracleDictionary.allPartTables)
                WHERE owner IN (\(list))
                """
        }
    }

    // A one-schema listing does not project the owner, so its rows count as `defaultOwner`'s.
    public static func ownersWithPartitionedTables(in rows: [OracleTableRow], defaultOwner: String?) -> [String] {
        let owners = rows.lazy.filter(\.isPartitioned).compactMap { $0.schema ?? defaultOwner }
        return Array(Set(owners)).sorted()
    }

    public static func applyingPartitionCounts(
        _ countRows: [[OracleRawCell]],
        to rows: [OracleTableRow],
        defaultOwner: String?
    ) -> [OracleTableRow] {
        var counts: [String: [String: Int]] = [:]
        for row in countRows {
            guard let owner = row[safe: 0]?.stringValue,
                  let table = row[safe: 1]?.stringValue,
                  let count = row[safe: 2]?.stringValue.flatMap(Int.init) else { continue }
            counts[owner, default: [:]][table] = count
        }
        return rows.map { row in
            guard row.isPartitioned,
                  let owner = row.schema ?? defaultOwner,
                  let count = counts[owner]?[row.name] else { return row }
            return OracleTableRow(
                name: row.name,
                isView: row.isView,
                isPartitioned: true,
                partitionCount: count,
                schema: row.schema,
                comment: row.comment
            )
        }
    }

    // `HIGH_VALUE` is left out: a partition states its position, and `PluginPartitionInfo` has no field for a bound.
    public static func partitions(schema: String, table: String) -> String {
        """
        SELECT p.partition_name, p.partition_position, p.num_rows, p.subpartition_count
        FROM \(OracleDictionary.allTabPartitions) p
        WHERE p.table_owner = '\(escapeLiteral(schema))'
          AND p.table_name = '\(escapeLiteral(table))'
        ORDER BY p.partition_position
        """
    }

    /// Every subpartition of one table, in one statement. `ALL_TAB_SUBPARTITIONS` carries the
    /// parent `PARTITION_NAME`, so the rows group in memory: asking per partition instead would be
    /// one round trip per partition, and one timeout among hundreds discards the whole answer.
    public static func subpartitions(schema: String, table: String) -> String {
        """
        SELECT s.partition_name, s.subpartition_name, s.subpartition_position, s.num_rows
        FROM \(OracleDictionary.allTabSubpartitions) s
        WHERE s.table_owner = '\(escapeLiteral(schema))'
          AND s.table_name = '\(escapeLiteral(table))'
        ORDER BY s.partition_name, s.subpartition_position
        """
    }

    /// One table's columns, each with what ``parseColumnRow(_:)`` needs to decide its default.
    ///
    /// The rows come from `ALL_TAB_COLS` because `VIRTUAL_COLUMN` is only there, filtered to exactly the rows
    /// `ALL_TAB_COLUMNS` returns: from 12.1 that view is `ALL_TAB_COLS` where `USER_GENERATED = 'YES'` (read from
    /// the view's own text on 23ai), which keeps invisible columns and drops the hidden ones Oracle adds for a
    /// function-based index or an unused column; on 11g it is the rows that are not hidden, and 11g has no
    /// invisible columns.
    ///
    /// `DATA_DEFAULT` is a LONG, which OracleNIO decodes (measured on 23ai). `DATA_DEFAULT_VC` is a VARCHAR2 that may
    /// truncate the value, and neither 11g nor 21c has it.
    public static func columns(schema: String, table: String, release: OracleServerRelease) -> String {
        let owner = escapeLiteral(schema)
        let tableName = escapeLiteral(table)
        return """
            SELECT
                \(columnProjection(release: release))
            FROM \(OracleDictionary.allTabCols) c
            LEFT JOIN (
                SELECT acc.COLUMN_NAME
                FROM \(OracleDictionary.allConsColumns) acc
                JOIN \(OracleDictionary.allConstraints) ac ON acc.CONSTRAINT_NAME = ac.CONSTRAINT_NAME
                    AND acc.OWNER = ac.OWNER
                WHERE ac.CONSTRAINT_TYPE = 'P'
                    AND ac.OWNER = '\(owner)'
                    AND ac.TABLE_NAME = '\(tableName)'
            ) cc ON c.COLUMN_NAME = cc.COLUMN_NAME
            LEFT JOIN \(OracleDictionary.allColComments) cm ON cm.OWNER = c.OWNER AND cm.TABLE_NAME = c.TABLE_NAME
                AND cm.COLUMN_NAME = c.COLUMN_NAME
            WHERE c.OWNER = '\(owner)'
              AND c.TABLE_NAME = '\(tableName)'
              AND \(tableColumnFilter(release: release))
            ORDER BY c.COLUMN_ID
            """
    }

    /// The columns ``parseColumnRow(_:)`` reads, in its order. A column the release does not have is a literal in its
    /// place (`'NO'` for a flag, `NULL` otherwise), because naming a missing dictionary column fails the whole statement
    /// and the parser reads by position.
    ///
    /// `CHAR_LENGTH`, `CHAR_USED`, `DATA_TYPE_OWNER` and `DATA_TYPE_MOD` are on 11.2 and later; `OWNER` is the table's,
    /// which decides whether a type of the same schema needs its owner spelled.
    private static func columnProjection(release: OracleServerRelease) -> String {
        let identity = release.hasIdentityColumns ? "c.IDENTITY_COLUMN" : "'NO'"
        let onNull = release.hasIdentityColumns ? "c.DEFAULT_ON_NULL" : "'NO'"
        let onNullForUpdate = release.hasDefaultOnNullForUpdate ? "c.DEFAULT_ON_NULL_UPD" : "'NO'"
        let generation = release.hasIdentityColumns ? """
            (SELECT i.GENERATION_TYPE FROM \(OracleDictionary.allTabIdentityCols) i
                    WHERE i.OWNER = c.OWNER AND i.TABLE_NAME = c.TABLE_NAME AND i.COLUMN_NAME = c.COLUMN_NAME)
            """ : "NULL"
        let vectorInfo = release.hasVectorInfo ? "c.VECTOR_INFO" : "NULL"
        return """
            c.COLUMN_NAME,
                c.DATA_TYPE,
                c.DATA_LENGTH,
                c.DATA_PRECISION,
                c.DATA_SCALE,
                c.NULLABLE,
                CASE WHEN cc.COLUMN_NAME IS NOT NULL THEN 'Y' ELSE 'N' END AS IS_PK,
                c.DATA_DEFAULT,
                c.VIRTUAL_COLUMN,
                \(identity) AS IDENTITY_COLUMN,
                \(onNull) AS DEFAULT_ON_NULL,
                \(onNullForUpdate) AS DEFAULT_ON_NULL_UPD,
                \(generation) AS GENERATION_TYPE,
                c.CHAR_LENGTH,
                c.CHAR_USED,
                c.DATA_TYPE_OWNER,
                c.DATA_TYPE_MOD,
                \(vectorInfo) AS VECTOR_INFO,
                c.OWNER,
                cm.COMMENTS
            """
    }

    private static func tableColumnFilter(release: OracleServerRelease) -> String {
        release.hasIdentityColumns ? "c.USER_GENERATED = 'YES'" : "c.HIDDEN_COLUMN = 'NO'"
    }

    public static func indexes(schema: String, table: String) -> String {
        let owner = escapeLiteral(schema)
        let tableName = escapeLiteral(table)
        return """
            SELECT i.INDEX_NAME, i.UNIQUENESS, ic.COLUMN_NAME,
                   CASE WHEN c.CONSTRAINT_TYPE = 'P' THEN 'Y' ELSE 'N' END AS IS_PK
            FROM \(OracleDictionary.allIndexes) i
            JOIN \(OracleDictionary.allIndColumns) ic ON i.INDEX_NAME = ic.INDEX_NAME AND i.OWNER = ic.INDEX_OWNER
            LEFT JOIN \(OracleDictionary.allConstraints) c ON i.INDEX_NAME = c.INDEX_NAME AND i.OWNER = c.OWNER
                AND c.CONSTRAINT_TYPE = 'P'
            WHERE i.TABLE_NAME = '\(tableName)'
              AND i.OWNER = '\(owner)'
            ORDER BY i.INDEX_NAME, ic.COLUMN_POSITION
            """
    }

    public static func foreignKeys(schema: String, table: String) -> String {
        let owner = escapeLiteral(schema)
        let tableName = escapeLiteral(table)
        return """
            SELECT
                ac.CONSTRAINT_NAME,
                acc.COLUMN_NAME,
                rc.TABLE_NAME AS REF_TABLE,
                rcc.COLUMN_NAME AS REF_COLUMN,
                ac.DELETE_RULE,
                rc.OWNER AS REF_SCHEMA
            FROM \(OracleDictionary.allConstraints) ac
            JOIN \(OracleDictionary.allConsColumns) acc ON ac.CONSTRAINT_NAME = acc.CONSTRAINT_NAME
                AND ac.OWNER = acc.OWNER
            JOIN \(OracleDictionary.allConstraints) rc ON ac.R_CONSTRAINT_NAME = rc.CONSTRAINT_NAME
                AND ac.R_OWNER = rc.OWNER
            JOIN \(OracleDictionary.allConsColumns) rcc ON rc.CONSTRAINT_NAME = rcc.CONSTRAINT_NAME
                AND rc.OWNER = rcc.OWNER AND acc.POSITION = rcc.POSITION
            WHERE ac.CONSTRAINT_TYPE = 'R'
              AND ac.TABLE_NAME = '\(tableName)'
              AND ac.OWNER = '\(owner)'
            ORDER BY ac.CONSTRAINT_NAME, acc.POSITION
            """
    }

    /// Every column of every table in a schema, for the bulk structure read, from the same rows and with the same
    /// columns as ``columns(schema:table:release:)``. Rows carry the table name first so the caller groups them.
    public static func allColumns(schema: String, release: OracleServerRelease) -> String {
        let owner = escapeLiteral(schema)
        return """
            SELECT
                c.TABLE_NAME,
                \(columnProjection(release: release))
            FROM \(OracleDictionary.allTabCols) c
            LEFT JOIN (
                SELECT acc.TABLE_NAME, acc.COLUMN_NAME
                FROM \(OracleDictionary.allConsColumns) acc
                JOIN \(OracleDictionary.allConstraints) ac ON acc.CONSTRAINT_NAME = ac.CONSTRAINT_NAME
                    AND acc.OWNER = ac.OWNER
                WHERE ac.CONSTRAINT_TYPE = 'P' AND ac.OWNER = '\(owner)'
            ) cc ON c.TABLE_NAME = cc.TABLE_NAME AND c.COLUMN_NAME = cc.COLUMN_NAME
            LEFT JOIN \(OracleDictionary.allColComments) cm ON cm.OWNER = c.OWNER AND cm.TABLE_NAME = c.TABLE_NAME
                AND cm.COLUMN_NAME = c.COLUMN_NAME
            WHERE c.OWNER = '\(owner)'
              AND \(tableColumnFilter(release: release))
            ORDER BY c.TABLE_NAME, c.COLUMN_ID
            """
    }

    /// Every foreign key of every table in a schema, for the bulk structure read. Rows carry the table name first so
    /// the caller groups them.
    public static func allForeignKeys(schema: String) -> String {
        let owner = escapeLiteral(schema)
        return """
            SELECT
                ac.TABLE_NAME,
                ac.CONSTRAINT_NAME,
                acc.COLUMN_NAME,
                rc.TABLE_NAME AS REF_TABLE,
                rcc.COLUMN_NAME AS REF_COLUMN,
                ac.DELETE_RULE,
                rc.OWNER AS REF_SCHEMA
            FROM \(OracleDictionary.allConstraints) ac
            JOIN \(OracleDictionary.allConsColumns) acc ON ac.CONSTRAINT_NAME = acc.CONSTRAINT_NAME
                AND ac.OWNER = acc.OWNER
            JOIN \(OracleDictionary.allConstraints) rc ON ac.R_CONSTRAINT_NAME = rc.CONSTRAINT_NAME
                AND ac.R_OWNER = rc.OWNER
            JOIN \(OracleDictionary.allConsColumns) rcc ON rc.CONSTRAINT_NAME = rcc.CONSTRAINT_NAME
                AND rc.OWNER = rcc.OWNER AND acc.POSITION = rcc.POSITION
            WHERE ac.CONSTRAINT_TYPE = 'R' AND ac.OWNER = '\(owner)'
            ORDER BY ac.TABLE_NAME, ac.CONSTRAINT_NAME, acc.POSITION
            """
    }

    /// The name and table count of every schema, for the databases list. The size is read separately with
    /// ``schemaSegmentSizes()`` because it needs a dictionary view a non-DBA cannot read, and joining it here would
    /// fail the whole statement for such a reader.
    public static let databaseSummaries = """
        SELECT u.USERNAME,
               NVL(t.table_count, 0) AS table_count
        FROM \(OracleDictionary.allUsers) u
        LEFT JOIN (
            SELECT OWNER, COUNT(*) AS table_count FROM \(OracleDictionary.allTables) GROUP BY OWNER
        ) t ON u.USERNAME = t.OWNER
        ORDER BY u.USERNAME
        """

    /// The total segment bytes of every schema. `DBA_SEGMENTS` needs `SELECT` on the DBA views, so the caller runs this
    /// best-effort and leaves the sizes blank when it is refused. `ALL_SEGMENTS` does not exist on Oracle (ORA-00942
    /// even as `SYSTEM`), so it is never used.
    public static let schemaSegmentSizes = """
        SELECT OWNER, SUM(BYTES) AS size_bytes FROM \(OracleDictionary.dbaSegments) GROUP BY OWNER
        """

    /// The table count of one schema.
    public static func databaseTableCount(schema: String) -> String {
        "SELECT COUNT(*) FROM \(OracleDictionary.allTables) WHERE OWNER = '\(escapeLiteral(schema))'"
    }

    /// The row count and comment of one table, without its size. The size is read separately with
    /// ``segmentSize(schema:table:ownedByCurrentSchema:)``.
    public static func tableMetadata(schema: String, table: String) -> String {
        """
        SELECT t.NUM_ROWS, tc.COMMENTS
        FROM \(OracleDictionary.allTables) t
        LEFT JOIN \(OracleDictionary.allTabComments) tc ON t.TABLE_NAME = tc.TABLE_NAME AND t.OWNER = tc.OWNER
        WHERE t.TABLE_NAME = '\(escapeLiteral(table))' AND t.OWNER = '\(escapeLiteral(schema))'
        """
    }

    /// The comment of one view, the fallback when ``tableMetadata(schema:table:)`` finds no base table.
    public static func viewComment(schema: String, view: String) -> String {
        """
        SELECT tc.COMMENTS
        FROM \(OracleDictionary.allTabComments) tc
        WHERE tc.TABLE_NAME = '\(escapeLiteral(view))' AND tc.OWNER = '\(escapeLiteral(schema))'
        """
    }

    /// The total segment bytes of one table or schema.
    ///
    /// A reader can always see its own schema's segments through `USER_SEGMENTS`, so the own-schema case avoids needing
    /// the DBA privilege `DBA_SEGMENTS` wants. `ALL_SEGMENTS` does not exist, so it is never used, and the caller runs
    /// this best-effort and leaves the size blank when a cross-schema read is refused.
    public static func segmentSize(schema: String, table: String?, ownedByCurrentSchema: Bool) -> String {
        let filter = table.map { "SEGMENT_NAME = '\(escapeLiteral($0))'" } ?? "1 = 1"
        if ownedByCurrentSchema {
            return "SELECT NVL(SUM(BYTES), 0) FROM \(OracleDictionary.userSegments) WHERE \(filter)"
        }
        let owner = escapeLiteral(schema)
        let scoped = table.map { "SEGMENT_NAME = '\(escapeLiteral($0))' AND " } ?? ""
        return "SELECT NVL(SUM(BYTES), 0) FROM \(OracleDictionary.dbaSegments) WHERE \(scoped)OWNER = '\(owner)'"
    }

    // The LONG `TEXT` holds the whole text on every release: `TEXT_VC` came with 12.1 and stops at 4,000 bytes.
    public static func viewDefinition(schema: String, view: String) -> String {
        """
        SELECT TEXT FROM \(OracleDictionary.allViews) \
        WHERE VIEW_NAME = '\(escapeLiteral(view))' AND OWNER = '\(escapeLiteral(schema))'
        """
    }

    /// The tables of one schema for the object tree's bulk metadata read.
    public static func allTablesMetadata(schema: String) -> String {
        """
        SELECT
            OWNER as schema_name,
            TABLE_NAME as name,
            'TABLE' as kind,
            NUM_ROWS as estimated_rows
        FROM \(OracleDictionary.allTables)
        WHERE OWNER = '\(escapeLiteral(schema))'
        ORDER BY TABLE_NAME
        """
    }

    public static func parseTableRow(_ row: [OracleRawCell]) -> OracleTableRow? {
        guard let name = row[safe: 0]?.stringValue else { return nil }
        return OracleTableRow(
            name: name,
            isView: row[safe: 1]?.stringValue == "VIEW",
            isPartitioned: row[safe: 2]?.stringValue == "Y",
            partitionCount: row[safe: 3]?.stringValue.flatMap(Int.init),
            schema: row[safe: 4]?.stringValue,
            comment: row[safe: 5]?.stringValue.flatMap { $0.isEmpty ? nil : $0 }
        )
    }

    public static func parsePartitionRow(_ row: [OracleRawCell]) -> OraclePartitionRow? {
        guard let name = row[safe: 0]?.stringValue else { return nil }
        return OraclePartitionRow(
            name: name,
            position: row[safe: 1]?.stringValue.flatMap(Int.init),
            rowCount: row[safe: 2]?.stringValue.flatMap(Int.init),
            isSubpartitioned: (row[safe: 3]?.stringValue.flatMap(Int.init) ?? 0) > 0
        )
    }

    /// The parent partition's name comes first, because the caller groups by it.
    public static func parseSubpartitionRow(_ row: [OracleRawCell]) -> (parent: String, row: OraclePartitionRow)? {
        guard let parent = row[safe: 0]?.stringValue, let name = row[safe: 1]?.stringValue else { return nil }
        return (
            parent,
            OraclePartitionRow(
                name: name,
                position: row[safe: 2]?.stringValue.flatMap(Int.init),
                rowCount: row[safe: 3]?.stringValue.flatMap(Int.init),
                isSubpartitioned: false
            )
        )
    }

    /// A row of ``columns(schema:table:release:)``, read by position in the projection's order.
    public static func parseColumnRow(_ row: [OracleRawCell]) -> OracleColumnRow? {
        guard let name = row[safe: 0]?.stringValue else { return nil }
        let columnDefault = OracleColumnDefault(
            storedText: row[safe: 7]?.stringValue,
            isIdentity: row[safe: 9]?.stringValue == "YES",
            isVirtual: row[safe: 8]?.stringValue == "YES",
            onNull: OracleDefaultOnNull(
                onInsert: row[safe: 10]?.stringValue == "YES",
                onUpdate: row[safe: 11]?.stringValue == "YES"
            )
        )
        let typeSpelling = OracleColumnTypeSpelling(
            dataType: row[safe: 1]?.stringValue ?? "VARCHAR2",
            dataLength: integer(in: row[safe: 2]),
            precision: integer(in: row[safe: 3]),
            scale: integer(in: row[safe: 4]),
            charLength: integer(in: row[safe: 13]),
            charUsed: row[safe: 14]?.stringValue,
            typeOwner: row[safe: 15]?.stringValue,
            typeModifier: row[safe: 16]?.stringValue,
            vectorInfo: row[safe: 17]?.stringValue,
            tableOwner: row[safe: 18]?.stringValue
        )
        return OracleColumnRow(
            name: name,
            typeSpelling: typeSpelling,
            isNullable: row[safe: 5]?.stringValue == "Y",
            isPrimaryKey: row[safe: 6]?.stringValue == "Y",
            defaultValue: columnDefault.clause,
            identityGeneration: columnDefault.isIdentity
                ? row[safe: 12]?.stringValue.flatMap(OracleIdentityGeneration.init(rawValue:)) ?? .always
                : nil,
            isVirtual: columnDefault.isVirtual,
            generationExpression: columnDefault.generationExpression,
            comment: row[safe: 19]?.stringValue.flatMap { $0.isEmpty ? nil : $0 }
        )
    }

    private static func integer(in cell: OracleRawCell?) -> Int? {
        cell?.stringValue.flatMap(integer)
    }

    static func integer(_ text: String) -> Int? {
        Int(text.trimmingCharacters(in: .whitespaces))
    }

    /// A row of ``allColumns(schema:release:)``: the table name, then a row ``parseColumnRow(_:)`` reads.
    public static func parseTableColumnRow(_ row: [OracleRawCell]) -> (table: String, column: OracleColumnRow)? {
        guard let table = row[safe: 0]?.stringValue,
              let column = parseColumnRow(Array(row.dropFirst())) else { return nil }
        return (table, column)
    }

    public static func parseIndexRow(_ row: [OracleRawCell]) -> OracleIndexRow? {
        guard let name = row[safe: 0]?.stringValue,
              let columnName = row[safe: 2]?.stringValue else { return nil }
        return OracleIndexRow(
            name: name,
            isUnique: row[safe: 1]?.stringValue == "UNIQUE",
            columnName: columnName,
            isPrimary: row[safe: 3]?.stringValue == "Y"
        )
    }

    public static func parseForeignKeyRow(_ row: [OracleRawCell]) -> OracleForeignKeyRow? {
        guard let constraintName = row[safe: 0]?.stringValue,
              let columnName = row[safe: 1]?.stringValue,
              let referencedTable = row[safe: 2]?.stringValue,
              let referencedColumn = row[safe: 3]?.stringValue else { return nil }
        return OracleForeignKeyRow(
            constraintName: constraintName,
            columnName: columnName,
            referencedTable: referencedTable,
            referencedColumn: referencedColumn,
            referencedSchema: row[safe: 5]?.stringValue,
            deleteRule: row[safe: 4]?.stringValue ?? "NO ACTION"
        )
    }
}

extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}
