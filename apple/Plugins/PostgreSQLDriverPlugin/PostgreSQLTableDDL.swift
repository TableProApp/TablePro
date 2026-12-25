//
//  PostgreSQLTableDDL.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPostgreSQLCore

// What a table's CREATE statement says outside its column list. The table listing hides the partitions of a
// partitioned table, so the parent's script creates them, with what each holds of its own: without them a restore has
// nowhere to put a row, and a partition's own check, key, default and index would be lost.
nonisolated enum PostgreSQLTableDDL {
    struct Shape: Equatable {
        var isUnlogged = false
        var partitionKey: String?
        var partitionOf: String?
        var partitionBound: String?
        var partitionElements: [String] = []
        // `fillfactor='70'`, as pg_dump writes a table's WITH list.
        var storageParameters: String?
        // `app.parent, app.other`, the parents of an inheritance child in the order its INHERITS names them.
        var inheritsFrom: String?
    }

    // The table's own storage parameters, each value quoted as pg_dump quotes it.
    static let storageParametersColumn = """
        (SELECT pg_catalog.string_agg(o.option_name || '=' || pg_catalog.quote_literal(o.option_value), ', ')
                    FROM pg_catalog.pg_options_to_table(c.reloptions) o)
        """

    struct Partition: Equatable {
        let name: String
        let parent: String
        let bound: String
        let partitionKey: String?
        let isUnlogged: Bool
        var foreignServer: String?
        var foreignOptions: String?
        var elements: [String] = []
    }

    enum PartitionScope {
        case below
        case itself
    }

    // `relispartition`, `relpartbound` and `pg_get_partkeydef` are PostgreSQL 10.
    static func shapeQuery(schema: String, table: String, capabilities: PostgreSQLCapabilities) -> String {
        let partitionColumns = capabilities.hasDeclarativePartitioning ? """
            CASE WHEN c.relkind = 'p' THEN pg_catalog.pg_get_partkeydef(c.oid) END,
                   CASE WHEN c.relispartition THEN pg_catalog.pg_get_expr(c.relpartbound, c.oid) END,
                   CASE WHEN c.relispartition THEN (
                       SELECT pg_catalog.quote_ident(pn.nspname) || '.' || pg_catalog.quote_ident(p.relname)
                       FROM pg_catalog.pg_inherits i
                       JOIN pg_catalog.pg_class p ON p.oid = i.inhparent
                       JOIN pg_catalog.pg_namespace pn ON pn.oid = p.relnamespace
                       WHERE i.inhrelid = c.oid
                       LIMIT 1) END
            """ : "NULL::text, NULL::text, NULL::text"
        let notPartition = capabilities.hasDeclarativePartitioning ? " AND NOT c.relispartition" : ""
        return """
            SELECT c.relpersistence::text,
                   \(partitionColumns),
                   \(storageParametersColumn),
                   (SELECT pg_catalog.string_agg(
                               pg_catalog.quote_ident(pn.nspname) || '.' || pg_catalog.quote_ident(p.relname),
                               ', ' ORDER BY i.inhseqno)
                    FROM pg_catalog.pg_inherits i
                    JOIN pg_catalog.pg_class p ON p.oid = i.inhparent
                    JOIN pg_catalog.pg_namespace pn ON pn.oid = p.relnamespace
                    WHERE i.inhrelid = c.oid\(notPartition))
            FROM pg_catalog.pg_class c
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
              AND n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
            """
    }

    // Every partition below the table, a parent before its own partitions, foreign table partitions with their server
    // and options.
    static func partitionTreeQuery(schema: String, table: String) -> String {
        """
            \(partitionRelations(schema: schema, table: table, scope: .below))
            SELECT pg_catalog.quote_ident(cn.nspname) || '.' || pg_catalog.quote_ident(c.relname),
                   pg_catalog.quote_ident(pn.nspname) || '.' || pg_catalog.quote_ident(p.relname),
                   pg_catalog.pg_get_expr(c.relpartbound, c.oid),
                   CASE WHEN c.relkind = 'p' THEN pg_catalog.pg_get_partkeydef(c.oid) END,
                   c.relpersistence::text,
                   pg_catalog.quote_ident(fs.srvname),
                   (SELECT pg_catalog.string_agg(
                               pg_catalog.quote_ident(o.option_name) || ' ' || pg_catalog.quote_literal(o.option_value),
                               ', ')
                    FROM pg_catalog.pg_options_to_table(ft.ftoptions) o)
            FROM parts
            JOIN pg_catalog.pg_class c ON c.oid = parts.relid
            JOIN pg_catalog.pg_namespace cn ON cn.oid = c.relnamespace
            JOIN pg_catalog.pg_class p ON p.oid = parts.parent
            JOIN pg_catalog.pg_namespace pn ON pn.oid = p.relnamespace
            LEFT JOIN pg_catalog.pg_foreign_table ft ON ft.ftrelid = c.oid AND c.relkind = 'f'
            LEFT JOIN pg_catalog.pg_foreign_server fs ON fs.oid = ft.ftserver
            WHERE c.relispartition
              AND c.relkind IN ('r', 'p', 'f')
            ORDER BY parts.depth, cn.nspname, c.relname
            """
    }

    // What a partition holds of its own, as `PARTITION OF` element list entries: a default or NOT NULL its parent's
    // column lacks, and a key or check it declares itself. The server copies the parent's into every new partition.
    static func partitionElementsQuery(
        schema: String,
        table: String,
        scope: PartitionScope,
        capabilities: PostgreSQLCapabilities
    ) -> String {
        let notGenerated = capabilities.hasGeneratedColumns ? "a.attgenerated = ''" : "true"
        let ownDefault = """
            d.oid IS NOT NULL AND (pd.oid IS NULL
                OR pg_catalog.pg_get_expr(d.adbin, d.adrelid) IS DISTINCT FROM pg_catalog.pg_get_expr(pd.adbin, pd.adrelid))
            """
        return """
            \(partitionRelations(schema: schema, table: table, scope: scope))
            SELECT pg_catalog.quote_ident(cn.nspname) || '.' || pg_catalog.quote_ident(c.relname), elements.element
            FROM (
                SELECT parts.relid, parts.depth, 0 AS kind, a.attnum::int AS position,
                       pg_catalog.quote_ident(a.attname) || ' WITH OPTIONS'
                           || CASE WHEN \(ownDefault) THEN ' DEFAULT ' || pg_catalog.pg_get_expr(d.adbin, d.adrelid) ELSE '' END
                           || CASE WHEN a.attnotnull AND NOT pa.attnotnull THEN ' NOT NULL' ELSE '' END AS element
                FROM parts
                JOIN pg_catalog.pg_attribute a ON a.attrelid = parts.relid AND a.attnum > 0 AND NOT a.attisdropped
                JOIN pg_catalog.pg_attribute pa
                    ON pa.attrelid = parts.parent AND pa.attname = a.attname AND NOT pa.attisdropped
                LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
                LEFT JOIN pg_catalog.pg_attrdef pd ON pd.adrelid = pa.attrelid AND pd.adnum = pa.attnum
                WHERE \(notGenerated)
                  AND ((\(ownDefault)) OR (a.attnotnull AND NOT pa.attnotnull))
                UNION ALL
                SELECT parts.relid, parts.depth, 1,
                       CASE con.contype WHEN 'p' THEN 0 WHEN 'u' THEN 1 WHEN 'c' THEN 2 ELSE 3 END,
                       'CONSTRAINT ' || pg_catalog.quote_ident(con.conname) || ' '
                           || pg_catalog.pg_get_constraintdef(con.oid, true)
                FROM parts
                JOIN pg_catalog.pg_constraint con ON con.conrelid = parts.relid
                WHERE con.contype IN ('p', 'u', 'c', 'x')
                  AND con.conislocal
                  AND con.coninhcount = 0
            ) AS elements
            JOIN pg_catalog.pg_class c ON c.oid = elements.relid
            JOIN pg_catalog.pg_namespace cn ON cn.oid = c.relnamespace
            ORDER BY elements.depth, cn.nspname, c.relname, elements.kind, elements.position, elements.element
            """
    }

    // An index a partition has of its own: no parent index it is attached to, and no constraint of the partition's
    // behind it, which the element list already declares.
    static func partitionIndexesQuery(schema: String, table: String) -> String {
        """
            \(partitionRelations(schema: schema, table: table, scope: .below))
            SELECT pg_catalog.pg_get_indexdef(i.indexrelid)
            FROM parts
            JOIN pg_catalog.pg_index i ON i.indrelid = parts.relid
            JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid
            JOIN pg_catalog.pg_class c ON c.oid = parts.relid
            JOIN pg_catalog.pg_namespace cn ON cn.oid = c.relnamespace
            WHERE i.indisvalid
              AND NOT EXISTS (
                  SELECT 1 FROM pg_catalog.pg_inherits ih WHERE ih.inhrelid = i.indexrelid)
              AND NOT EXISTS (
                  SELECT 1 FROM pg_catalog.pg_constraint con
                  WHERE con.conrelid = parts.relid AND con.conindid = i.indexrelid AND con.contype IN ('p', 'u', 'x'))
            ORDER BY parts.depth, cn.nspname, c.relname, ic.relname
            """
    }

    // Rows are the partition, then what `PostgreSQLCommentStatements.catalogQuery` projects. A foreign table partition
    // is not created, so its comments are left out too.
    static func partitionCommentsQuery(schema: String, table: String) -> String {
        """
            \(partitionRelations(schema: schema, table: table, scope: .below))
            SELECT target, relkind, attname, description
            FROM (
                SELECT pg_catalog.quote_ident(cn.nspname) || '.' || pg_catalog.quote_ident(c.relname) AS target,
                       parts.depth, c.relkind::text AS relkind, NULL::text AS attname,
                       pg_catalog.obj_description(c.oid, 'pg_class') AS description, 0 AS attnum
                FROM parts
                JOIN pg_catalog.pg_class c ON c.oid = parts.relid
                JOIN pg_catalog.pg_namespace cn ON cn.oid = c.relnamespace
                WHERE c.relkind <> 'f'
                  AND pg_catalog.obj_description(c.oid, 'pg_class') IS NOT NULL
                UNION ALL
                SELECT pg_catalog.quote_ident(cn.nspname) || '.' || pg_catalog.quote_ident(c.relname),
                       parts.depth, c.relkind::text, a.attname::text,
                       pg_catalog.col_description(c.oid, a.attnum), a.attnum::int
                FROM parts
                JOIN pg_catalog.pg_class c ON c.oid = parts.relid
                JOIN pg_catalog.pg_namespace cn ON cn.oid = c.relnamespace
                JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
                WHERE c.relkind <> 'f'
                  AND pg_catalog.col_description(c.oid, a.attnum) IS NOT NULL
            ) AS partition_comments
            ORDER BY depth, target, attnum
            """
    }

    // What pg_dump writes for a table beyond its CREATE, constraints and indexes, in its order: column statistics
    // targets and storage, the replica identity, row-level security and its policies, rules and their firing mode,
    // and the comments on its constraints and valid indexes. All of it reads the same after the rows, where a dump
    // runs it. A foreign key's comment is left out: the key is added later still. `table` nil reads the whole schema,
    // relname last.
    static func postDataQuery(schema: String, table: String?, capabilities: PostgreSQLCapabilities) -> String {
        let relation = "pg_catalog.quote_ident(n.nspname) || '.' || pg_catalog.quote_ident(c.relname)"
        let filter = "n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))"
            + (table.map { " AND c.relname = \(PostgreSQLObjectQueries.quoteLiteral($0))" } ?? "")
        let from = """
            FROM pg_catalog.pg_class c
                JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            """
        var parts = [
            """
                SELECT c.relname, 1 AS step, a.attnum::int AS position,
                       'ALTER TABLE ONLY ' || \(relation) || ' ALTER COLUMN ' || pg_catalog.quote_ident(a.attname)
                           || ' SET STATISTICS ' || a.attstattarget AS statement
                \(from)
                JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
                WHERE \(filter) AND c.relkind IN ('r', 'p', 'm') AND a.attstattarget >= 0
            """,
            """
                SELECT c.relname, 2, a.attnum::int,
                       'ALTER TABLE ONLY ' || \(relation) || ' ALTER COLUMN ' || pg_catalog.quote_ident(a.attname)
                           || ' SET STORAGE ' || CASE a.attstorage WHEN 'p' THEN 'PLAIN' WHEN 'e' THEN 'EXTERNAL'
                                                 WHEN 'm' THEN 'MAIN' ELSE 'EXTENDED' END
                \(from)
                JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
                JOIN pg_catalog.pg_type t ON t.oid = a.atttypid
                WHERE \(filter) AND c.relkind IN ('r', 'p', 'm') AND a.attstorage <> t.typstorage
            """,
            """
                SELECT c.relname, 7, 0, pg_catalog.pg_get_ruledef(r.oid)
                \(from)
                JOIN pg_catalog.pg_rewrite r ON r.ev_class = c.oid AND r.rulename <> '_RETURN'
                WHERE \(filter)
            """,
            // A rule keeps its firing mode, as pg_dump writes it after the rule.
            """
                SELECT c.relname, 7, 1,
                       'ALTER TABLE ' || \(relation) || CASE r.ev_enabled WHEN 'D' THEN ' DISABLE RULE '
                           WHEN 'R' THEN ' ENABLE REPLICA RULE ' ELSE ' ENABLE ALWAYS RULE ' END
                           || pg_catalog.quote_ident(r.rulename)
                \(from)
                JOIN pg_catalog.pg_rewrite r ON r.ev_class = c.oid AND r.rulename <> '_RETURN'
                WHERE \(filter) AND r.ev_enabled IN ('D', 'R', 'A')
            """,
            """
                SELECT c.relname, 8, 0,
                       'COMMENT ON CONSTRAINT ' || pg_catalog.quote_ident(con.conname) || ' ON ' || \(relation)
                           || ' IS ' || pg_catalog.quote_literal(d.description)
                \(from)
                JOIN pg_catalog.pg_constraint con ON con.conrelid = c.oid AND con.contype IN ('p', 'u', 'c', 'x')
                JOIN pg_catalog.pg_description d
                    ON d.objoid = con.oid AND d.classoid = 'pg_catalog.pg_constraint'::pg_catalog.regclass
                WHERE \(filter)
            """,
            """
                SELECT c.relname, 9, 0,
                       'COMMENT ON INDEX ' || pg_catalog.quote_ident(n.nspname) || '.' || pg_catalog.quote_ident(ic.relname)
                           || ' IS ' || pg_catalog.quote_literal(d.description)
                \(from)
                JOIN pg_catalog.pg_index i ON i.indrelid = c.oid AND i.indisvalid
                JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid
                JOIN pg_catalog.pg_description d ON d.objoid = ic.oid AND d.objsubid = 0
                    AND d.classoid = 'pg_catalog.pg_class'::pg_catalog.regclass
                WHERE \(filter)
            """
        ]
        if capabilities.hasReplicaIdentity {
            parts.append("""
                SELECT c.relname, 3, 0,
                       'ALTER TABLE ONLY ' || \(relation) || ' REPLICA IDENTITY '
                           || CASE c.relreplident WHEN 'f' THEN 'FULL' ELSE 'NOTHING' END
                \(from)
                WHERE \(filter) AND c.relkind IN ('r', 'p') AND c.relreplident IN ('f', 'n')
            """)
            parts.append("""
                SELECT c.relname, 3, 0,
                       'ALTER TABLE ONLY ' || \(relation) || ' REPLICA IDENTITY USING INDEX ' || pg_catalog.quote_ident(ic.relname)
                \(from)
                JOIN pg_catalog.pg_index i ON i.indrelid = c.oid AND i.indisreplident
                JOIN pg_catalog.pg_class ic ON ic.oid = i.indexrelid
                WHERE \(filter) AND c.relreplident = 'i'
            """)
        }
        if capabilities.hasRowSecurity {
            let restrictive = capabilities.hasRestrictivePolicies
                ? "CASE WHEN pol.polpermissive THEN '' ELSE ' AS RESTRICTIVE' END" : "''"
            parts.append("""
                SELECT c.relname, 4, 0, 'ALTER TABLE ' || \(relation) || ' ENABLE ROW LEVEL SECURITY'
                \(from)
                WHERE \(filter) AND c.relrowsecurity
            """)
            parts.append("""
                SELECT c.relname, 5, 0, 'ALTER TABLE ' || \(relation) || ' FORCE ROW LEVEL SECURITY'
                \(from)
                WHERE \(filter) AND c.relforcerowsecurity
            """)
            parts.append("""
                SELECT c.relname, 6, 0,
                       'CREATE POLICY ' || pg_catalog.quote_ident(pol.polname) || ' ON ' || \(relation)
                           || \(restrictive)
                           || CASE pol.polcmd WHEN 'r' THEN ' FOR SELECT' WHEN 'a' THEN ' FOR INSERT'
                                  WHEN 'w' THEN ' FOR UPDATE' WHEN 'd' THEN ' FOR DELETE' ELSE '' END
                           || CASE WHEN pol.polroles = '{0}' THEN '' ELSE ' TO ' || (
                                  SELECT pg_catalog.string_agg(
                                      CASE WHEN r.role = 0 THEN 'PUBLIC'
                                           ELSE pg_catalog.quote_ident(pg_catalog.pg_get_userbyid(r.role)) END, ', ')
                                  FROM pg_catalog.unnest(pol.polroles) AS r(role)) END
                           || COALESCE(' USING (' || pg_catalog.pg_get_expr(pol.polqual, pol.polrelid) || ')', '')
                           || COALESCE(' WITH CHECK (' || pg_catalog.pg_get_expr(pol.polwithcheck, pol.polrelid) || ')', '')
                \(from)
                JOIN pg_catalog.pg_policy pol ON pol.polrelid = c.oid
                WHERE \(filter)
            """)
        }
        return """
            SELECT post.statement, post.relname
            FROM (
            \(parts.joined(separator: "\n    UNION ALL\n"))
            ) AS post
            ORDER BY post.relname, post.step, post.position, post.statement
            """
    }

    // The table's own foreign keys as pg_dump adds them after the rows: ONLY, except on a partitioned table, whose
    // keys reach its partitions. A partition's key cloned from its parent comes with the parent's.
    static func foreignKeyStatementsQuery(schema: String, table: String) -> String {
        """
            SELECT 'ALTER TABLE ' || CASE WHEN c.relkind = 'p' THEN '' ELSE 'ONLY ' END
                   || pg_catalog.quote_ident(n.nspname) || '.' || pg_catalog.quote_ident(c.relname)
                   || ' ADD CONSTRAINT ' || pg_catalog.quote_ident(con.conname) || ' '
                   || pg_catalog.pg_get_constraintdef(con.oid, true)
            FROM pg_catalog.pg_constraint con
            JOIN pg_catalog.pg_class c ON c.oid = con.conrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
              AND n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
              AND con.contype = 'f'
              AND con.conislocal
            ORDER BY con.conname
            """
    }

    // A foreign key's comment, written once the key exists.
    static func foreignKeyCommentsQuery(schema: String, table: String) -> String {
        """
            SELECT 'COMMENT ON CONSTRAINT ' || pg_catalog.quote_ident(con.conname) || ' ON '
                   || pg_catalog.quote_ident(n.nspname) || '.' || pg_catalog.quote_ident(c.relname)
                   || ' IS ' || pg_catalog.quote_literal(d.description)
            FROM pg_catalog.pg_constraint con
            JOIN pg_catalog.pg_class c ON c.oid = con.conrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_catalog.pg_description d
                ON d.objoid = con.oid AND d.classoid = 'pg_catalog.pg_constraint'::pg_catalog.regclass
            WHERE c.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
              AND n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))
              AND con.contype = 'f'
              AND con.conislocal
            ORDER BY con.conname
            """
    }

    static func partitionRelations(schema: String, table: String, scope: PartitionScope) -> String {
        let nameLiteral = PostgreSQLObjectQueries.quoteLiteral(table)
        let schemaLiteral = PostgreSQLObjectQueries.quoteLiteral(schema)
        switch scope {
        case .below:
            return """
                WITH RECURSIVE parts AS (
                    SELECT i.inhrelid AS relid, i.inhparent AS parent, 1 AS depth
                    FROM pg_catalog.pg_inherits i
                    JOIN pg_catalog.pg_class root ON root.oid = i.inhparent
                    JOIN pg_catalog.pg_namespace rn ON rn.oid = root.relnamespace
                    WHERE root.relname = \(nameLiteral)
                      AND rn.nspname = \(schemaLiteral)
                      AND root.relkind = 'p'
                    UNION ALL
                    SELECT i.inhrelid, i.inhparent, parts.depth + 1
                    FROM pg_catalog.pg_inherits i
                    JOIN parts ON parts.relid = i.inhparent
                )
                """
        case .itself:
            return """
                WITH parts AS (
                    SELECT c.oid AS relid, i.inhparent AS parent, 0 AS depth
                    FROM pg_catalog.pg_class c
                    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                    JOIN pg_catalog.pg_inherits i ON i.inhrelid = c.oid
                    WHERE c.relname = \(nameLiteral)
                      AND n.nspname = \(schemaLiteral)
                      AND c.relispartition
                )
                """
        }
    }

    // Rows from `partitionElementsQuery`, by the partition's qualified name.
    static func elementsByPartition(_ rows: [[String?]]) -> [String: [String]] {
        var grouped: [String: [String]] = [:]
        for row in rows {
            guard row.count >= 2, let name = row[0], let element = row[1], !element.isEmpty else { continue }
            grouped[name, default: []].append(element)
        }
        return grouped
    }

    static func partitionComments(_ rows: [[String?]]) -> [String] {
        rows.compactMap { row in
            guard let target = row.first ?? nil, !target.isEmpty else { return nil }
            return PostgreSQLCommentStatements.statement(target: target, row: Array(row.dropFirst()))
        }
    }

    // A server that reports version 10 without these catalog functions fails the read; the table is then plain.
    static func shape(fromRows rows: [[String?]]?) -> Shape {
        rows?.first.map(shape(from:)) ?? Shape()
    }

    static func shape(from row: [String?]) -> Shape {
        func text(_ index: Int) -> String? {
            guard row.indices.contains(index), let value = row[index], !value.isEmpty else { return nil }
            return value
        }
        return Shape(
            isUnlogged: text(0) == "u",
            partitionKey: text(1),
            partitionOf: text(3),
            partitionBound: text(2),
            storageParameters: text(4),
            inheritsFrom: text(5)
        )
    }

    static func partition(from row: [String?]) -> Partition? {
        guard row.count >= 5,
              let name = row[0], !name.isEmpty,
              let parent = row[1], !parent.isEmpty,
              let bound = row[2], !bound.isEmpty
        else { return nil }
        let key = row[3].flatMap { $0.isEmpty ? nil : $0 }
        func text(_ index: Int) -> String? {
            guard row.indices.contains(index), let value = row[index], !value.isEmpty else { return nil }
            return value
        }
        return Partition(
            name: name,
            parent: parent,
            bound: bound,
            partitionKey: key,
            isUnlogged: row[4] == "u",
            foreignServer: text(5),
            foreignOptions: text(6)
        )
    }

    static func createTable(name: String, definitions: [String], shape: Shape) -> String {
        let partitionBy = shape.partitionKey.map { " PARTITION BY \($0)" } ?? ""
        let with = shape.storageParameters.map { " WITH (\($0))" } ?? ""
        if let parent = shape.partitionOf, let bound = shape.partitionBound {
            let isUnlogged = shape.isUnlogged && shape.partitionKey == nil
            let elements = elementList(shape.partitionElements)
            return "\(keyword(isUnlogged: isUnlogged)) \(name) PARTITION OF \(parent)\(elements) \(bound)\(partitionBy)\(with);"
        }
        // PostgreSQL 18 refuses an unlogged partitioned table, and before it the flag did nothing on the parent.
        let isUnlogged = shape.isUnlogged && shape.partitionKey == nil
        let inherits = shape.inheritsFrom.map { " INHERITS (\($0))" } ?? ""
        let columns = definitions.isEmpty ? "" : "\n  " + definitions.joined(separator: ",\n  ")
        return "\(keyword(isUnlogged: isUnlogged)) \(name) (\(columns)\n)\(inherits)\(partitionBy)\(with);"
    }

    // A foreign table partition is written as a comment. The export reads its rows through the parent, and replayed
    // into a partition on that server they would be written to the remote table a second time.
    static func createPartition(_ partition: Partition) -> String {
        if let server = partition.foreignServer {
            let options = partition.foreignOptions.map { " OPTIONS (\($0))" } ?? ""
            let statement = "CREATE FOREIGN TABLE \(partition.name) PARTITION OF \(partition.parent)"
                + "\(elementList(partition.elements)) \(partition.bound) SERVER \(server)\(options);"
            let note = "\(partition.name) is a foreign table partition on server \(server), left out so a restore writes"
                + " nothing\nto that server. Rows exported for it have no partition until it is created:\n"
            // Every line break the server's lexer ends a comment at, a carriage return included, starts a new comment.
            return (note + statement).components(separatedBy: .newlines).map { "-- " + $0 }.joined(separator: "\n")
        }
        return createTable(
            name: partition.name,
            definitions: [],
            shape: Shape(
                isUnlogged: partition.isUnlogged,
                partitionKey: partition.partitionKey,
                partitionOf: partition.parent,
                partitionBound: partition.bound,
                partitionElements: partition.elements
            )
        )
    }

    // `afterCreate` runs before the partitions are created, so they take what it sets on the parent. A partition's own
    // indexes and comments follow every partition, since one may name a partition created later.
    static func script(
        name: String,
        definitions: [String],
        shape: Shape,
        partitions: [Partition],
        afterCreate: [String] = [],
        partitionIndexes: [String] = [],
        partitionComments: [String] = []
    ) -> String {
        let indexes = partitionIndexes.map { indexCoveringPartitions($0) + ";" }
        let comments = partitionComments.map { $0 + ";" }
        return ([createTable(name: name, definitions: definitions, shape: shape)] + afterCreate
            + partitions.map(createPartition) + indexes + comments)
            .joined(separator: "\n\n")
    }

    // An inheritance child of the schema with one parent per row, in INHERITS order, the child's name last. A partition
    // is created by its parent's script, so it is not listed.
    static func parentsQuery(schema: String, capabilities: PostgreSQLCapabilities) -> String {
        let notPartition = capabilities.hasDeclarativePartitioning ? "\n              AND NOT c.relispartition" : ""
        return """
            SELECT pn.nspname, p.relname, c.relname
            FROM pg_catalog.pg_inherits i
            JOIN pg_catalog.pg_class c ON c.oid = i.inhrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_catalog.pg_class p ON p.oid = i.inhparent
            JOIN pg_catalog.pg_namespace pn ON pn.oid = p.relnamespace
            WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))\(notPartition)
            ORDER BY c.relname, i.inhseqno
            """
    }

    // Every table below each table of the schema, at any depth and in any schema, one per row, the table's name last.
    // A partitioned table's partitions are created by its own script, so it is not a root here.
    static func descendantsQuery(schema: String, capabilities: PostgreSQLCapabilities) -> String {
        let notPartition = capabilities.hasDeclarativePartitioning ? " AND p.relkind <> 'p'" : ""
        return """
            WITH RECURSIVE below AS (
                SELECT p.oid AS root, i.inhrelid AS relid
                FROM pg_catalog.pg_class p
                JOIN pg_catalog.pg_namespace n ON n.oid = p.relnamespace
                JOIN pg_catalog.pg_inherits i ON i.inhparent = p.oid
                WHERE n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))\(notPartition)
                UNION
                SELECT below.root, i.inhrelid
                FROM below
                JOIN pg_catalog.pg_inherits i ON i.inhparent = below.relid
            )
            SELECT cn.nspname, c.relname, p.relname
            FROM below
            JOIN pg_catalog.pg_class c ON c.oid = below.relid
            JOIN pg_catalog.pg_namespace cn ON cn.oid = c.relnamespace
            JOIN pg_catalog.pg_class p ON p.oid = below.root
            ORDER BY p.relname, cn.nspname, c.relname
            """
    }

    // MARK: - Columns

    // A row of `PostgreSQLSchemaQueries.tableDDLColumnsQuery`.
    struct Column: Equatable {
        let definition: String
        let name: String?
        let isLocal: Bool
        // What `SET DEFAULT` takes, `NULL` included.
        let separateDefault: String?
        let hasOwnNotNull: Bool
        // What `SET EXPRESSION AS` takes, where the child's generation expression is not its parent's.
        let changedGeneration: String?
        // A default the definition leaves out because it reads the table's own identity sequence.
        let identityDefault: String?
        let isNotNullNoInherit: Bool
        // `CONSTRAINT name ` where the not-null constraint's name is not the default one.
        let notNullName: String?

        init(definition: String, name: String? = nil, isLocal: Bool = true, separateDefault: String? = nil,
             hasOwnNotNull: Bool = false, changedGeneration: String? = nil, identityDefault: String? = nil,
             isNotNullNoInherit: Bool = false, notNullName: String? = nil) {
            self.definition = definition
            self.name = name
            self.isLocal = isLocal
            self.separateDefault = separateDefault
            self.hasOwnNotNull = hasOwnNotNull
            self.changedGeneration = changedGeneration
            self.identityDefault = identityDefault
            self.isNotNullNoInherit = isNotNullNoInherit
            self.notNullName = notNullName
        }

        init?(row: [String?]) {
            guard let definition = row.first ?? nil, !definition.isEmpty else { return nil }
            func text(_ index: Int) -> String? {
                guard row.indices.contains(index), let value = row[index], !value.isEmpty else { return nil }
                return value
            }
            // A row without the inheritance columns reads as a column of the table's own.
            self.init(
                definition: definition,
                name: text(2),
                isLocal: text(3).map(PostgreSQLCatalogBoolean.isTrue) ?? true,
                separateDefault: text(4),
                hasOwnNotNull: PostgreSQLCatalogBoolean.isTrue(text(5)),
                changedGeneration: text(6),
                identityDefault: text(7),
                isNotNullNoInherit: PostgreSQLCatalogBoolean.isTrue(text(8)),
                notNullName: text(9)
            )
        }
    }

    // An inheritance child lists only the columns it declares, as pg_dump's dumpTableSchema does: one it only inherits
    // would turn local on replay. What such a column has of its own follows the CREATE: NOT NULL (a table constraint
    // inside it from 18, as pg_dump 18 writes it), its default (dumpAttrDef) and a generation expression it changed,
    // which the rows a dump loads are computed by. A table with no parents lists every column.
    static func columnDefinitions(
        _ columns: [Column],
        table: String,
        shape: Shape,
        capabilities: PostgreSQLCapabilities
    ) -> (definitions: [String], afterCreate: [String]) {
        guard shape.inheritsFrom != nil else { return (columns.map(\.definition), []) }
        var definitions: [String] = []
        var notNull: [String] = []
        var defaults: [String] = []
        var expressions: [String] = []
        for column in columns {
            guard !column.isLocal, let name = column.name else {
                definitions.append(column.definition)
                continue
            }
            let quoted = PostgreSQLObjectQueries.quoteIdentifier(name)
            if column.hasOwnNotNull {
                if capabilities.hasNotNullConstraints {
                    definitions.append(
                        (column.notNullName ?? "") + "NOT NULL \(quoted)" + (column.isNotNullNoInherit ? " NO INHERIT" : "")
                    )
                } else {
                    notNull.append("ALTER TABLE ONLY \(table) ALTER COLUMN \(quoted) SET NOT NULL;")
                }
            }
            if let value = column.separateDefault {
                defaults.append("ALTER TABLE ONLY \(table) ALTER COLUMN \(quoted) SET DEFAULT \(value);")
            }
            if let expression = column.changedGeneration {
                expressions.append("ALTER TABLE \(table) ALTER COLUMN \(quoted) SET EXPRESSION AS (\(expression));")
            }
        }
        return (definitions, notNull + defaults + expressions)
    }

    // A default that reads the table's own identity sequence, set once the identity statement created it and before
    // any row or partition, as pg_dump breaks that loop with a separate default.
    static func identityDefaults(_ columns: [Column], table: String) -> [String] {
        columns.compactMap { column in
            guard let name = column.name, let value = column.identityDefault else { return nil }
            return "ALTER TABLE \(table) ALTER COLUMN \(PostgreSQLObjectQueries.quoteIdentifier(name)) SET DEFAULT \(value);"
        }
    }

    // MARK: - Identity

    // An identity column's own sequence, as pg_dump's dumpSequence writes it after the table: the CREATE names no
    // sequence, so a replay would choose the name, which the sequence's grants then miss, and reset its options.
    // `table` nil reads the whole schema, relname last.
    static func identityQuery(schema: String, table: String?) -> String {
        let filter = "n.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))"
            + (table.map { " AND c.relname = \(PostgreSQLObjectQueries.quoteLiteral($0))" } ?? "")
        return """
            SELECT a.attname::text,
                   a.attidentity::text,
                   pg_catalog.quote_ident(sn.nspname) || '.' || pg_catalog.quote_ident(s.relname),
                   pg_catalog.format_type(ps.seqtypid, NULL),
                   ps.seqstart, ps.seqincrement, ps.seqmax, ps.seqmin, ps.seqcache, ps.seqcycle,
                   s.relpersistence::text,
                   c.relpersistence::text,
                   CASE WHEN pg_catalog.has_sequence_privilege(s.oid, 'SELECT,USAGE')
                        THEN pg_catalog.pg_sequence_last_value(s.oid) END,
                   pg_catalog.has_sequence_privilege(s.oid, 'SELECT'),
                   sn.nspname,
                   s.relname,
                   c.relname
            FROM pg_catalog.pg_class c
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
            JOIN pg_catalog.pg_depend dep
                ON dep.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass
                AND dep.refobjid = c.oid
                AND dep.refobjsubid = a.attnum
                AND dep.classid = 'pg_catalog.pg_class'::pg_catalog.regclass
                AND dep.deptype = 'i'
            JOIN pg_catalog.pg_class s ON s.oid = dep.objid AND s.relkind = 'S'
            JOIN pg_catalog.pg_namespace sn ON sn.oid = s.relnamespace
            JOIN pg_catalog.pg_sequence ps ON ps.seqrelid = s.oid
            WHERE \(filter)
              AND a.attidentity IN ('a', 'd')
            ORDER BY c.relname, a.attnum
            """
    }

    struct IdentitySequence: Equatable {
        let column: String
        let isAlways: Bool
        // Qualified and quoted.
        let sequence: String
        let type: String
        let start: Int64
        let increment: Int64
        let maxValue: Int64
        let minValue: Int64
        let cache: Int64
        let cycles: Bool
        // LOGGED or UNLOGGED, written only where the sequence's persistence is not its table's.
        let persistence: String?
        // NULL from `pg_sequence_last_value` before the first nextval and after a RESTART, so then read from the relation.
        var position: PostgreSQLSequencePosition?
        let needsPositionRead: Bool
        let sequenceSchema: String?
        let sequenceName: String?

        // Every number is parsed, so nothing but an integer reaches the statement.
        init?(row: [String?], capabilities: PostgreSQLCapabilities) {
            func text(_ index: Int) -> String? {
                guard row.indices.contains(index), let value = row[index], !value.isEmpty else { return nil }
                return value
            }
            guard let column = text(0),
                  let kind = text(1), kind == "a" || kind == "d",
                  let sequence = text(2),
                  let start = text(4).flatMap({ Int64($0) }),
                  let increment = text(5).flatMap({ Int64($0) }),
                  let maxValue = text(6).flatMap({ Int64($0) }),
                  let minValue = text(7).flatMap({ Int64($0) }),
                  let cache = text(8).flatMap({ Int64($0) })
            else { return nil }
            self.column = column
            self.isAlways = kind == "a"
            self.sequence = sequence
            self.type = text(3) ?? "bigint"
            self.start = start
            self.increment = increment
            self.maxValue = maxValue
            self.minValue = minValue
            self.cache = cache
            self.cycles = PostgreSQLCatalogBoolean.isTrue(text(9))
            // Before 15 every sequence is logged, an unlogged table's included, and the syntax does not exist.
            let own = text(10)
            if capabilities.hasUnloggedSequences, let own, own != text(11), own == "u" || own == "p" {
                self.persistence = own == "u" ? "UNLOGGED" : "LOGGED"
            } else {
                self.persistence = nil
            }
            self.position = text(12).flatMap { Int64($0) }.map { PostgreSQLSequencePosition(lastValue: $0, isCalled: true) }
            self.sequenceSchema = text(14)
            self.sequenceName = text(15)
            self.needsPositionRead = position == nil && PostgreSQLCatalogBoolean.isTrue(text(13))
                && sequenceSchema != nil && sequenceName != nil
        }

        // Inside the identity clause, so the position is set in the step that creates the sequence.
        private var restart: Int64? {
            guard let position, position.isCalled || position.lastValue != start else { return nil }
            return position.nextValue(increment: increment, minValue: minValue, maxValue: maxValue, cycles: cycles)
        }

        // The type's own bounds in the sequence's direction, which pg_dump writes as NO MINVALUE and NO MAXVALUE.
        private var defaultBounds: (min: Int64, max: Int64)? {
            let ascending = increment >= 0
            switch type {
            case "smallint": return ascending ? (1, Int64(Int16.max)) : (Int64(Int16.min), -1)
            case "integer": return ascending ? (1, Int64(Int32.max)) : (Int64(Int32.min), -1)
            case "bigint": return ascending ? (1, Int64.max) : (Int64.min, -1)
            default: return nil
            }
        }

        func statement(table: String) -> String {
            let bounds = defaultBounds
            var options = ["SEQUENCE NAME \(sequence)"]
            if let persistence { options.append(persistence) }
            options.append("START WITH \(start)")
            options.append("INCREMENT BY \(increment)")
            options.append(minValue == bounds?.min ? "NO MINVALUE" : "MINVALUE \(minValue)")
            options.append(maxValue == bounds?.max ? "NO MAXVALUE" : "MAXVALUE \(maxValue)")
            options.append("CACHE \(cache)")
            if cycles { options.append("CYCLE") }
            if let restart { options.append("RESTART WITH \(restart)") }
            let generated = isAlways ? "ALWAYS" : "BY DEFAULT"
            return "ALTER TABLE \(table) ALTER COLUMN \(PostgreSQLObjectQueries.quoteIdentifier(column))"
                + " ADD GENERATED \(generated) AS IDENTITY (\n  " + options.joined(separator: "\n  ") + "\n);"
        }
    }

    static func identityStatements(
        _ sequences: [IdentitySequence],
        table: String
    ) -> [String] {
        sequences.map { $0.statement(table: table) }
    }

    private static func elementList(_ elements: [String]) -> String {
        elements.isEmpty ? "" : " (\n  " + elements.joined(separator: ",\n  ") + "\n)"
    }

    // `pg_get_indexdef` writes ON ONLY for an index over a partitioned table, and replayed that builds nothing on the
    // partitions and leaves the index invalid. Without it the server builds each partition's index itself.
    static func indexCoveringPartitions(_ definition: String) -> String {
        guard let keyword = ["CREATE UNIQUE INDEX ", "CREATE INDEX "].first(where: { definition.hasPrefix($0) }) else {
            return definition
        }
        var index = definition.index(definition.startIndex, offsetBy: keyword.count)
        if index < definition.endIndex, definition[index] == "\"" {
            index = definition.index(after: index)
            while index < definition.endIndex {
                let next = definition.index(after: index)
                if definition[index] == "\"" {
                    guard next < definition.endIndex, definition[next] == "\"" else {
                        index = next
                        break
                    }
                    index = definition.index(after: next)
                } else {
                    index = next
                }
            }
        } else {
            index = definition[index...].firstIndex(of: " ") ?? definition.endIndex
        }
        let marker = " ON ONLY "
        guard definition[index...].hasPrefix(marker) else { return definition }
        let rest = definition[definition.index(index, offsetBy: marker.count)...]
        return String(definition[..<index]) + " ON " + String(rest)
    }

    private static func keyword(isUnlogged: Bool) -> String {
        isUnlogged ? "CREATE UNLOGGED TABLE" : "CREATE TABLE"
    }
}
