//
//  ObjectCopyPlan.swift
//  TablePro
//
//  What the run will do, resolved against both sides before anything is written.
//
//  The DDL is spelled out because a user can read it and refuse. The rows are
//  not: one INSERT per row is the cost this feature exists to avoid holding, so
//  a table's data step carries the query it will walk and the columns it will
//  write, and the rows arrive one batch at a time while the run is going.
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar

// One table's work: its DDL, and the read and write it will stream between.
internal struct ObjectCopyTableStep: Identifiable, Sendable {
    internal let selection: ObjectCopySelection
    // Runs first, and only when the user chose to replace a table the target already has.
    internal let dropStatements: [SyncStatement]
    // A PostgreSQL SERIAL default names its sequence, so the table can't be created without it.
    internal let sequenceStatements: [SyncStatement]
    internal let createStatements: [SyncStatement]
    // A data-only replace empties the table instead of DROP and CREATE. Runs in the data phase's transaction,
    // after every DDL and before any rows: see `ObjectCopyPlan.clearsInsideDataTransaction`.
    internal let truncateStatements: [SyncStatement]
    // The columns written, source order, with generated columns already removed. Empty when this
    // step copies structure only.
    internal let columns: [String]
    // The target's type of each written column, which decides how the INSERT binds a MySQL BIT.
    internal let targetColumnTypeNames: [String: String]
    internal let primaryKeyColumns: [String]
    internal let sourceQuery: String
    // The columns whose values each carry a type. `sourceQuery` ends with one item per entry, which reads it.
    internal let valueTypeColumns: [Int]
    internal let targetTable: String
    internal let targetSchema: String?
    // The driver's own estimate, for the progress bar. Nil where the driver has none.
    internal let estimatedRows: Int?
    internal let copiesData: Bool
    // True when a column this step writes is one the server may insist on generating itself.
    internal let copiesIdentityColumn: Bool
    internal let identityInsert: ObjectCopyIdentityInsert?
    // What the crossing changed about this table's structure, listed before anything runs. Empty
    // within one type family, and empty for a step that writes no structure.
    internal let conversionNotes: [CrossEngineConversionNote]
    // Reshapes the values whose spelling the two engines disagree about. Nil where they agree.
    internal let coercer: CrossEngineValueCoercer?
    // The one statement that copies this table's rows without them leaving the server. Set only
    // when both sides are the same connection; nil means the rows are streamed through the app.
    internal let serverSideInsert: SyncStatement?
    // True when the user narrowed the rows with a `WHERE` of their own, which reads them on the
    // sessions as they are (`VerbatimTransferScopes.filtersRows`).
    internal let hasRowFilter: Bool
    // Set when this table is in the plan but part of it cannot run, so the sheet can say why
    // before the user presses Copy.
    internal let note: String?
    // One count per foreign key this table is created with. Nil when a key cannot be checked,
    // which keeps the target's checks on for the rows.
    internal let keyChecks: [ObjectCopyKeyCheck]?
    // False when the target keeps this table's rows through a ROLLBACK, so a rolled back run still
    // reports them.
    internal let rollsBack: Bool
    internal let columnChoices: ObjectCopyColumnChoices?
    // Moves each identity the rows wrote keys into past them. Runs once the rows are in.
    internal let identityRestartStatements: [SyncStatement]

    // Spelled out so the fields only a crossing or a same-connection copy sets can default.
    internal init(
        selection: ObjectCopySelection,
        dropStatements: [SyncStatement],
        sequenceStatements: [SyncStatement],
        createStatements: [SyncStatement],
        truncateStatements: [SyncStatement],
        columns: [String],
        targetColumnTypeNames: [String: String] = [:],
        primaryKeyColumns: [String],
        sourceQuery: String,
        valueTypeColumns: [Int] = [],
        targetTable: String,
        targetSchema: String?,
        estimatedRows: Int?,
        copiesData: Bool,
        copiesIdentityColumn: Bool,
        conversionNotes: [CrossEngineConversionNote] = [],
        coercer: CrossEngineValueCoercer? = nil,
        serverSideInsert: SyncStatement? = nil,
        hasRowFilter: Bool = false,
        note: String?,
        keyChecks: [ObjectCopyKeyCheck]? = [],
        rollsBack: Bool = true,
        columnChoices: ObjectCopyColumnChoices? = nil,
        identityInsert: ObjectCopyIdentityInsert? = nil,
        identityRestartStatements: [SyncStatement] = []
    ) {
        self.columnChoices = columnChoices
        self.identityInsert = identityInsert
        self.identityRestartStatements = identityRestartStatements
        self.keyChecks = keyChecks
        self.rollsBack = rollsBack
        self.selection = selection
        self.dropStatements = dropStatements
        self.sequenceStatements = sequenceStatements
        self.createStatements = createStatements
        self.truncateStatements = truncateStatements
        self.columns = columns
        self.targetColumnTypeNames = targetColumnTypeNames
        self.primaryKeyColumns = primaryKeyColumns
        self.sourceQuery = sourceQuery
        self.valueTypeColumns = valueTypeColumns
        self.targetTable = targetTable
        self.targetSchema = targetSchema
        self.estimatedRows = estimatedRows
        self.copiesData = copiesData
        self.copiesIdentityColumn = copiesIdentityColumn
        self.conversionNotes = conversionNotes
        self.coercer = coercer
        self.serverSideInsert = serverSideInsert
        self.hasRowFilter = hasRowFilter
        self.note = note
    }

    internal var id: String { selection.id }

    // Only where rows go back in: clearing a table with no data step deletes rows and writes none.
    internal var isEmptied: Bool { copiesData && !truncateStatements.isEmpty }

    // What the DDL phase runs for this table. The truncate is deliberately absent: it belongs to
    // the data phase's transaction.
    internal var ddl: [SyncStatement] { dropStatements + sequenceStatements + createStatements }

    internal var qualifiedTargetName: String {
        guard let targetSchema, !targetSchema.isEmpty else { return targetTable }
        return "\(targetSchema).\(targetTable)"
    }
}

// How this step's INSERTs give a value to a column the target always generates, in the target's own spelling.
internal enum ObjectCopyIdentityInsert: Sendable, Equatable {
    case overridingSystemValue
    case session(ExplicitIdentityInsert.SessionStatements)

    internal var sessionStatements: ExplicitIdentityInsert.SessionStatements? {
        guard case .session(let statements) = self else { return nil }
        return statements
    }
}

// One view, routine or trigger. Drop and create run in different phases and opposite orders.
internal struct ObjectCopyDefinitionStep: Identifiable, Sendable {
    internal let selection: ObjectCopySelection
    internal let dropStatements: [SyncStatement]
    internal let createStatements: [SyncStatement]
    // The settings the source recorded for the object, such as a MySQL routine's `sql_mode`, set
    // around its `CREATE` so the target records the same ones rather than its own session's.
    internal let creationOpening: [SyncStatement]
    internal let creationClosing: [SyncStatement]
    internal let note: String?

    internal init(
        selection: ObjectCopySelection,
        dropStatements: [SyncStatement],
        createStatements: [SyncStatement],
        creationScope: PluginStatementScope? = nil,
        note: String? = nil
    ) {
        self.selection = selection
        self.dropStatements = dropStatements
        self.createStatements = createStatements
        let summary = createStatements.first?.summary ?? ""
        let wrap = { (sql: String) in
            SyncStatement(sql: sql, objectName: selection.qualifiedName, summary: summary)
        }
        self.creationOpening = (creationScope?.opening ?? []).map(wrap)
        self.creationClosing = (creationScope?.closing ?? []).map(wrap)
        self.note = note
    }

    internal var id: String { selection.id }

    internal var statements: [SyncStatement] { dropStatements + createStatements }

    internal var creationGroup: ObjectCopyStatementGroup {
        ObjectCopyStatementGroup(selection, createStatements, opening: creationOpening, closing: creationClosing)
    }

    // Installed before the rows, a trigger fires on the copy: an audit trigger doubles rows, a validating one rejects them.
    internal var runsAfterData: Bool {
        selection.kind == .trigger || selection.kind == .materializedView
    }
}

// One object's statements for one phase, so a failure is attributed to the object that caused it.
internal struct ObjectCopyStatementGroup: Sendable {
    internal let selection: ObjectCopySelection
    internal let statements: [SyncStatement]
    // Run before `statements`, and `closing` after them even when one fails, so a setting the
    // opening changed never outlives the object it was set for.
    internal let opening: [SyncStatement]
    internal let closing: [SyncStatement]
    // The statement whose success means the table exists: a later index or comment in the group can still fail after
    // an engine committed the CREATE.
    internal let createsTableAt: Int?

    internal init(
        _ selection: ObjectCopySelection,
        _ statements: [SyncStatement],
        opening: [SyncStatement] = [],
        closing: [SyncStatement] = [],
        createsTableAt: Int? = nil
    ) {
        self.selection = selection
        self.statements = statements
        self.opening = opening
        self.closing = closing
        self.createsTableAt = createsTableAt
    }

    internal var scriptStatements: [SyncStatement] {
        statements.isEmpty ? [] : opening + statements + closing
    }
}

// An object left out, with the reason, so nothing disappears without saying so.
internal struct ObjectCopySkip: Identifiable, Sendable {
    internal let selection: ObjectCopySelection
    internal let reason: String

    internal var id: String { selection.id }

    // Schema-qualified, with the owner or signature: two refused `orders` differ only in their schema.
    internal var listed: String {
        let schema = selection.schema.flatMap { $0.isEmpty ? nil : $0 + "." } ?? ""
        return String(format: "%@%@: %@", schema, selection.displayName, reason)
    }
}

internal struct ObjectCopyPartialNote: Identifiable, Sendable {
    internal let selection: ObjectCopySelection
    internal let text: String

    internal var id: String { selection.id }
}

// Counts the rows of a table that point at nothing through one foreign key.
internal struct ObjectCopyKeyCheck: Sendable, Equatable {
    internal let constraint: String
    internal let sql: String
}

// Whether the copy's foreign keys point only at tables it writes, which is when the target's checks
// may be off: turning them back on checks nothing already written.
internal struct ObjectCopyKeysInside: Sendable, Equatable {
    // Every key of a table the copy creates names a table in the copy.
    internal var created = false
    // Every table that gets rows is one the copy creates, so the target holds the source's keys
    // and no others, and each names a table that gets all of its rows.
    internal var rows = false
}

// How tables whose keys hold each other's rows, or their own, are emptied and filled in the rows' own transaction.
internal struct ObjectCopyEmptying: Sendable {
    // The keys set to NULL before the first delete. Run only where a rollback can put them back.
    internal let unlinks: [ObjectCopyStatementGroup]
    // Step ids, in the order the tables are emptied.
    internal let deletes: [String]
    // Counted before the commit when the rows go in with the target's checks off. Empty keeps the checks on.
    internal let keyChecks: [ForeignKeyCheck]
}

internal struct ObjectCopyPlan: Sendable {
    internal let request: ObjectCopyRequest
    internal let createsDatabase: Bool
    internal let tableSteps: [ObjectCopyTableStep]
    internal let definitionSteps: [ObjectCopyDefinitionStep]
    // A new database has only its engine's default schema, so these run before every other structure statement.
    internal let schemaStatements: [SyncStatement]
    internal let skipped: [ObjectCopySkip]
    // DDL read under the source's read scope may be written under the target's write scope.
    internal let isStructureReadPinned: Bool
    internal let keysInside: ObjectCopyKeysInside
    // Nil where no emptied table points at itself or at another in a circle.
    internal let emptying: ObjectCopyEmptying?
    // The target session's execution grammar, which the review script is written in.
    internal let targetGrammar: SQLLexicalGrammar

    internal init(
        request: ObjectCopyRequest,
        createsDatabase: Bool,
        tableSteps: [ObjectCopyTableStep],
        definitionSteps: [ObjectCopyDefinitionStep],
        schemaStatements: [SyncStatement] = [],
        skipped: [ObjectCopySkip] = [],
        isStructureReadPinned: Bool = false,
        keysInside: ObjectCopyKeysInside = ObjectCopyKeysInside(),
        emptying: ObjectCopyEmptying? = nil,
        targetGrammar: SQLLexicalGrammar? = nil
    ) {
        self.request = request
        self.createsDatabase = createsDatabase
        self.tableSteps = tableSteps
        self.definitionSteps = definitionSteps
        self.schemaStatements = schemaStatements
        self.skipped = skipped
        self.isStructureReadPinned = isStructureReadPinned
        self.keysInside = keysInside
        self.emptying = emptying
        self.targetGrammar = targetGrammar ?? request.target.databaseType.lexicalGrammar
    }

    // Caveats the copy can't fix, shown above the script. A crossing is named once here and per column below.
    internal var warnings: [String] {
        var warnings: [String] = []
        // Asked of the steps, not `conversionNotes`: this runs on every redraw and a big crossing has thousands of notes.
        if tableSteps.contains(where: { !$0.conversionNotes.isEmpty }) {
            warnings.append(String(
                format: String(
                    localized: "%1$@ and %2$@ do not share a type system, so the structure below was rewritten. Check it before copying."
                ),
                request.source.databaseType.rawValue, request.target.databaseType.rawValue
            ))
        }
        if dataSteps.contains(where: { $0.serverSideInsert != nil }) {
            warnings.append(String(
                localized: "Both sides are one connection, so the server copies the rows itself. There is no row-by-row progress, and Stop cannot interrupt it."
            ))
        }
        guard dataSteps.contains(where: \.copiesIdentityColumn) else { return warnings }
        warnings.append(String(
            localized: "Identity and auto-increment values are written as they are. A column the server generates always may refuse them."
        ))
        return warnings
    }

    internal var partialNotes: [ObjectCopyPartialNote] {
        tableSteps.compactMap { step in step.note.map { ObjectCopyPartialNote(selection: step.selection, text: $0) } }
            + definitionSteps.compactMap { step in
                step.note.map { ObjectCopyPartialNote(selection: step.selection, text: $0) }
            }
    }

    // Every type, default and index the crossing changed, worst first.
    internal var conversionNotes: [CrossEngineConversionNote] {
        tableSteps.flatMap(\.conversionNotes).orderedForReview
    }

    // Capped because the review's ScrollView builds every row; the worst come first, so the cap keeps those.
    internal func reviewedConversionNotes(
        limit: Int = 200
    ) -> (shown: [CrossEngineConversionNote], hidden: Int) {
        let ordered = conversionNotes
        guard ordered.count > limit else { return (ordered, 0) }
        return (Array(ordered.prefix(limit)), ordered.count - limit)
    }

    // About work, not steps: a step that runs nothing would show an empty script and report success.
    internal var isEmpty: Bool {
        !createsDatabase && ddlStatements.isEmpty && dataSteps.isEmpty
    }

    // A table that adds rows but pairs no column yet: the review stays open so Columns… can pair one.
    internal var awaitsColumnPairing: Bool {
        tableSteps.contains { !$0.copiesData && $0.columnChoices != nil }
    }

    // Everything the run writes that is not a row, in the order it writes it.
    internal var ddlStatements: [SyncStatement] {
        schemaStatements + cleanupStatements + creationStatements + afterDataStatements
    }

    // Children first, so each DROP clears the constraint that points at the next; creation runs parents first.
    internal var cleanupGroups: [ObjectCopyStatementGroup] {
        definitionSteps.reversed().map { ObjectCopyStatementGroup($0.selection, $0.dropStatements) }
            + tableSteps.reversed().map { ObjectCopyStatementGroup($0.selection, $0.dropStatements) }
    }

    internal var creationGroups: [ObjectCopyStatementGroup] {
        tableCreationGroups + definitionCreationGroups
    }

    internal var tableCreationGroups: [ObjectCopyStatementGroup] {
        tableSteps.map {
            ObjectCopyStatementGroup(
                $0.selection,
                $0.sequenceStatements + $0.createStatements,
                createsTableAt: $0.createStatements.isEmpty
                    ? nil : $0.sequenceStatements.count + Self.createTableIndex(in: $0.createStatements)
            )
        }
    }

    // DuckDB writes a table's auto-increment sequences ahead of its CREATE TABLE, so the first statement is not it.
    nonisolated internal static func createTableIndex(in statements: [SyncStatement]) -> Int {
        statements.firstIndex { statement in
            let words = statement.sql.split(whereSeparator: \.isWhitespace).prefix(4).map { $0.uppercased() }
            return words.first == "CREATE" && words.contains("TABLE")
        } ?? 0
    }

    internal var definitionCreationGroups: [ObjectCopyStatementGroup] {
        definitionSteps.filter { !$0.runsAfterData }.map(\.creationGroup)
    }

    // Children first, by the target's own keys where they form a circle.
    internal var clearGroups: [ObjectCopyStatementGroup] {
        let emptied = Array(tableSteps.reversed().filter(\.isEmptied))
        let rank = Dictionary(
            (emptying?.deletes ?? []).enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first }
        )
        let ordered = rank.isEmpty ? emptied : emptied.sorted { (rank[$0.id] ?? .max) < (rank[$1.id] ?? .max) }
        return ordered.map { ObjectCopyStatementGroup($0.selection, $0.truncateStatements) }
    }

    // A DELETE can be undone only inside its transaction. A run that promises no rollback keeps clears apart,
    // so one table's failure doesn't reach the tables already copied.
    internal var clearsInsideDataTransaction: Bool {
        !clearGroups.isEmpty && dataRunsInOneTransaction
    }

    internal var dataRunsInOneTransaction: Bool { request.runsDataInOneTransaction }

    // An identity moves past keys only once they are in. A trigger would fire on the copy, and a materialized view
    // fills when created, so both wait for the rows too.
    internal var afterDataGroups: [ObjectCopyStatementGroup] {
        identityRestartGroups + afterDataDefinitionGroups
    }

    internal var identityRestartGroups: [ObjectCopyStatementGroup] {
        restartGroups(for: dataSteps)
    }

    internal func restartGroups(for steps: [ObjectCopyTableStep]) -> [ObjectCopyStatementGroup] {
        steps.filter { !$0.identityRestartStatements.isEmpty }
            .map { ObjectCopyStatementGroup($0.selection, $0.identityRestartStatements) }
    }

    internal var afterDataDefinitionGroups: [ObjectCopyStatementGroup] {
        definitionSteps.filter(\.runsAfterData).map(\.creationGroup)
    }

    // The tables `created` lacks though their step creates them. Under Skip and continue the CREATE can fail on a
    // table the server takes for the same name, `orders` beside `Orders` on SQLite, and the rows would go there.
    internal func uncreatedTables(created: Set<String>) -> Set<String> {
        Set(tableSteps.filter { !$0.createStatements.isEmpty && !created.contains($0.id) }.map(\.id))
    }

    // The triggers on those tables, matched by the source's own spelling, which one catalog gives both: a fold
    // could reach a case-distinct table the copy never selected, whose trigger the cleanup may have dropped.
    // MySQL names the schema on a trigger and not on its table, so a missing schema matches either.
    internal func triggers(onTables ids: Set<String>) -> [ObjectCopyDefinitionStep] {
        let tables = tableSteps.filter { ids.contains($0.id) }.map(\.selection)
        guard !tables.isEmpty else { return [] }
        return definitionSteps.filter { step in
            guard step.selection.kind == .trigger, let owner = step.selection.owner else { return false }
            return tables.contains { table in
                CatalogName.same(table.name, owner)
                    && (table.schema == nil || step.selection.schema == nil
                        || CatalogName.same(table.schema, step.selection.schema))
            }
        }
    }

    internal var cleanupStatements: [SyncStatement] { cleanupGroups.flatMap(\.statements) }
    internal var creationStatements: [SyncStatement] { creationGroups.flatMap(\.scriptStatements) }
    internal var afterDataStatements: [SyncStatement] { afterDataGroups.flatMap(\.scriptStatements) }

    internal var dataSteps: [ObjectCopyTableStep] {
        tableSteps.filter(\.copiesData)
    }

    // The sum the progress bar counts against, in rows. A table the driver has no estimate for
    // contributes nothing, so the bar can only run ahead of itself, never behind.
    internal var estimatedRowTotal: Int {
        dataSteps.reduce(0) { $0 + ($1.estimatedRows ?? 0) }
    }

    // The DDL verbatim, then the query each data step walks, since its INSERTs don't exist yet.
    // The clears are one block before every data step, the order the runner uses.
    internal var scriptText: String {
        let script = SQLScriptText(databaseType: request.target.databaseType, grammar: targetGrammar)
        var lines: [String] = []
        if case .newDatabase(_, let name, _) = request.destination {
            lines.append(String(format: String(localized: "-- Create database %@"), name))
        }
        let ddl = schemaStatements + cleanupStatements + creationStatements
        if !ddl.isEmpty {
            lines.append(script.script(ddl.map(\.sql)))
        }
        let clears = ((emptying?.unlinks ?? []) + clearGroups).flatMap(\.statements)
        if !clears.isEmpty {
            lines.append("")
            lines.append(String(localized: "-- Empty the tables the rows go into"))
            lines.append(script.script(clears.map(\.sql)))
        }
        for step in dataSteps {
            lines.append("")
            lines.append(String(format: String(localized: "-- Copy rows into %@"), step.qualifiedTargetName))
            let identityInsert = step.identityInsert?.sessionStatements
            if let identityInsert { lines.append(script.script([identityInsert.open])) }
            // A server-side copy is real SQL to approve; the streamed path shows the query it walks.
            lines.append(step.serverSideInsert.map { script.script([$0.sql]) } ?? step.sourceQuery + ";")
            if let identityInsert { lines.append(script.script([identityInsert.close])) }
        }
        guard !afterDataStatements.isEmpty else { return lines.joined(separator: "\n") }
        lines.append("")
        lines.append(String(localized: "-- Once the rows are in"))
        lines.append(script.script(afterDataStatements.map(\.sql)))
        return lines.joined(separator: "\n")
    }
}
