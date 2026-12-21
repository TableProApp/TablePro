//
//  ObjectCopyTableDraft.swift
//  TablePro
//
//  One table's decisions, and the two statements they produce.
//
//  Split out of `ObjectCopyPlanner`, which reached its length limit. The
//  planner resolves and reads; everything here is what one table resolved to,
//  so the two scoped calls that follow can each run over the whole list.
//

import Foundation
import TableProPluginKit

// One table's decisions, made before any driver is opened so the two scoped calls that follow can
// each run over the whole list.
internal struct ObjectCopyTableDraft {
    let selection: ObjectCopySelection
    // Kept for the dependency order, which waits until every scope has been read.
    let read: TableStructureRead
    let snapshot: TableStructureSnapshot
    // The table in the target's types; equals `snapshot` within one type family, minus indexes the target can't write.
    let targetStructure: TableStructureSnapshot
    let sourceSchema: String?
    let targetSchema: String?
    let targetTable: String
    // Read with these, written with those. A case-insensitive match pairs two spellings of one
    // column, and each side has to be quoted the way its own server spells it.
    let sourceColumns: [String]
    let targetColumns: [String]
    // Keyed by target column. The INSERT binds a MySQL BIT as a number, not as text whose bytes it would store.
    let targetColumnTypeNames: [String: String]
    let writesStructure: Bool
    let dropsFirst: Bool
    let emptiesFirst: Bool
    let copiesData: Bool
    // True when a written column is one the target always generates and has no form to take a value for.
    let copiesIdentityColumn: Bool
    // The form that lets the target take the value of a written column it always generates. Nil when none is written.
    let identityInsert: ExplicitIdentityInsert?
    // True when the two engines do not share a type family, so the structure was rewritten and
    // the values need reshaping on the way in.
    let isCrossEngine: Bool
    let conversionNotes: [CrossEngineConversionNote]
    let coercer: CrossEngineValueCoercer?
    // The `WHERE` and row limit the user set on this table, or nil for every row.
    let rowScope: PluginExportRowScope?
    let note: String?
    // False for a MySQL table whose storage engine keeps its rows through a ROLLBACK, such as MyISAM.
    let rollsBack: Bool
    // Set only where the copy adds rows to a table the target already has, the one case whose columns can be paired
    // by hand.
    let columnChoices: ObjectCopyColumnChoices?

    init(
        selection: ObjectCopySelection,
        read: TableStructureRead,
        snapshot: TableStructureSnapshot,
        targetSnapshot: TableStructureSnapshot?,
        targetColumns: [PluginColumnInfo] = [],
        existsInTarget: Bool,
        sourceSchema: String?,
        targetSchema: String?,
        targetServerVersion: String?,
        request: ObjectCopyRequest
    ) {
        self.selection = selection
        self.read = read
        self.snapshot = snapshot
        self.rowScope = request.rowScope(for: selection)
        self.sourceSchema = sourceSchema
        // Never the source's: inheriting it put a SQL Server `dbo` into a MySQL INSERT.
        self.targetSchema = targetSchema

        let keepsTargetStructure = existsInTarget && request.existingPolicy != .replace
        let writesStructure = request.content.includesStructure && !keepsTargetStructure
        self.writesStructure = writesStructure
        self.dropsFirst = writesStructure && existsInTarget

        // The target's own name when it already has the table, because a case-insensitive match
        // pairs `Orders` with `orders` and the INSERT has to quote the one that exists.
        self.targetTable = (writesStructure ? nil : targetSnapshot?.name) ?? snapshot.name

        let translation = CrossEngineStructureTranslator.translate(
            snapshot,
            from: request.source.databaseType,
            to: request.target.databaseType,
            targetServerVersion: targetServerVersion
        )
        self.targetStructure = translation.snapshot
        self.isCrossEngine = translation.translated
        self.rollsBack = !DataSyncTransactionality.cannotRollBack(
            storageEngine: writesStructure ? translation.snapshot.engine : targetSnapshot?.engine,
            databaseType: request.target.databaseType
        )
        // Appending into an existing table changes no type, so only a structure write reports conversions.
        self.conversionNotes = writesStructure ? translation.notes : []

        // From the driver's columns: the snapshot drops SQL Server computed, ClickHouse ALIAS and PostgreSQL identity flags.
        // Across engines a computed column arrives as an ordinary one, so it has to be written.
        let carriesGeneratedColumns = translation.translated && writesStructure
        let matched = Self.writableColumnPairs(
            columns: read.columns,
            snapshot: carriesGeneratedColumns ? translation.snapshot : snapshot,
            targetSnapshot: writesStructure ? nil : targetSnapshot,
            includesGenerated: carriesGeneratedColumns
        )
        let choices: ObjectCopyColumnChoices? = {
            guard request.content.includesData, keepsTargetStructure, let targetSnapshot else { return nil }
            let sources = Self.writableColumnPairs(columns: read.columns, snapshot: snapshot, targetSnapshot: nil)
                .map(\.source)
            let targets = targetSnapshot.columns.filter { $0.generationExpression == nil }.map(\.name)
            return ObjectCopyColumnChoices(
                sourceColumns: sources,
                targetColumns: targets,
                matched: matched,
                mapping: request.columnMappings[selection.id]
            )
        }()
        self.columnChoices = choices
        let pairs = choices?.pairs ?? matched
        self.sourceColumns = pairs.map(\.source)
        self.targetColumns = pairs.map(\.target)
        self.targetColumnTypeNames = Self.typeNames(
            of: pairs.map(\.target), in: writesStructure ? translation.snapshot : targetSnapshot
        )
        let copiesData = request.content.includesData && !pairs.isEmpty && (writesStructure || existsInTarget)
        self.copiesData = copiesData

        // Emptied only where rows go back in: a step with no writable column would delete rows and write none.
        self.emptiesFirst = copiesData
            && existsInTarget
            && !writesStructure
            && (request.existingPolicy == .replace
                || (request.existingPolicy == .appendData && request.emptiesExistingTables))

        let alwaysGenerated = writesStructure
            ? ExplicitIdentityInsert.alwaysGenerated(
                creating: translation.snapshot.columns, on: request.target.databaseType
            )
            : ExplicitIdentityInsert.alwaysGenerated(in: targetColumns)
        let writesIdentity = copiesData && pairs.contains { alwaysGenerated.contains($0.target) }
        let identityInsert = writesIdentity ? ExplicitIdentityInsert.style(for: request.target.databaseType) : nil
        self.identityInsert = identityInsert
        self.copiesIdentityColumn = writesIdentity && identityInsert == nil

        // From whichever side decides the target's types: the translation for a new table, the target's own for an existing one.
        self.coercer = Self.coercer(
            for: pairs,
            translation: translation,
            targetSnapshot: writesStructure ? nil : targetSnapshot,
            request: request
        )

        if request.content.includesData, !writesStructure, !existsInTarget {
            self.note = String(
                localized: "The target has no table of this name, so the rows have nowhere to go."
            )
        } else if request.content.includesData, pairs.isEmpty {
            self.note = String(localized: "The source and the target share no writable column.")
        } else {
            self.note = nil
        }
    }

    // Source order, without generated columns. Without a structure write, only columns both sides have, matched case-insensitively.
    static func writableColumnPairs(
        columns: [PluginColumnInfo],
        snapshot: TableStructureSnapshot,
        targetSnapshot: TableStructureSnapshot?,
        includesGenerated: Bool = false
    ) -> [(source: String, target: String)] {
        let generated = includesGenerated
            ? Set<String>()
            : Set(columns.filter(\.isGenerated).map { $0.name.lowercased() })
        let sourceColumns = snapshot.columns
            .filter { $0.generationExpression == nil && !generated.contains($0.name.lowercased()) }
            .map(\.name)
        guard let targetSnapshot else { return sourceColumns.map { ($0, $0) } }

        // Exact spellings first. PostgreSQL allows quoted `Orders` and `orders` in one schema, so
        // folding case unconditionally resolved either to whichever row came back first.
        var exact: [String: String] = [:]
        var folded: [String: [String]] = [:]
        for column in targetSnapshot.columns where column.generationExpression == nil {
            exact[column.name] = column.name
            folded[column.name.lowercased(), default: []].append(column.name)
        }
        return sourceColumns.compactMap { name in
            if let target = exact[name] { return (name, target) }
            guard let candidates = folded[name.lowercased()], candidates.count == 1 else { return nil }
            return (name, candidates[0])
        }
    }

    static func typeNames(of targetColumns: [String], in structure: TableStructureSnapshot?) -> [String: String] {
        guard let structure else { return [:] }
        var declared: [String: String] = [:]
        for column in structure.columns where declared[column.name] == nil {
            declared[column.name] = column.typeNameForClassification
        }
        var names: [String: String] = [:]
        for column in targetColumns {
            names[column] = declared[column]
        }
        return names
    }

    // Nil when nothing written needs reshaping, so such a copy runs the plain loop.
    static func coercer(
        for pairs: [(source: String, target: String)],
        translation: CrossEngineStructureTranslator.Result,
        targetSnapshot: TableStructureSnapshot?,
        request: ObjectCopyRequest
    ) -> CrossEngineValueCoercer? {
        guard translation.translated, !pairs.isEmpty else { return nil }
        let source = SQLTypeFamily.of(request.source.databaseType)
        // An existing table's own columns, since the user may have declared them differently from the translation.
        let declared = targetSnapshot.map {
            CrossEngineStructureTranslator.kinds(
                of: $0, family: SQLTypeFamily.of(request.target.databaseType)
            )
        } ?? translation.targetKinds
        let sourceKinds = folded(translation.sourceKinds)
        let targetKinds = folded(declared)
        let columnPairs = pairs.map {
            CrossEngineValueCoercer.ColumnPair(
                source: sourceKinds[$0.source.lowercased()],
                target: targetKinds[$0.target.lowercased()]
            )
        }
        let coercer = CrossEngineValueCoercer(
            pairs: columnPairs, from: source, to: SQLTypeFamily.of(request.target.databaseType)
        )
        return coercer.isNeeded ? coercer : nil
    }

    // Matched without regard to case, the way the column pairing itself is: PostgreSQL allows
    // quoted `Orders` and `orders` in one schema and the two sides need not spell one the same.
    private static func folded(
        _ kinds: [String: CanonicalTypeKind]
    ) -> [String: CanonicalTypeKind] {
        var folded: [String: CanonicalTypeKind] = [:]
        for (name, kind) in kinds { folded[name.lowercased()] = kind }
        return folded
    }
}

// The columns a copy into an existing table can pair: every writable source column in its own order, every writable
// target column, and the pairs the run writes.
internal struct ObjectCopyColumnChoices: Sendable, Equatable {
    let sourceColumns: [String]
    let targetColumns: [String]
    let pairs: [(source: String, target: String)]
    let isMappedByHand: Bool

    init(
        sourceColumns: [String],
        targetColumns: [String],
        matched: [(source: String, target: String)],
        mapping: [String: String]?
    ) {
        self.sourceColumns = sourceColumns
        self.targetColumns = targetColumns
        guard let mapping else {
            self.pairs = matched
            self.isMappedByHand = false
            return
        }
        // A mapping saved before the target changed can name a column it no longer has, or one twice; those pairs
        // are dropped rather than written blind.
        let writable = Set(targetColumns)
        var taken: Set<String> = []
        self.pairs = sourceColumns.compactMap { source in
            guard let target = mapping[source], writable.contains(target), taken.insert(target).inserted else {
                return nil
            }
            return (source, target)
        }
        self.isMappedByHand = true
    }

    var mapping: [String: String] {
        Dictionary(pairs.map { ($0.source, $0.target) }, uniquingKeysWith: { first, _ in first })
    }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.sourceColumns == rhs.sourceColumns
            && lhs.targetColumns == rhs.targetColumns
            && lhs.mapping == rhs.mapping
            && lhs.isMappedByHand == rhs.isMappedByHand
    }
}

internal struct ObjectCopyDDLInput: Sendable {
    let id: String
    let snapshot: TableStructureSnapshot
    let targetSchema: String?
    let writesStructure: Bool
    let dropsFirst: Bool
    let emptiesFirst: Bool
    let clearsWithDelete: Bool
}

internal struct ObjectCopyTableDDL: Sendable {
    var drop: [SyncStatement] = []
    var create: [SyncStatement] = []
    var truncate: [SyncStatement] = []
    var keyChecks: [ObjectCopyKeyCheck]?
}

internal enum ObjectCopyError: LocalizedError {
    case refused(String)

    internal var errorDescription: String? {
        switch self {
        case .refused(let message): return message
        }
    }
}

// The read side of a table copy: the exact columns that will be written, in the order they will be
// written, so the stream and the INSERT cannot drift apart.
internal enum ObjectCopySelectQuery {
    internal static func build(
        columns: [String],
        table: String,
        schema: String?,
        driver: any PluginDatabaseDriver,
        databaseType: DatabaseType,
        scope: PluginExportRowScope? = nil
    ) -> String {
        let list = columns.isEmpty
            ? "*"
            : columns.map { driver.quoteIdentifier($0) }.joined(separator: ", ")
        let source = SchemaQualifiedName.render(
            name: table, schema: schema, databaseType: databaseType, quote: driver.quoteIdentifier
        )
        // `sanitizedFilter` keeps the spliced text to the single expression the field is for.
        return SQLRowLimitClause.select(
            columns: list,
            from: source,
            where: scope?.sanitizedFilter.nilIfEmpty,
            limit: scope?.rowLimit,
            driver: driver,
            databaseType: databaseType,
            windowedColumns: SQLRowLimitClause.distinctlyNamedList(columns, quote: driver.quoteIdentifier)
        )
    }
}
