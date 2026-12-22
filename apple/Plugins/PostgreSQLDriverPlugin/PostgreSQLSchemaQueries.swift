//
//  PostgreSQLSchemaQueries.swift
//  PostgreSQLDriverPlugin
//
//  Static SQL used to enumerate user-visible schemas. Extracted so the queries
//  can be exercised by unit tests via TableProTests/PluginTestSources.
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore
import TableProSQLQuoting

nonisolated enum PostgreSQLSchemaProbe: Equatable {
    case schema(String)
    case empty
    case failed
}

nonisolated enum PostgreSQLSchemaQueries {
    /// Returns the first schema on the effective search path, or SQL NULL
    /// when the path is empty (neither `$user` nor `public` exists).
    static let currentSchema = "SELECT pg_catalog.current_schema()"

    /// Like `current_schema()`, but resolves via `current_schemas(false)`,
    /// which omits search path entries that do not correspond to existing,
    /// searchable schemas.
    static let firstSearchPathSchema = "SELECT (pg_catalog.current_schemas(false))[1]"

    /// Queries tried in order when `current_schema()` resolves to NULL, so a
    /// database without a `public` schema still gets a usable default schema
    /// instead of silently showing no tables.
    static let schemaFallbackQueries = [firstSearchPathSchema, listSchemas]

    /// Redshift fallback: ends with the `USAGE`-filtered schema list so the
    /// chosen default is one the connected role can actually read.
    static let schemaFallbackQueriesRedshift = [firstSearchPathSchema, listSchemasRedshift]

    /// Distinguishes a probe whose query failed (keep the prior schema, do
    /// not fall back on a transient error) from one that succeeded with SQL
    /// NULL (empty search path, try the next fallback query).
    static func probe(rows: [[PluginCellValue]]?) -> PostgreSQLSchemaProbe {
        guard let rows else { return .failed }
        guard let schema = rows.first?.first?.asText, !schema.isEmpty else { return .empty }
        return .schema(schema)
    }

    /// Lists user-visible schemas, excluding PostgreSQL's built-in `pg_*`
    /// namespaces and `information_schema`.
    ///
    /// The underscore in the `LIKE` pattern is escaped so it is matched
    /// literally; without an `ESCAPE` clause, `_` would be SQL LIKE's
    /// single-char wildcard and `'pg_%'` would also exclude legitimate user
    /// schemas such as `pgboss`, `pgcrypto`, or `pgvector`.
    static let listSchemas = PostgreSQLTableListing.visibleSchemas

    /// Redshift variant: queries `pg_namespace` directly and additionally
    /// requires the connected role to hold `USAGE` on the schema.
    static let listSchemasRedshift = """
        SELECT nspname FROM pg_catalog.pg_namespace
        WHERE nspname NOT LIKE 'pg!_%' ESCAPE '!'
          AND nspname NOT IN ('information_schema', 'catalog_history')
          AND pg_catalog.has_schema_privilege(current_user, nspname, 'USAGE')
        ORDER BY nspname
        """

    /// Lists one partitioned table's direct partitions with each one's own
    /// schema and bound, ordered so the DEFAULT partition sorts last. A child
    /// that is itself subpartitioned comes back with `relkind = 'p'` so it can
    /// be expanded in turn.
    ///
    /// The child's namespace is projected because a partition need not live in
    /// its parent's schema: `CREATE TABLE archive.orders_2023 PARTITION OF
    /// public.orders` is legal, and stamping the parent's schema on the row
    /// pointed every statement built from it at a different relation.
    ///
    /// `relpartbound` exists only from PostgreSQL 10, so unlike `PostgreSQLTableListing.query`
    /// this query cannot be issued against an older server. The caller gates it
    /// on `PostgreSQLCapabilities.hasDeclarativePartitioning`.
    static func fetchPartitions(schema: String, table: String) -> String {
        """
        SELECT cc.relname, cc.relkind, cn.nspname,
               pg_catalog.pg_get_expr(cc.relpartbound, cc.oid) AS partition_bound,
               cc.reltuples::bigint AS approximate_rows
        FROM pg_catalog.pg_inherits i
        JOIN pg_catalog.pg_class parent ON parent.oid = i.inhparent
        JOIN pg_catalog.pg_namespace pn ON pn.oid = parent.relnamespace
        JOIN pg_catalog.pg_class cc ON cc.oid = i.inhrelid
        JOIN pg_catalog.pg_namespace cn ON cn.oid = cc.relnamespace
        WHERE pn.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
          AND parent.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
          AND parent.relkind = 'p'
        ORDER BY pg_catalog.pg_get_expr(cc.relpartbound, cc.oid) = 'DEFAULT', cc.relname
        """
    }

    /// A row when a SELECT of the table also reads inheritance children. A partitioned table is left out: its key
    /// holds every partition key column, so it stays unique across the partitions.
    static func inheritanceChildren(schema: String, table: String) -> String {
        """
        SELECT 1
        FROM pg_catalog.pg_inherits i
        JOIN pg_catalog.pg_class parent ON parent.oid = i.inhparent
        JOIN pg_catalog.pg_namespace pn ON pn.oid = parent.relnamespace
        WHERE pn.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
          AND parent.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
          AND parent.relkind <> 'p'
        LIMIT 1
        """
    }

    /// `reltuples` is -1 from PostgreSQL 14 until the first VACUUM or ANALYZE, which is no estimate at all.
    static func rowEstimate(reltuples: String?) -> Int64? {
        guard let reltuples, let estimate = Int64(reltuples), estimate >= 0 else { return nil }
        return estimate
    }

    /// `pg_catalog` describes only the connected database, so another one gets no count rather than
    /// 0, and a database the role cannot connect to gets no size rather than failing the read.
    static func databaseMetadata(database: String) -> String {
        let databaseLiteral = PostgreSQLObjectQueries.quoteLiteral(database)
        return """
            SELECT
                CASE WHEN pg_catalog.current_database() = \(databaseLiteral) THEN (
                    SELECT pg_catalog.count(*)
                    FROM pg_catalog.pg_class c
                    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                    WHERE c.relkind IN ('r', 'v', 'f', 'p')
                      AND n.nspname NOT LIKE 'pg!_%' ESCAPE '!'
                      AND n.nspname <> 'information_schema'
                      AND NOT pg_catalog.pg_is_other_temp_schema(n.oid)
                      AND \(PostgreSQLTableListing.visibleRelation("c"))
                      AND c.oid NOT IN (
                            SELECT i.inhrelid
                            FROM pg_catalog.pg_inherits i
                            JOIN pg_catalog.pg_class parent ON parent.oid = i.inhparent
                            WHERE parent.relkind IN ('p', 'I'))) END,
                CASE WHEN pg_catalog.has_database_privilege(\(databaseLiteral), 'CONNECT')
                     THEN pg_catalog.pg_database_size(\(databaseLiteral)) END
            """
    }

    static let allDatabaseMetadata = """
        SELECT d.datname,
               CASE WHEN pg_catalog.has_database_privilege(d.oid, 'CONNECT')
                    THEN pg_catalog.pg_database_size(d.oid) END
        FROM pg_catalog.pg_database d
        WHERE NOT d.datistemplate
        ORDER BY d.datname
        """

    static func approximateRowCount(schema: String, table: String) -> String {
        """
        SELECT c.reltuples::bigint
        FROM pg_catalog.pg_class c
        JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
          AND c.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
        """
    }

    // `relam` names a table's access method from PostgreSQL 12. Before it, and on a relation with no storage, it is 0.
    static func tableMetadata(schema: String, table: String) -> String {
        """
        SELECT
            pg_catalog.pg_total_relation_size(c.oid) AS total_size,
            pg_catalog.pg_table_size(c.oid) AS data_size,
            pg_catalog.pg_indexes_size(c.oid) AS index_size,
            c.reltuples::bigint AS row_count,
            pg_catalog.obj_description(c.oid, 'pg_class') AS comment,
            am.amname AS access_method,
            pg_catalog.pg_get_userbyid(c.relowner) AS owner
        FROM pg_catalog.pg_class c
        JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
        LEFT JOIN pg_catalog.pg_am am ON am.oid = c.relam
        WHERE c.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
          AND n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
        """
    }

    /// `tableMetadata(schema:table:)` for every table of one schema, the table's name first.
    static func allTableMetadata(schema: String) -> String {
        """
        SELECT
            c.relname AS table_name,
            pg_catalog.pg_total_relation_size(c.oid) AS total_size,
            pg_catalog.pg_table_size(c.oid) AS data_size,
            pg_catalog.pg_indexes_size(c.oid) AS index_size,
            c.reltuples::bigint AS row_count,
            pg_catalog.obj_description(c.oid, 'pg_class') AS comment,
            am.amname AS access_method
        FROM pg_catalog.pg_class c
        JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
        LEFT JOIN pg_catalog.pg_am am ON am.oid = c.relam
        WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema)) AND c.relkind IN ('r', 'p', 'm', 'f')
        ORDER BY c.relname
        """
    }

    static let databases = "SELECT datname FROM pg_catalog.pg_database WHERE NOT datistemplate ORDER BY datname"

    /// The kinds `fetchTableDDL` writes a `CREATE TABLE` for. A view's DDL is its own statement, so
    /// the enum types and sequences its columns happen to use are not a preamble to it: written in
    /// front of a `CREATE VIEW` they recreated objects the view only reads.
    private static let relkindsCreatedByTableDDL = "('r', 'p', 'f')"

    static func dependentEnumTypes(schema: String, table: String) -> String {
        dependentEnumTypesStatement(schema: schema, table: table)
    }

    // The per-table read with its relname predicate dropped and the table's name projected last.
    static func schemaDependentEnumTypes(schema: String) -> String {
        dependentEnumTypesStatement(schema: schema, table: nil)
    }

    // Each type once however many columns use it: aggregated per column, two columns of one enum wrote every label twice.
    private static func dependentEnumTypesStatement(schema: String, table: String?) -> String {
        let tablePredicate = table.map { "c.relname = \(PostgreSQLObjectQueries.quoteLiteral($0))\n      AND " } ?? ""
        let relation = table == nil ? ",\n       used.relname" : ""
        let usedRelation = table == nil ? "c.relname, " : ""
        let group = (table == nil ? "used.relname, " : "") + "t.typname, tn.nspname"
        return """
        SELECT t.typname,
               pg_catalog.array_agg(e.enumlabel ORDER BY e.enumsortorder)::text,
               tn.nspname\(relation)
        FROM (
            SELECT DISTINCT \(usedRelation)a.atttypid
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE \(tablePredicate)n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
              AND c.relkind IN \(relkindsCreatedByTableDDL)
              AND a.attnum > 0
              AND NOT a.attisdropped
        ) used
        JOIN pg_catalog.pg_type t ON t.oid = used.atttypid
        JOIN pg_catalog.pg_namespace tn ON tn.oid = t.typnamespace
        JOIN pg_catalog.pg_enum e ON e.enumtypid = t.oid
        GROUP BY \(group)
        ORDER BY \(group)
        """
    }

    // `dependentEnumTypes` with each type under its own schema, for one table's DDL shown on its own.
    static func qualifiedDependentEnumTypes(schema: String, table: String) -> String {
        """
        SELECT pg_catalog.quote_ident(tn.nspname) || '.' || pg_catalog.quote_ident(t.typname),
               pg_catalog.array_agg(e.enumlabel ORDER BY e.enumsortorder)::text
        FROM (
            SELECT DISTINCT a.atttypid
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
              AND n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
              AND c.relkind IN \(relkindsCreatedByTableDDL)
              AND a.attnum > 0
              AND NOT a.attisdropped
        ) used
        JOIN pg_catalog.pg_type t ON t.oid = used.atttypid
        JOIN pg_catalog.pg_namespace tn ON tn.oid = t.typnamespace
        JOIN pg_catalog.pg_enum e ON e.enumtypid = t.oid
        GROUP BY tn.nspname, t.typname
        ORDER BY tn.nspname, t.typname
        """
    }

    static func setSearchPath(toSchema schema: String) -> String {
        "SET search_path TO \(quotedSchemaIdentifier(schema))"
    }

    // As `setSearchPath`, unless the session's current schema already is the one named, so a path that names more
    // schemas than the first keeps them, as a host's `switchSchemaIfNeeded` keeps them. `false` makes it last the
    // session, as a plain `SET` does.
    static func setSearchPathUnlessCurrent(toSchema schema: String) -> String {
        let path = PostgreSQLObjectQueries.quoteLiteral(quotedSchemaIdentifier(schema))
        let name = PostgreSQLObjectQueries.quoteLiteral(schema)
        return "SELECT pg_catalog.set_config('search_path', \(path), false) "
            + "WHERE pg_catalog.current_schema() IS DISTINCT FROM \(name)"
    }

    private static func quotedSchemaIdentifier(_ schema: String) -> String {
        SQLQuoting.identifier(schema)
    }

    static func collationList(capabilities: PostgreSQLCapabilities) -> String {
        guard capabilities.hasCollationProvider else {
            return "SELECT collname, 'c' FROM pg_catalog.pg_collation WHERE oid <> 100 ORDER BY collname"
        }
        return "SELECT collname, collprovider FROM pg_catalog.pg_collation WHERE collprovider IN ('b', 'c', 'i') ORDER BY collname"
    }

    // The app runs this itself as a catalog read, which Redshift and CockroachDB do not pin, so every call, relation and
    // operator names pg_catalog.
    static func allTablesMetadata(schema: String) -> String {
        """
        SELECT
            schemaname as schema,
            relname as name,
            (SELECT CASE c.relkind WHEN 'm' THEN 'MATERIALIZED VIEW' WHEN 'p' THEN 'PARTITIONED TABLE' ELSE 'TABLE' END
                FROM pg_catalog.pg_class c WHERE c.oid OPERATOR(pg_catalog.=) relid) as kind,
            n_live_tup as estimated_rows,
            pg_catalog.pg_total_relation_size(relid) as total_size,
            pg_catalog.pg_relation_size(relid) as data_size,
            pg_catalog.pg_indexes_size(relid) as index_size,
            pg_catalog.obj_description(relid, 'pg_class') as comment
        FROM pg_catalog.pg_stat_user_tables
        WHERE schemaname OPERATOR(pg_catalog.=) \(PostgreSQLObjectQueries.quoteLiteral(schema))
        ORDER BY relname
        """
    }

    static let enumTypeOidQuery = """
        SELECT t.oid::text, t.typarray::text, t.typname
        FROM pg_catalog.pg_type t
        WHERE t.typtype = 'e'
        """

    /// Every enum the read's columns use, also through a domain or an array, with a NULL label where it
    /// has none: an enum, a composite and a range all reach the resolver as `USER-DEFINED`.
    static func enumLabelQuery(schema: String, table: String?) -> String {
        """
        WITH used AS (
        \(usedColumnTypes(schema: schema, table: table))
        )
        SELECT n.nspname, t.typname, e.enumlabel
        FROM pg_catalog.pg_type t
        JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace
        LEFT JOIN pg_catalog.pg_enum e ON e.enumtypid = t.oid
        WHERE t.typtype = 'e'
          AND t.oid IN (
            SELECT u.oid FROM used u
            UNION SELECT ut.typbasetype FROM pg_catalog.pg_type ut JOIN used u ON u.oid = ut.oid
            UNION SELECT ut.typelem FROM pg_catalog.pg_type ut JOIN used u ON u.oid = ut.oid
            UNION SELECT b.typelem FROM pg_catalog.pg_type ut JOIN used u ON u.oid = ut.oid
                  JOIN pg_catalog.pg_type b ON b.oid = ut.typbasetype)
        ORDER BY n.nspname, t.typname, e.enumsortorder
        """
    }

    static func arrayTypeQuery(schema: String, table: String?) -> String {
        """
        SELECT n.nspname, arr.typname, el.typname, el.typtype
        FROM pg_catalog.pg_type arr
        JOIN pg_catalog.pg_type el ON el.oid = arr.typelem
        JOIN pg_catalog.pg_namespace n ON n.oid = arr.typnamespace
        WHERE arr.typelem <> 0 AND el.typarray = arr.oid
          AND arr.oid IN (
            SELECT CASE WHEN t.typtype = 'd' THEN t.typbasetype ELSE t.oid END
            FROM pg_catalog.pg_type t
            WHERE t.oid IN (
        \(usedColumnTypes(schema: schema, table: table))
            ))
        """
    }

    private static func usedColumnTypes(schema: String, table: String?) -> String {
        let tableFilter = table.map { "\n      AND c.relname = \(PostgreSQLObjectQueries.quoteLiteral($0))" } ?? ""
        return """
                SELECT a.atttypid AS oid
                FROM pg_catalog.pg_attribute a
                JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
                JOIN pg_catalog.pg_namespace cn ON cn.oid = c.relnamespace
                WHERE cn.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))\(tableFilter)
                  AND a.attnum > 0
                  AND NOT a.attisdropped
            """
    }

    /// Each column's type, default, generation expression and collation as the server writes them for
    /// a `CREATE TABLE` on another schema. `format_type` is the one spelling of a type that keeps its
    /// schema, its modifier and its quoting: `information_schema.columns` reports
    /// `public.geometry(Point,4326)` as `USER-DEFINED` and `geometry`, and `varchar(50)` as
    /// `character varying`. Both `format_type` and `pg_get_expr` leave out the schema of anything the
    /// reading session resolves without one, so the caller runs this with `search_path` narrowed
    /// (`PostgreSQLCatalogSearchPath.pinned`).
    ///
    /// A query of its own rather than columns of `columnsQuery`, because a narrowed path would
    /// change what that query reports for display and comparison. The relation kinds are the ones
    /// `information_schema.columns` covers plus materialized views.
    ///
    /// A default that reads a sequence in the table's own schema comes back qualified like the rest,
    /// with the two arrays that let the parser write that one name relative: a copy recreates the
    /// sequence beside the table, and a qualified `nextval('public.orders_id_seq')` bound the copy to
    /// the source's sequence, so both tables handed out the same keys. The arrays list exactly the
    /// sequences `PostgreSQLSequenceQueries.sequenceList(schema:dependentOnTable:source:)` recreates,
    /// from the same `pg_depend` rows, and `standard_conforming_strings` is read in the same statement
    /// because it decides how `pg_get_expr` quoted them.
    static func columnDDLQuery(schema: String, table: String?, capabilities: PostgreSQLCapabilities) -> String {
        let tableFilter = table.map { "\n  AND c.relname = \(PostgreSQLObjectQueries.quoteLiteral($0))" } ?? ""
        let generatedProjection = capabilities.hasGeneratedColumns ? "a.attgenerated::text" : "''"
        return """
            SELECT
                c.relname,
                a.attname,
                pg_catalog.format_type(a.atttypid, a.atttypmod),
                pg_catalog.pg_get_expr(ad.adbin, ad.adrelid),
                \(generatedProjection),
                \(ownSchemaSequences("seq.oid::pg_catalog.regclass::pg_catalog.text")) AS qualified_sequences,
                \(ownSchemaSequences("pg_catalog.quote_ident(seq.relname)")) AS relative_sequences,
                pg_catalog.current_setting('standard_conforming_strings'),
                \(columnCollation) AS ddl_collation
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            LEFT JOIN pg_catalog.pg_attrdef ad ON ad.adrelid = a.attrelid AND ad.adnum = a.attnum
            WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))\(tableFilter)
              AND c.relkind IN ('r', 'v', 'f', 'p', 'm')
              AND a.attnum > 0
              AND NOT a.attisdropped
            """
    }

    /// What a person reads for each column in the Structure tab: its default, generation expression and declared type,
    /// spelled relative to the table's schema the way `psql \d` shows them. Run under
    /// `PostgreSQLCatalogSearchPath.relative(to:)`, so this statement calls `pg_catalog` functions by their qualified
    /// name and compares only operands a `pg_catalog` operator takes exactly: the browsed schema is on the path.
    ///
    /// The default is `information_schema.columns.column_default`'s own expression: none for a generated column.
    static func columnSpellingQuery(schema: String, table: String?, capabilities: PostgreSQLCapabilities) -> String {
        let tableFilter = table.map { "\n  AND c.relname = \(PostgreSQLObjectQueries.quoteLiteral($0))" } ?? ""
        let isGenerated = capabilities.hasGeneratedColumns ? "a.attgenerated IN ('s', 'v')" : "false"
        return """
            SELECT
                c.relname,
                a.attname,
                CASE WHEN NOT (\(isGenerated)) THEN pg_catalog.pg_get_expr(ad.adbin, ad.adrelid) END,
                CASE WHEN \(isGenerated) THEN pg_catalog.pg_get_expr(ad.adbin, ad.adrelid) END,
                \(declaredType(attribute: "a"))
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            LEFT JOIN pg_catalog.pg_attrdef ad ON ad.adrelid = a.attrelid AND ad.adnum = a.attnum
            WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))\(tableFilter)
              AND c.relkind IN ('r', 'v', 'f', 'p', 'm')
              AND a.attnum > 0
              AND NOT a.attisdropped
            """
    }

    /// Keyed by relation, then by column, with exact spellings, like `columnDDL(rows:)`.
    static func columnSpellings(rows: [[PluginCellValue]]) -> [String: [String: PostgreSQLColumnSpelling]] {
        var spellings: [String: [String: PostgreSQLColumnSpelling]] = [:]
        for row in rows {
            guard let table = row[safe: 0]?.asText, let column = row[safe: 1]?.asText else { continue }
            spellings[table, default: [:]][column] = PostgreSQLColumnSpelling(
                defaultValue: row[safe: 2]?.asText,
                generationExpression: row[safe: 3]?.asText?.nilIfEmpty,
                declaredType: row[safe: 4]?.asText
            )
        }
        return spellings
    }

    /// The column's type as the table's own schema declares it, read under
    /// `PostgreSQLCatalogSearchPath.relative(to:)`. `format_type` is the only spelling that keeps the modifier, and
    /// under that path it writes the table's own types bare and every other schema's qualified.
    ///
    /// A type an extension owns is qualified even in its own schema. PostGIS and citext install into
    /// `public` by default, so `public.places` reads `geometry(Point,4326)` while `staging.places`
    /// reads `public.geometry(Point,4326)`: comparing the two schemas reported every extension-typed
    /// column as changed and wrote an `ALTER ... TYPE geometry` that fails on the target's path,
    /// because nothing recreates an extension's types beside a table. `pg_depend` with `deptype 'e'`
    /// is what marks one, taken from the element type for an array, whose own row a server before 11
    /// may not carry.
    static func declaredType(attribute: String) -> String {
        """
        CASE WHEN EXISTS (
                        SELECT 1
                        FROM pg_catalog.pg_type dt
                        JOIN pg_catalog.pg_namespace dtn ON dtn.oid = dt.typnamespace
                        WHERE dt.oid = \(attribute).atttypid
                          AND dtn.nspname <> 'pg_catalog'
                          AND pg_catalog.pg_type_is_visible(dt.oid)
                          AND EXISTS (
                              SELECT 1
                              FROM pg_catalog.pg_depend dd
                              WHERE dd.classid = 'pg_catalog.pg_type'::pg_catalog.regclass::pg_catalog.oid
                                AND dd.deptype = 'e'
                                AND dd.objid = CASE WHEN dt.typlen = -1 AND dt.typelem <> 0::pg_catalog.oid
                                                    THEN dt.typelem ELSE dt.oid END))
                   THEN (SELECT pg_catalog.quote_ident(dtn.nspname) || '.'
                           FROM pg_catalog.pg_type dt
                           JOIN pg_catalog.pg_namespace dtn ON dtn.oid = dt.typnamespace
                          WHERE dt.oid = \(attribute).atttypid)
                   ELSE '' END
                || pg_catalog.format_type(\(attribute).atttypid, \(attribute).atttypmod)
        """
    }

    /// The column's collation as `COLLATE` takes it, or NULL where the column keeps its type's own.
    ///
    /// `pg_dump`'s rule: only a collation that differs from the type's is written. Both a column that
    /// inherits `C` from its domain and one declared `COLLATE "C"` over `text` report `C` in
    /// `information_schema`, and only the second declares it. Reads the attribute as `a`, which every
    /// column read and column DDL builder in this plugin aliases it to.
    static let columnCollation = declaredCollation(PostgreSQLObjectQueries.collationName("a.attcollation"))

    /// `columnCollation` as the text a column definition appends after its type: ` COLLATE <name>`, or
    /// an empty string.
    // The keyword sits inside the THEN: KingbaseES in Oracle mode reads `' COLLATE ' || NULL` as ` COLLATE `.
    static let columnCollateClause = declaredCollation(
        "' COLLATE ' || \(PostgreSQLObjectQueries.collationName("a.attcollation"))", otherwise: "''"
    )

    private static func declaredCollation(_ value: String, otherwise fallback: String? = nil) -> String {
        """
        CASE WHEN a.attcollation <> 0::pg_catalog.oid
                  AND a.attcollation <> (SELECT ty.typcollation FROM pg_catalog.pg_type ty WHERE ty.oid = a.atttypid)
                 THEN \(value)\(fallback.map { "\n         ELSE \($0)" } ?? "")
            END
        """
    }

    /// One array over the sequences this column's default reads in the table's own schema, ordered by
    /// oid so the qualified and relative arrays pair element for element.
    private static func ownSchemaSequences(_ element: String) -> String {
        """
        (SELECT pg_catalog.array_agg(\(element) ORDER BY seq.oid)
                    FROM pg_catalog.pg_depend dep
                    JOIN pg_catalog.pg_class seq ON seq.oid = dep.refobjid
                    WHERE \(PostgreSQLSequenceQueries.columnDefaultDependency(alias: "dep"))
                      AND dep.objid = ad.oid
                      AND seq.relkind = 'S'
                      AND seq.relnamespace = c.relnamespace)
        """
    }

    /// Keyed by relation, then by column, with exact spellings: PostgreSQL allows quoted `Orders`
    /// and `orders` side by side, so folding case here would hand one table the other's types.
    static func columnDDL(rows: [[PluginCellValue]]) -> [String: [String: PostgreSQLCatalogColumnDDL]] {
        var columns: [String: [String: PostgreSQLCatalogColumnDDL]] = [:]
        for row in rows {
            guard let table = row[safe: 0]?.asText,
                  let column = row[safe: 1]?.asText,
                  let spelling = row[safe: 2]?.asText?.nilIfEmpty else { continue }
            columns[table, default: [:]][column] = PostgreSQLCatalogColumnDDL(
                typeSpelling: spelling,
                expression: row[safe: 3]?.asText?.nilIfEmpty,
                isGenerated: row[safe: 4]?.asText?.nilIfEmpty != nil,
                sequenceReferences: PostgreSQLSequenceReference.references(
                    qualified: row[safe: 5]?.asText, relative: row[safe: 6]?.asText
                ),
                standardConformingStrings: PostgreSQLSequenceReference.standardConformingStrings(
                    row[safe: 7]?.asText
                ),
                collation: row[safe: 8]?.asText?.nilIfEmpty
            )
        }
        return columns
    }

    /// `conkey` carries the attribute numbers the constraint touches, so the columns involved come
    /// from the catalog rather than from parsing the expression. `pg_get_constraintdef` is the only
    /// supported way to read the text: `consrc` was removed in PostgreSQL 12.
    static func checkConstraintsQuery(schema: String, table: String) -> String {
        let schemaLiteral = PostgreSQLObjectQueries.quoteLiteral(schema)
        let tableLiteral = PostgreSQLObjectQueries.quoteLiteral(table)
        return """
        SELECT
            con.conname,
            pg_catalog.pg_get_constraintdef(con.oid),
            con.convalidated,
            COALESCE((
                SELECT pg_catalog.array_agg(att.attname ORDER BY att.attnum)::text
                FROM pg_catalog.pg_attribute att
                WHERE att.attrelid = con.conrelid AND att.attnum = ANY (con.conkey)
            ), \'{}\')
        FROM pg_catalog.pg_constraint con
        JOIN pg_catalog.pg_class cls ON cls.oid = con.conrelid
        JOIN pg_catalog.pg_namespace ns ON ns.oid = cls.relnamespace
        WHERE con.contype = \'c\'
            AND ns.nspname = \(schemaLiteral)
            AND cls.relname = \(tableLiteral)
        ORDER BY con.conname
        """
    }

    // Named, as pg_dump writes them, so a replayed table keeps the names a migration drops by. A NOT VALID check is
    // left to `notValidChecksQuery`: inside CREATE TABLE it would check the rows a restore loads. A check an
    // inheritance child only inherits comes with its INHERITS clause.
    static func tableDDLConstraintsQuery(schema: String, table: String) -> String {
        let schemaLiteral = PostgreSQLObjectQueries.quoteLiteral(schema)
        let tableLiteral = PostgreSQLObjectQueries.quoteLiteral(table)
        return """
            SELECT
                \(namedConstraint)
            FROM pg_catalog.pg_constraint con
            JOIN pg_catalog.pg_class c ON c.oid = con.conrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relname = \(tableLiteral)
              AND n.nspname = \(schemaLiteral)
              AND con.contype IN ('p', 'u', 'c', 'x')
              AND \(validatedOrNotCheck)
              AND con.conislocal
            ORDER BY \(constraintOrder)
            """
    }

    private static let namedConstraint = """
        'CONSTRAINT ' || pg_catalog.quote_ident(con.conname) || ' ' || pg_catalog.pg_get_constraintdef(con.oid, true)
        """

    private static let validatedOrNotCheck = "(con.contype <> 'c' OR con.convalidated)"

    // A check added NOT VALID, as pg_dump adds it after the rows: the server would check every loaded row against it.
    // Not ONLY, so it reaches the children, as pg_dump writes it. A partition's or an inheritance child's inherited
    // check comes with its parent's. The relation's name last, for the schema-wide read.
    static func notValidChecksQuery(schema: String, table: String?) -> String {
        let tableFilter = table.map { "AND c.relname = \(PostgreSQLObjectQueries.quoteLiteral($0))" } ?? ""
        return """
            SELECT
                'ALTER TABLE ' || pg_catalog.quote_ident(n.nspname) || '.' || pg_catalog.quote_ident(c.relname)
                    || ' ADD ' || \(namedConstraint),
                c.relname
            FROM pg_catalog.pg_constraint con
            JOIN pg_catalog.pg_class c ON c.oid = con.conrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
              \(tableFilter)
              AND con.contype = 'c'
              AND NOT con.convalidated
              AND con.conislocal
            ORDER BY c.relname, con.conname
            """
    }

    // The name breaks a tie between two constraints of one kind, so the per-table and schema-wide reads list them
    // alike rather than in whatever order each plan returns them.
    private static let constraintOrder = """
        CASE con.contype WHEN 'p' THEN 0 WHEN 'u' THEN 1 WHEN 'c' THEN 2 ELSE 3 END, con.conname
        """

    /// The tables `allTablesDDL` renders: plain tables that are not partitions. A partitioned table, a partition, an
    /// inheritance child and every other kind keeps its own read, which reads the partition tree, the parents and the
    /// relkind it needs.
    static func plainTablePredicate(capabilities: PostgreSQLCapabilities) -> String {
        let notChild = "NOT EXISTS (SELECT 1 FROM pg_catalog.pg_inherits ci WHERE ci.inhrelid = c.oid)"
        return capabilities.hasDeclarativePartitioning
            ? "c.relkind = 'r' AND NOT c.relispartition AND \(notChild)"
            : "c.relkind = 'r' AND \(notChild)"
    }

    // `tableDDLConstraintsQuery` for every plain table of the schema, the table's name last.
    static func allTablesDDLConstraintsQuery(schema: String, capabilities: PostgreSQLCapabilities) -> String {
        """
            SELECT
                \(namedConstraint),
                c.relname
            FROM pg_catalog.pg_constraint con
            JOIN pg_catalog.pg_class c ON c.oid = con.conrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
              AND \(plainTablePredicate(capabilities: capabilities))
              AND con.contype IN ('p', 'u', 'c', 'x')
              AND \(validatedOrNotCheck)
            ORDER BY c.relname, \(constraintOrder)
            """
    }

    // `tableDDLColumnsQuery` for every plain table of the schema, with the persistence and storage parameters its
    // shape reads, the column's name and the default set after the identity statements, and the table's name last.
    static func allTablesDDLColumnsQuery(schema: String, capabilities: PostgreSQLCapabilities) -> String {
        """
            SELECT
                \(columnDefinition(capabilities: capabilities, identity: false)),
                c.relpersistence::text,
                \(PostgreSQLTableDDL.storageParametersColumn),
                a.attname::text,
                \(ownIdentityDefault(capabilities)),
                c.relname
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum
            WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
              AND \(plainTablePredicate(capabilities: capabilities))
              AND a.attnum > 0
              AND NOT a.attisdropped
            ORDER BY c.relname, a.attnum
            """
    }

    // Past the definition and relkind, what an inheritance child writes apart for a column it only inherits: its name,
    // whether it is declared, the default to set on it, whether its NOT NULL is the table's own, and the generation
    // expression it changed from its parent's (SET EXPRESSION, PostgreSQL 17), which pg_dump 18 loses. Then the default
    // set after the identity statements, whether the column's own NOT NULL is NO INHERIT, and its name.
    static func tableDDLColumnsQuery(schema: String, table: String, capabilities: PostgreSQLCapabilities) -> String {
        let changedGeneration = capabilities.hasSetGeneratedExpression ? """
            CASE WHEN a.attgenerated IN ('s', 'v') AND NOT \(inheritedGeneration)
                       THEN pg_catalog.pg_get_expr(d.adbin, d.adrelid) END
            """ : "NULL::text"
        return """
            SELECT
                \(columnDefinition(capabilities: capabilities, identity: false, inheritance: true)),
                c.relkind::text,
                a.attname::text,
                (a.attislocal OR \(conflictingParentDefaults)),
                CASE
                  WHEN a.atthasdef \(defaultGuard(capabilities))\(identityGuard(capabilities))
                    THEN pg_catalog.pg_get_expr(d.adbin, d.adrelid)
                  WHEN \(manufacturedDefaultNull(capabilities)) THEN 'NULL'
                END,
                \(ownNotNull(capabilities)),
                \(changedGeneration),
                \(ownIdentityDefault(capabilities)),
                \(capabilities.hasNotNullConstraints ? notNullNoInherit : "false"),
                \(capabilities.hasNotNullConstraints ? notNullConstraintName : "NULL::text")
            \(relationColumns(schema: schema, table: table))
            """
    }

    static func rebuildColumnsQuery(schema: String, table: String, capabilities: PostgreSQLCapabilities) -> String {
        let identityFlag = capabilities.hasIdentityColumns ? "a.attidentity IN ('a', 'd')" : "false"
        let generatedFlag = capabilities.hasGeneratedColumns ? "a.attgenerated IN ('s', 'v')" : "false"
        return """
            SELECT
                a.attname,
                \(columnDefinition(capabilities: capabilities)),
                \(identityFlag),
                \(generatedFlag)
            \(relationColumns(schema: schema, table: table))
            """
    }

    // `identity` false leaves the identity to `PostgreSQLTableDDL.identityQuery`, which names its sequence the way pg_dump
    // does. `inheritance` writes an inheritance child's column as pg_dump's dumpTableSchema does: NOT NULL and a default
    // only where the child has its own, and no generation expression it inherits unchanged. A table without parents
    // reads the same either way.
    static func columnDefinition(
        capabilities: PostgreSQLCapabilities,
        identity: Bool = true,
        inheritance: Bool = false
    ) -> String {
        let identityClause = identity && capabilities.hasIdentityColumns ? """
            CASE
                  WHEN a.attidentity = 'a' THEN ' GENERATED ALWAYS AS IDENTITY'
                  WHEN a.attidentity = 'd' THEN ' GENERATED BY DEFAULT AS IDENTITY'
                  ELSE ''
                END ||
            """ : ""
        let inheritedArm = inheritance ? """

                  WHEN a.attgenerated IN ('s', 'v') AND \(inheritedGeneration) THEN ''
            """ : ""
        let generationClause = capabilities.hasGeneratedColumns ? """
            CASE\(inheritedArm)
                  WHEN a.attgenerated = 's' THEN ' GENERATED ALWAYS AS (' || pg_catalog.pg_get_expr(d.adbin, d.adrelid) || ') STORED'
                  WHEN a.attgenerated = 'v' THEN ' GENERATED ALWAYS AS (' || pg_catalog.pg_get_expr(d.adbin, d.adrelid) || ') VIRTUAL'
                  ELSE ''
                END ||
            """ : ""
        let notNull = inheritance ? ownNotNull(capabilities) : "a.attnotnull"
        let notNullClause = capabilities.hasNotNullConstraints
            ? "' ' || COALESCE(\(notNullConstraintName), '') || 'NOT NULL'"
                + " || CASE WHEN \(notNullNoInherit) THEN ' NO INHERIT' ELSE '' END"
            : "' NOT NULL'"
        let defaultNull = inheritance ? """

                  WHEN \(manufacturedDefaultNull(capabilities)) THEN ' DEFAULT NULL'
            """ : ""
        let identityGuard = identity ? "" : identityGuard(capabilities)
        return """
            pg_catalog.quote_ident(a.attname) || ' ' || pg_catalog.format_type(a.atttypid, a.atttypmod) || \(columnCollateClause) ||
                \(identityClause)
                \(generationClause)
                CASE WHEN \(notNull) THEN \(notNullClause) ELSE '' END ||
                CASE
                  WHEN a.atthasdef \(defaultGuard(capabilities))\(identityGuard)
                    THEN ' DEFAULT ' || pg_catalog.pg_get_expr(d.adbin, d.adrelid)\(defaultNull)
                  ELSE ''
                END
            """
    }

    // PostgreSQL 18 names each not-null constraint. pg_dump's determineNotNullFlags writes the name only where it is
    // not the default `<table>_<column>_not_null`, followed by a space.
    static let notNullConstraintName = """
        (SELECT CASE WHEN nc.conname <> c.relname || '_' || a.attname || '_not_null'
                     THEN 'CONSTRAINT ' || pg_catalog.quote_ident(nc.conname) || ' ' END
         FROM pg_catalog.pg_constraint nc
         WHERE nc.conrelid = a.attrelid AND nc.contype = 'n' AND nc.conkey[1] = a.attnum)
        """

    // A not-null constraint its children do not take (PostgreSQL 18), which pg_dump writes as NO INHERIT.
    private static let notNullNoInherit = """
        EXISTS (SELECT 1 FROM pg_catalog.pg_constraint ni
                WHERE ni.conrelid = a.attrelid AND ni.contype = 'n' AND ni.conkey[1] = a.attnum AND ni.connoinherit)
        """

    // A default that reads one of the table's own identity sequences, which exists only once the statement naming it
    // ran, so it is set after that statement, as pg_dump breaks the loop with a separate default. Another table's
    // identity sequence stays a sequence the table's DDL depends on, as before.
    static let readsOwnIdentitySequence = """
        EXISTS (SELECT 1 FROM pg_catalog.pg_depend dd
                JOIN pg_catalog.pg_depend di
                    ON di.classid = 'pg_catalog.pg_class'::pg_catalog.regclass
                    AND di.objid = dd.refobjid
                    AND di.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass
                    AND di.refobjid = a.attrelid
                    AND di.deptype = 'i'
                WHERE dd.classid = 'pg_catalog.pg_attrdef'::pg_catalog.regclass
                  AND dd.objid = d.oid
                  AND dd.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass)
        """

    // The default `columnDefinition` leaves out for `readsOwnIdentitySequence`, set after the identity statements.
    // NULL before PostgreSQL 10, which has no identity.
    static func ownIdentityDefault(_ capabilities: PostgreSQLCapabilities) -> String {
        guard capabilities.hasIdentityColumns else { return "NULL::text" }
        return """
            CASE WHEN a.atthasdef \(defaultGuard(capabilities)) AND \(readsOwnIdentitySequence)
                       THEN pg_catalog.pg_get_expr(d.adbin, d.adrelid) END
            """
    }

    // Parents whose defaults for one column differ make CREATE TABLE refuse a child that does not declare it, so an
    // inherited column in that state is declared, the one form the server takes.
    private static let conflictingParentDefaults = """
        (SELECT pg_catalog.count(DISTINCT pg_catalog.pg_get_expr(pd.adbin, pd.adrelid))
         FROM pg_catalog.pg_inherits pi
         JOIN pg_catalog.pg_attribute pa
             ON pa.attrelid = pi.inhparent AND pa.attname = a.attname AND NOT pa.attisdropped
         JOIN pg_catalog.pg_attrdef pd ON pd.adrelid = pa.attrelid AND pd.adnum = pa.attnum
         WHERE pi.inhrelid = a.attrelid) > 1
        """

    private static func identityGuard(_ capabilities: PostgreSQLCapabilities) -> String {
        capabilities.hasIdentityColumns ? " AND NOT \(readsOwnIdentitySequence)" : ""
    }

    // The kinds are named because KingbaseES in Oracle mode reads `''` as NULL, so `= ''` is never true there.
    private static func defaultGuard(_ capabilities: PostgreSQLCapabilities) -> String {
        [
            capabilities.hasIdentityColumns ? "AND a.attidentity NOT IN ('a', 'd')" : "",
            capabilities.hasGeneratedColumns ? "AND a.attgenerated NOT IN ('s', 'v')" : ""
        ].filter { !$0.isEmpty }.joined(separator: " ")
    }

    // A column of the same name on one of the table's direct parents, partitioned or not: only an inheritance child's
    // column list reads it, since a partition's script writes none.
    private static func parentColumn(where condition: String, readsDefault: Bool = false) -> String {
        let parentDefault = readsDefault
            ? "\n                    LEFT JOIN pg_catalog.pg_attrdef pd ON pd.adrelid = pa.attrelid AND pd.adnum = pa.attnum" : ""
        return """
            EXISTS (SELECT 1 FROM pg_catalog.pg_inherits pi
                    JOIN pg_catalog.pg_attribute pa
                        ON pa.attrelid = pi.inhparent AND pa.attname = a.attname AND NOT pa.attisdropped\(parentDefault)
                    WHERE pi.inhrelid = a.attrelid AND \(condition))
            """
    }

    // pg_dump leaves out NOT NULL the child only inherits. From 18 the not-null constraint says whether it is the
    // child's own; before it, pg_dump's flagInhAttrs counts it inherited when any parent has it.
    static func ownNotNull(_ capabilities: PostgreSQLCapabilities) -> String {
        if capabilities.hasNotNullConstraints {
            return """
                (a.attnotnull AND NOT EXISTS (
                    SELECT 1 FROM pg_catalog.pg_constraint nn
                    WHERE nn.conrelid = a.attrelid AND nn.contype = 'n' AND nn.conkey[1] = a.attnum AND NOT nn.conislocal))
                """
        }
        return "(a.attnotnull AND NOT \(parentColumn(where: "pa.attnotnull")))"
    }

    // pg_dump writes DEFAULT NULL where a parent has a default and the child dropped its own, or the child would take
    // the parent's back on replay; an identity column too, which refuses ADD GENERATED while it has one. A default
    // set after the identity statements holds the column's place the same way, against parents that disagree.
    private static func manufacturedDefaultNull(_ capabilities: PostgreSQLCapabilities) -> String {
        let generated = capabilities.hasGeneratedColumns ? " AND a.attgenerated NOT IN ('s', 'v')" : ""
        let parentKind = capabilities.hasGeneratedColumns ? " AND pa.attgenerated NOT IN ('s', 'v')" : ""
        let ownDefault = capabilities.hasIdentityColumns
            ? "(NOT a.atthasdef OR \(readsOwnIdentitySequence))" : "NOT a.atthasdef"
        return "\(ownDefault)\(generated) AND \(parentColumn(where: "pa.atthasdef\(parentKind)"))"
    }

    // A generation expression every generated parent column shares is inherited on replay, and PostgreSQL 14 refuses
    // a child that states it again ("child column specifies generation expression").
    private static let inheritedGeneration = """
        (\(parentColumn(
            where: "pa.attgenerated IN ('s', 'v') AND pg_catalog.pg_get_expr(pd.adbin, pd.adrelid) = pg_catalog.pg_get_expr(d.adbin, d.adrelid)",
            readsDefault: true
        )) AND NOT \(parentColumn(
            where: "pa.attgenerated IN ('s', 'v') AND pg_catalog.pg_get_expr(pd.adbin, pd.adrelid) IS DISTINCT FROM pg_catalog.pg_get_expr(d.adbin, d.adrelid)",
            readsDefault: true
        )))
        """

    private static func relationColumns(schema: String, table: String) -> String {
        """
            FROM pg_catalog.pg_attribute a
            JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum
            WHERE c.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
              AND n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
              AND a.attnum > 0
              AND NOT a.attisdropped
            ORDER BY a.attnum
            """
    }

    /// Column introspection for one schema, read under `PostgreSQLCatalogSearchPath.pinned`. The default, the
    /// generation expression and the declared type depend on the path the server deparses them under, so they are
    /// NULL here and come from `columnSpellingQuery`.
    ///
    /// `declared_type` is what the column shows and `data_type` is what the app classifies by, which
    /// are two different spellings: `information_schema` reports `character varying` for a
    /// `varchar(50)`, `numeric` for a `numeric(10,2)` and `USER-DEFINED` for an enum, and only the
    /// last of those says what the column holds. `domain_name` separates a domain column, whose
    /// declared type is the domain's own name, from a column of the base type.
    ///
    /// Passing `table` restricts the result to a single table;
    /// passing `nil` returns every table's columns and prefixes each row with `table_name`.
    /// `schema` is the only schema source, so the caller resolves the target schema (qualified
    /// reference, then current schema) and passes it raw; quoting happens here. The identity,
    /// generated, and attribute-join fragments come from the connected server's versioned
    /// capabilities.
    ///
    /// `includeMaterializedViews` appends a second arm for `relkind = 'm'`.
    /// `information_schema.columns` is defined with `relkind = ANY (ARRAY['r','v','f','p'])`, so a
    /// materialized view has no rows there at all and both its Structure tab and its autocomplete
    /// came back empty. The arm reproduces `information_schema.columns`' own type, collation,
    /// nullability, comment and privilege expressions rather than replacing the base, so the
    /// relation kinds that already worked keep byte-identical rows. The caller gates it on probed
    /// catalog presence rather than on the server version, because a PostgreSQL-compatible engine
    /// can report a recent version and still have no materialized views (#1383).
    static func columnsQuery(
        schema: String,
        table: String?,
        capabilities: PostgreSQLCapabilities,
        includeMaterializedViews: Bool
    ) -> String {
        let schemaLiteral = PostgreSQLObjectQueries.quoteLiteral(schema)
        let shape = ColumnQueryShape.fragments(table: table)
        let includesTableName = table == nil
        let identityProjection = capabilities.hasIdentityColumns ? "a.attidentity" : "NULL::text"
        let generatedProjection = capabilities.hasGeneratedColumns ? "a.attgenerated" : "NULL::text"
        let identityStart = capabilities.hasIdentityColumns ? identityParameter("seqstart") : "NULL::text"
        let identityIncrement = capabilities.hasIdentityColumns ? identityParameter("seqincrement") : "NULL::text"
        // Not `c.generation_expression`: KingbaseES's Oracle-mode view compares `attgenerated <> NULL`, so it is always NULL.
        let attributeJoin = """

                LEFT JOIN pg_catalog.pg_attribute a
                    ON a.attrelid = rel.oid
                    AND a.attnum = c.ordinal_position
            """
        let informationSchemaArm = """
            SELECT
                \(includesTableName ? "c.table_name AS table_name,\n    " : "")c.column_name AS column_name,
                c.data_type AS data_type,
                c.is_nullable AS is_nullable,
                NULL::text AS column_default,
                c.collation_name AS collation_name,
                pg_catalog.col_description(rel.oid, c.ordinal_position) AS column_comment,
                c.udt_name AS udt_name,
                CASE WHEN pk.column_name IS NOT NULL THEN 'YES' ELSE 'NO' END AS is_pk,
                \(identityProjection) AS identity_kind,
                \(generatedProjection) AS generated_kind,
                c.udt_schema AS udt_schema,
                NULL::text AS generation_expression,
                NULL::text AS declared_type,
                c.domain_name AS domain_name,
                \(identityStart) AS identity_start,
                \(identityIncrement) AS identity_increment,
                c.ordinal_position AS ordinal_position
            FROM information_schema.columns c
            LEFT JOIN pg_catalog.pg_namespace relns
                ON relns.nspname = c.table_schema
            LEFT JOIN pg_catalog.pg_class rel
                ON rel.relnamespace = relns.oid
                AND rel.relname = c.table_name\(attributeJoin)
            \(ColumnQueryShape.catalogPrimaryKeyJoin(schema: schema, fragments: shape))
            WHERE c.table_schema = \(schemaLiteral)\(shape.mainTableFilter)
            """
        var arms = [informationSchemaArm]
        if includeMaterializedViews {
            arms.append(
                materializedViewColumnsArm(
                    schemaLiteral: schemaLiteral,
                    table: table,
                    capabilities: capabilities,
                    includesTableName: includesTableName
                )
            )
        }
        let orderBy = includesTableName ? "cols.table_name, cols.ordinal_position" : "cols.ordinal_position"
        return """
            SELECT
                \(columnsOuterProjection(includesTableName: includesTableName))
            FROM (
            \(arms.joined(separator: "\nUNION ALL\n"))
            ) cols
            ORDER BY \(orderBy)
            """
    }

    // The order `PostgreSQLCatalogExport.column` reads the row in, by position: the contract between both arms of
    // `columnsQuery` and the mapper. `ordinal_position` stays inside the derived table, named only by the `ORDER BY`.
    private static func columnsOuterProjection(includesTableName: Bool) -> String {
        let columns = (includesTableName ? ["cols.table_name"] : []) + [
            "cols.column_name",
            "cols.data_type",
            "cols.is_nullable",
            "cols.column_default",
            "cols.collation_name",
            "cols.column_comment",
            "cols.udt_name",
            "cols.is_pk",
            "cols.identity_kind",
            "cols.generated_kind",
            "cols.udt_schema",
            "cols.generation_expression",
            "cols.declared_type",
            "cols.domain_name",
            "cols.identity_start",
            "cols.identity_increment"
        ]
        return columns.joined(separator: ",\n    ")
    }

    // From the identity's own sequence, which `information_schema` reports only on the releases and forks that fill it.
    private static func identityParameter(_ field: String) -> String {
        """
        (SELECT ps.\(field)::text FROM pg_catalog.pg_depend idep
                    JOIN pg_catalog.pg_sequence ps ON ps.seqrelid = idep.objid
                    WHERE idep.classid = 'pg_catalog.pg_class'::pg_catalog.regclass
                        AND idep.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass
                        AND idep.refobjid = rel.oid
                        AND idep.refobjsubid = a.attnum
                        AND idep.deptype = 'i')
        """
    }

    /// A materialized view's columns, built from `information_schema.columns`' own expressions so a
    /// matview column reaches `PostgresColumnTypeResolver` with the same `data_type`, `udt_name` and
    /// `udt_schema` a table column does. The `NULL` typmod in those expressions is deliberate:
    /// `information_schema` also spells `numeric(10,2)` as `numeric`, and diverging here would
    /// classify one column two different ways depending on which relation it sits in. `declared_type`
    /// is the spelling with the modifier, exactly as the other arm reports it.
    ///
    /// There is no `pg_attrdef` join and no primary key lookup because PostgreSQL gives a
    /// materialized view column neither a default nor a constraint.
    private static func materializedViewColumnsArm(
        schemaLiteral: String,
        table: String?,
        capabilities: PostgreSQLCapabilities,
        includesTableName: Bool
    ) -> String {
        let source = PostgreSQLMaterializedViewColumnSource.self
        let tableNameProjection = includesTableName ? "mvc.relname AS table_name,\n    " : ""
        let identityProjection = capabilities.hasIdentityColumns ? "mva.attidentity" : "NULL::text"
        let generatedProjection = capabilities.hasGeneratedColumns ? "mva.attgenerated" : "NULL::text"
        return """
        SELECT
            \(tableNameProjection)\(source.columnName) AS column_name,
            \(source.dataType) AS data_type,
            \(source.isNullable) AS is_nullable,
            NULL::text AS column_default,
            CASE WHEN mvcon.nspname <> 'pg_catalog' OR mvco.collname <> 'default' THEN mvco.collname END AS collation_name,
            pg_catalog.col_description(mvc.oid, mva.attnum) AS column_comment,
            COALESCE(mvbt.typname, mvt.typname) AS udt_name,
            'NO' AS is_pk,
            \(identityProjection) AS identity_kind,
            \(generatedProjection) AS generated_kind,
            COALESCE(mvbtn.nspname, mvtn.nspname) AS udt_schema,
            NULL::text AS generation_expression,
            NULL::text AS declared_type,
            CASE WHEN mvt.typtype = 'd' THEN mvt.typname END AS domain_name,
            NULL::text AS identity_start,
            NULL::text AS identity_increment,
            \(source.ordinalPosition) AS ordinal_position
        \(source.relation(schemaLiteral: schemaLiteral, table: table))
        """
    }
}

nonisolated struct PostgreSQLColumnSpelling: Equatable {
    let defaultValue: String?
    let generationExpression: String?
    let declaredType: String?
}

/// One column's clauses as the server spells them, read under a narrowed `search_path`.
nonisolated struct PostgreSQLCatalogColumnDDL: Equatable {
    let typeSpelling: String
    let defaultExpression: String?
    let generationExpression: String?
    let collation: String?

    /// `sequenceReferences` is nil when the column read could not pair its sequence arrays. A default
    /// with no qualified spelling falls back to the text `information_schema` reports under the
    /// table's own `search_path`, where a sequence beside the table is already relative, so an
    /// unreadable pairing costs the qualified names of everything else and nothing worse.
    init(
        typeSpelling: String,
        expression: String?,
        isGenerated: Bool,
        sequenceReferences: [PostgreSQLSequenceReference]?,
        standardConformingStrings: Bool?,
        collation: String?
    ) {
        self.typeSpelling = typeSpelling
        self.generationExpression = isGenerated ? expression : nil
        self.collation = collation
        guard !isGenerated, let expression, let sequenceReferences else {
            self.defaultExpression = nil
            return
        }
        self.defaultExpression = PostgreSQLSequenceReference.relativize(
            expression,
            references: sequenceReferences,
            standardConformingStrings: standardConformingStrings
        )
    }
}
