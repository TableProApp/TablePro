//
//  PostgreSQLSequenceQueries.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore

nonisolated struct PostgreSQLSequenceDefinition: Equatable, Sendable {
    let name: String
    let startValue: String?
    let minValue: String?
    let maxValue: String?
    let increment: String?
    let cycles: Bool
    let lastValue: String?
    let needsLastValueRead: Bool
    // From the relation itself, where `lastValue` read NULL.
    var readPosition: PostgreSQLSequencePosition?
    var dataType: String?
    var cacheSize: String?
    var ownedByTable: String?
    var ownedByColumn: String?
    // 'a' for OWNED BY, 'i' for an identity column's own sequence.
    var ownerDependency: String?

    // Its table's DDL creates it under its name (ADD GENERATED ... SEQUENCE NAME), so nothing creates it ahead.
    var isIdentitySequence: Bool { ownerDependency == "i" }

    // `table`'s own identity sequence, which a default of that table may read too.
    func isIdentitySequence(of table: String) -> Bool {
        isIdentitySequence && ownedByTable?.utf8.elementsEqual(table.utf8) == true
    }

    // What an export writes for an identity sequence chosen on its own. Every line is a comment, a name's own line
    // breaks included, so nothing in it runs.
    func identityNote(schema: String) -> String? {
        guard isIdentitySequence, let ownedByTable, let ownedByColumn else { return nil }
        let sequence = PostgreSQLObjectQueries.qualifiedName(schema: schema, name: name)
        let column = PostgreSQLObjectQueries.qualifiedName(schema: schema, name: ownedByTable)
            + "." + PostgreSQLObjectQueries.quoteIdentifier(ownedByColumn)
        let note = "\(sequence) is the identity sequence of \(column); that table's DDL creates it."
        return note.components(separatedBy: .newlines).map { "-- " + $0 }.joined(separator: "\n")
    }

    func withPosition(_ position: PostgreSQLSequencePosition?) -> PostgreSQLSequenceDefinition {
        var read = PostgreSQLSequenceDefinition(
            name: name,
            startValue: startValue,
            minValue: minValue,
            maxValue: maxValue,
            increment: increment,
            cycles: cycles,
            lastValue: position.flatMap { $0.isCalled ? String($0.lastValue) : nil },
            needsLastValueRead: false
        )
        read.readPosition = position
        read.dataType = dataType
        read.cacheSize = cacheSize
        read.ownedByTable = ownedByTable
        read.ownedByColumn = ownedByColumn
        read.ownerDependency = ownerDependency
        return read
    }

    // Relative, because a copy recreates the sequence beside its table under the same name.
    var ddl: String {
        statements(target: PostgreSQLObjectQueries.quoteIdentifier(name), ownerSchema: nil)
    }

    // The sequence on its own, as the DDL tab shows it: qualified, with the column that owns it.
    func qualifiedDDL(schema: String) -> String {
        statements(target: PostgreSQLObjectQueries.qualifiedName(schema: schema, name: name), ownerSchema: schema)
    }

    // Qualified with no OWNED BY: one table's DDL creates its sequences before the table that OWNED BY names.
    func standaloneDDL(schema: String) -> String {
        statements(target: PostgreSQLObjectQueries.qualifiedName(schema: schema, name: name), ownerSchema: nil)
    }

    // The CREATE alone: an export sets the position itself, after a CREATE that may find the sequence there already.
    func exportDDL(schema: String) -> String {
        statements(
            target: PostgreSQLObjectQueries.qualifiedName(schema: schema, name: name), ownerSchema: nil, setsPosition: false
        )
    }

    var position: PostgreSQLSequencePosition? {
        readPosition ?? lastValue.flatMap { Int64($0) }.map { PostgreSQLSequencePosition(lastValue: $0, isCalled: true) }
    }

    // A position the sequence was created at sets nothing.
    var movedPosition: PostgreSQLSequencePosition? {
        guard let position else { return nil }
        let fresh = !position.isCalled && startValue.flatMap { Int64($0) } == position.lastValue
        return fresh ? nil : position
    }

    // A serial's sequence belongs to its column, written once the table exists.
    func ownedByStatement(schema: String) -> String? {
        guard ownerDependency == "a", let ownedByTable, let ownedByColumn else { return nil }
        let column = PostgreSQLObjectQueries.qualifiedName(schema: schema, name: ownedByTable)
            + "." + PostgreSQLObjectQueries.quoteIdentifier(ownedByColumn)
        let target = PostgreSQLObjectQueries.qualifiedName(schema: schema, name: name)
        return "ALTER SEQUENCE \(target) OWNED BY \(column);"
    }

    private func statements(target: String, ownerSchema: String?, setsPosition: Bool = true) -> String {
        let parameters = [startValue, minValue, maxValue, increment]
        var statement: String
        if parameters.allSatisfy({ $0 == nil }) {
            statement = "CREATE SEQUENCE \(target);"
        } else {
            statement = "CREATE SEQUENCE \(target)\(typeClause) INCREMENT BY \(increment ?? "1")"
                + " MINVALUE \(minValue ?? "1") MAXVALUE \(maxValue ?? "9223372036854775807")"
                + " START WITH \(startValue ?? "1")\(cacheClause)\(cycles ? " CYCLE" : "");"
        }
        // An identity column's sequence is created by its column, so only OWNED BY is written.
        if let ownerSchema, let ownedBy = ownedByStatement(schema: ownerSchema) {
            statement += "\n" + ownedBy
        }
        guard setsPosition, let position = movedPosition else { return statement }
        statement += "\nSELECT pg_catalog.setval(\(PostgreSQLObjectQueries.quoteLiteral(target)), "
            + "\(position.lastValue), \(position.isCalled));"
        return statement
    }

    // bigint is the default, and the only other types a sequence takes are these two.
    private var typeClause: String {
        switch dataType {
        case "smallint", "integer": " AS \(dataType ?? "")"
        default: ""
        }
    }

    private var cacheClause: String {
        guard let cacheSize, let cache = Int64(cacheSize), cache != 1 else { return "" }
        return " CACHE \(cache)"
    }

    func details(schema: String, position: PostgreSQLSequencePosition? = nil) -> PluginSequenceDetails {
        PluginSequenceDetails(
            name: name,
            schema: schema,
            dataType: dataType,
            startValue: startValue.flatMap { Int64($0) },
            increment: increment.flatMap { Int64($0) },
            minValue: minValue.flatMap { Int64($0) },
            maxValue: maxValue.flatMap { Int64($0) },
            cacheSize: cacheSize.flatMap { Int64($0) },
            cycles: cycles,
            lastValue: lastValue.flatMap { Int64($0) },
            nextValue: position?.nextValue(
                increment: increment.flatMap { Int64($0) } ?? 1,
                minValue: minValue.flatMap { Int64($0) },
                maxValue: maxValue.flatMap { Int64($0) },
                cycles: cycles
            ),
            ownedByTable: ownedByTable,
            ownedByColumn: ownedByColumn
        )
    }
}

// The sequence relation's own row: pg_sequences reports NULL both before the first nextval and after
// setval(..., false), so only last_value with is_called says where the sequence stands.
nonisolated struct PostgreSQLSequencePosition: Equatable, Sendable {
    let lastValue: Int64
    let isCalled: Bool

    static func query(schema: String, sequence: String) -> String {
        "SELECT last_value, is_called FROM \(PostgreSQLObjectQueries.qualifiedName(schema: schema, name: sequence))"
    }

    // One statement for many sequences, each row tagged with its place in `sequences`.
    static func query(_ sequences: [(schema: String, name: String)]) -> String {
        sequences.enumerated().map { index, sequence in
            "SELECT \(index), last_value, is_called FROM "
                + PostgreSQLObjectQueries.qualifiedName(schema: sequence.schema, name: sequence.name)
        }.joined(separator: "\nUNION ALL\n")
    }

    init(lastValue: Int64, isCalled: Bool) {
        self.lastValue = lastValue
        self.isCalled = isCalled
    }

    init?(row: [PluginCellValue]?) {
        guard let last = row?[safe: 0]?.asText.flatMap({ Int64($0) }) else { return nil }
        self.init(lastValue: last, isCalled: PostgreSQLCatalogBoolean.isTrue(row?[safe: 1]?.asText))
    }

    func nextValue(increment: Int64, minValue: Int64?, maxValue: Int64?, cycles: Bool) -> Int64? {
        guard isCalled else { return lastValue }
        let (next, overflow) = lastValue.addingReportingOverflow(increment)
        let inRange = !overflow && next >= (minValue ?? .min) && next <= (maxValue ?? .max)
        if inRange { return next }
        guard cycles else { return nil }
        return increment > 0 ? minValue : maxValue
    }
}

nonisolated enum PostgreSQLSequenceQueries {
    enum Source: Equatable {
        case sequencesView
        case sequenceParameters
    }

    /// `pg_sequence_parameters` answers on every supported release, so a server whose version
    /// promises `pg_sequences` but whose catalog does not carry it still lists its sequences.
    static func source(hasSequencesCatalog: Bool) -> Source {
        hasSequencesCatalog ? .sequencesView : .sequenceParameters
    }

    static func sequenceList(
        schema: String,
        dependentOnTable table: String?,
        source: Source,
        named sequence: String? = nil,
        namedAnyOf names: [String]? = nil
    ) -> String {
        let schemaLiteral = PostgreSQLObjectQueries.quoteLiteral(schema)
        let dependency = table.map { dependencyPredicate(schemaLiteral: schemaLiteral, table: $0) } ?? ""
        func nameFilter(_ column: String, indent: String) -> String {
            if let sequence { return "\n\(indent)AND \(column) = \(PostgreSQLObjectQueries.quoteLiteral(sequence))" }
            guard let names else { return "" }
            let list = names.map(PostgreSQLObjectQueries.quoteLiteral).joined(separator: ", ")
            return "\n\(indent)AND \(column) IN (\(list))"
        }
        switch source {
        case .sequencesView:
            return sequencesViewStatement(
                schemaLiteral: schemaLiteral,
                filter: nameFilter("s.sequencename", indent: "                  ") + dependency
            )
        case .sequenceParameters:
            let nameFilter = nameFilter("c.relname", indent: "                        ")
            return """
                SELECT s.relname,
                       \(parameter("start_value")),
                       \(parameter("minimum_value")),
                       \(parameter("maximum_value")),
                       \(parameter("increment")),
                       \(parameter("cycle_option")),
                       NULL::bigint AS last_value,
                       s.readable,
                       NULL::text AS data_type,
                       NULL::bigint AS cache_size,
                       \(ownerColumns(sequence: "s.oid"))
                FROM (
                    SELECT c.oid,
                           c.relname,
                           pg_catalog.has_sequence_privilege(c.oid, 'SELECT,USAGE,UPDATE') AS can_read_parameters,
                           pg_catalog.has_sequence_privilege(c.oid, 'SELECT') AS readable
                    FROM pg_catalog.pg_class c
                    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                    WHERE c.relkind = 'S'
                        AND n.nspname = \(schemaLiteral)\(nameFilter)\(dependency)
                    OFFSET 0
                ) s
                ORDER BY s.relname
                """
        }
    }

    private static func sequencesViewStatement(schemaLiteral: String, filter: String) -> String {
        """
            SELECT s.sequencename,
                   s.start_value,
                   s.min_value,
                   s.max_value,
                   s.increment_by,
                   s.cycle,
                   s.last_value,
                   s.last_value IS NULL AND pg_catalog.has_sequence_privilege(c.oid, 'SELECT') AS needs_last_value_read,
                   s.data_type::text,
                   s.cache_size,
                   \(ownerColumns(sequence: "c.oid"))
            FROM pg_catalog.pg_sequences s
            JOIN pg_catalog.pg_namespace n ON n.nspname = s.schemaname
            JOIN pg_catalog.pg_class c ON c.relnamespace = n.oid AND c.relname = s.sequencename
            WHERE s.schemaname = \(schemaLiteral)\(filter)
            ORDER BY s.sequencename
            """
    }

    private static func ownerColumns(sequence: String) -> String {
        let dependency = PostgreSQLTableListing.sequenceOwnerDependency("d", sequence: sequence)
        return """
        (SELECT owner.relname FROM pg_catalog.pg_depend d
                            JOIN pg_catalog.pg_class owner ON owner.oid = d.refobjid
                            WHERE \(dependency) LIMIT 1) AS owned_by_table,
                               (SELECT a.attname FROM pg_catalog.pg_depend d
                            JOIN pg_catalog.pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid
                            WHERE \(dependency) LIMIT 1) AS owned_by_column,
                               (SELECT d.deptype::text FROM pg_catalog.pg_depend d
                            WHERE \(dependency) LIMIT 1) AS owner_dependency
        """
    }

    /// The privilege test runs once per sequence in the fenced derived table (`OFFSET 0` stops it
    /// being flattened back into every CASE). The parameters cannot be read once the same way:
    /// `pg_sequence_parameters` returns an anonymous record that loses its type in a derived-table
    /// column (9.1 and 9.3 answer "record type has not been registered"), and moving the privilege
    /// test into WHERE lets the server run it against relations that are not sequences.
    private static func parameter(_ field: String) -> String {
        """
        CASE WHEN s.can_read_parameters
                           THEN (pg_catalog.pg_sequence_parameters(s.oid)).\(field) END
        """
    }

    static func definitions(from rows: [[PluginCellValue]]) -> [PostgreSQLSequenceDefinition] {
        rows.compactMap { row in
            guard let name = row[safe: 0]?.asText else { return nil }
            var definition = PostgreSQLSequenceDefinition(
                name: name,
                startValue: row[safe: 1]?.asText,
                minValue: row[safe: 2]?.asText,
                maxValue: row[safe: 3]?.asText,
                increment: row[safe: 4]?.asText,
                cycles: PostgreSQLCatalogBoolean.isTrue(row[safe: 5]?.asText),
                lastValue: row[safe: 6]?.asText,
                needsLastValueRead: PostgreSQLCatalogBoolean.isTrue(row[safe: 7]?.asText)
            )
            definition.dataType = row[safe: 8]?.asText
            definition.cacheSize = row[safe: 9]?.asText
            definition.ownedByTable = row[safe: 10]?.asText
            definition.ownedByColumn = row[safe: 11]?.asText
            definition.ownerDependency = row[safe: 12]?.asText
            return definition
        }
    }

    /// A `pg_depend` row recording that a column default names a relation. `pg_get_expr` never says
    /// which sequences a default reads, and this row does, for `nextval`, `currval` and every other
    /// `regclass` constant alike. The column DDL read and the dependent-sequence listing both start
    /// from it, so the sequences a copy recreates are the ones whose names a copied default writes
    /// relative. Each caller adds its own correlation and its own same-schema rule.
    static func columnDefaultDependency(alias: String) -> String {
        """
        \(alias).classid = 'pg_catalog.pg_attrdef'::pg_catalog.regclass
                            AND \(alias).refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass
        """
    }

    private static func dependencyPredicate(schemaLiteral: String, table: String) -> String {
        """

                  AND EXISTS (
                        SELECT 1
                        FROM pg_catalog.pg_attrdef ad
                        JOIN pg_catalog.pg_depend d
                            ON \(columnDefaultDependency(alias: "d"))
                            AND d.objid = ad.oid
                            AND d.refobjid = c.oid
                        JOIN pg_catalog.pg_class t ON t.oid = ad.adrelid
                        JOIN pg_catalog.pg_namespace tn ON tn.oid = t.relnamespace
                        WHERE t.relname = \(PostgreSQLObjectQueries.quoteLiteral(table))
                            AND tn.nspname = \(schemaLiteral))
        """
    }

    // Each table of the schema with the sequences it takes values from: a default's, in any schema, and its own
    // identity's. One row per table and sequence, its columns as a text array and the table's name last.
    static func exportReaders(schema: String, table: String?) -> String {
        let tableFilter = table.map { "\n                  AND t.relname = \(PostgreSQLObjectQueries.quoteLiteral($0))" } ?? ""
        let scope = "tn.nspname = \(PostgreSQLObjectQueries.quoteLiteral(schema))\(tableFilter)"
        return """
            SELECT r.sequence_schema,
                   r.sequence_name,
                   pg_catalog.array_agg(r.column_name ORDER BY r.column_name)::text,
                   r.table_name
            FROM (
                SELECT t.relname AS table_name, sn.nspname AS sequence_schema, s.relname AS sequence_name,
                       a.attname AS column_name
                FROM pg_catalog.pg_attrdef ad
                JOIN pg_catalog.pg_depend d
                    ON \(columnDefaultDependency(alias: "d"))
                    AND d.objid = ad.oid
                JOIN pg_catalog.pg_class s ON s.oid = d.refobjid AND s.relkind = 'S'
                JOIN pg_catalog.pg_namespace sn ON sn.oid = s.relnamespace
                JOIN pg_catalog.pg_class t ON t.oid = ad.adrelid
                JOIN pg_catalog.pg_namespace tn ON tn.oid = t.relnamespace
                JOIN pg_catalog.pg_attribute a ON a.attrelid = ad.adrelid AND a.attnum = ad.adnum
                WHERE \(scope)
                UNION
                SELECT t.relname, sn.nspname, s.relname, a.attname
                FROM pg_catalog.pg_depend d
                JOIN pg_catalog.pg_class s ON s.oid = d.objid AND s.relkind = 'S'
                JOIN pg_catalog.pg_namespace sn ON sn.oid = s.relnamespace
                JOIN pg_catalog.pg_class t ON t.oid = d.refobjid
                JOIN pg_catalog.pg_namespace tn ON tn.oid = t.relnamespace
                JOIN pg_catalog.pg_attribute a ON a.attrelid = t.oid AND a.attnum = d.refobjsubid
                WHERE d.classid = 'pg_catalog.pg_class'::pg_catalog.regclass
                  AND d.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass
                  AND d.deptype = 'i'
                  AND \(scope)
            ) r
            GROUP BY r.table_name, r.sequence_schema, r.sequence_name
            ORDER BY r.table_name, r.sequence_schema, r.sequence_name
            """
    }

}

nonisolated enum PostgreSQLSequenceStatements {
    static let createTemplate = """
        CREATE SEQUENCE sequence_name
            INCREMENT BY 1
            START WITH 1
            CACHE 1;
        """

    // is_called false, so the next nextval returns the value itself.
    static func nextValue(
        _ sequence: PluginSequenceDetails,
        schema: String,
        nextValue: PluginSequenceNextValue,
        hasRowSecurity: Bool = true
    ) -> String? {
        let target = PostgreSQLObjectQueries.quoteLiteral(
            PostgreSQLObjectQueries.qualifiedName(schema: schema, name: sequence.name)
        )
        switch nextValue {
        case .value(let value):
            return "SELECT pg_catalog.setval(\(target), \(value), false)"
        case .afterOwnedColumn:
            guard let table = sequence.ownedByTable, let column = sequence.ownedByColumn else { return nil }
            let increment = sequence.increment ?? 1
            let descending = increment < 0
            let start = sequence.startValue ?? (descending ? -1 : 1)
            let source = PostgreSQLObjectQueries.qualifiedName(schema: schema, name: table)
            let relation = PostgreSQLObjectQueries.qualifiedName(schema: schema, name: sequence.name)
            let quotedColumn = PostgreSQLObjectQueries.quoteIdentifier(column)
            // Sent on the session's own path, where a database owner's default can list a schema before pg_catalog.
            let plus = "OPERATOR(pg_catalog.+)"
            let afterColumn = "COALESCE(pg_catalog.\(descending ? "min" : "max")(\(quotedColumn))::bigint \(plus) \(increment), \(start))"
            // Never behind where the sequence already is: another session may hold values cached past it.
            let current = "(SELECT CASE WHEN is_called THEN last_value \(plus) \(increment) ELSE last_value END FROM \(relation))"
            let value = "\(descending ? "LEAST" : "GREATEST")(\(afterColumn), \(current))"
            // One query string is one implicit transaction: the lock holds writers off until setval lands,
            // and with row security off a policy that would hide rows fails the read instead.
            let rowSecurity = hasRowSecurity ? "SET LOCAL row_security = off;\n" : ""
            return rowSecurity
                + "LOCK TABLE \(source) IN SHARE ROW EXCLUSIVE MODE;\n"
                + "SELECT pg_catalog.setval(\(target), \(value), false) FROM \(source)"
        @unknown default:
            return nil
        }
    }

    static func alter(
        _ sequence: PluginSequenceDetails,
        schema: String,
        settings: PluginSequenceSettings
    ) -> String? {
        var clauses: [String] = []
        if settings.increment != sequence.increment { clauses.append("INCREMENT BY \(settings.increment)") }
        if settings.minValue != sequence.minValue { clauses.append("MINVALUE \(settings.minValue)") }
        if settings.maxValue != sequence.maxValue { clauses.append("MAXVALUE \(settings.maxValue)") }
        if settings.cacheSize != sequence.cacheSize { clauses.append("CACHE \(settings.cacheSize)") }
        if settings.cycles != sequence.cycles { clauses.append(settings.cycles ? "CYCLE" : "NO CYCLE") }
        guard !clauses.isEmpty else { return nil }
        let target = PostgreSQLObjectQueries.qualifiedName(schema: schema, name: sequence.name)
        return "ALTER SEQUENCE \(target) \(clauses.joined(separator: " "))"
    }
}
