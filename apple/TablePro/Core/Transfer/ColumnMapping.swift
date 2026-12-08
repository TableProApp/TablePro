//
//  ColumnMapping.swift
//  TablePro
//

import Combine
import Foundation
import TableProPluginKit

// Which source field writes which column of an existing table, for row import, a batch's edit step and Copy To.
@MainActor
internal final class ColumnMapping: ObservableObject {
    internal struct Row: Identifiable {
        let field: PluginImportField
        var choice: ImportFieldChoice

        var id: String { field.name }
    }

    @Published internal private(set) var columns: [String] = []
    @Published internal private(set) var matchKeys: [ImportMatchKey] = []
    @Published internal var rows: [Row] = []
    @Published internal private(set) var table: TableScope?

    // Set when a table is picked or the saved mapping is put back, never by a reload, so a failed import does not
    // announce the user's own mapping as restored.
    @Published internal private(set) var showsSavedMapping = false
    @Published private var saved: [String: ImportMappingOverride] = [:]

    // Cleared with the rows, so picking a table again always reads it again.
    internal private(set) var loadedRead: AnyHashable?

    private let store: ImportColumnMappingStore

    // Choices made for this table before the sheet opened, by a run of several files or an earlier edit, put ahead of
    // the saved ones on the first read of that table.
    private var seed: (table: TableScope, choices: [String: ImportFieldChoice])?

    internal init(
        store: ImportColumnMappingStore = .shared,
        seed: (table: TableScope, choices: [String: ImportFieldChoice])? = nil
    ) {
        self.store = store
        self.seed = seed
    }

    internal var fields: [String] {
        rows.map(\.field.name)
    }

    internal var choices: [ImportFieldChoice] {
        rows.map(\.choice)
    }

    internal var columnMapping: [String: String] {
        var mapping: [String: String] = [:]
        for row in rows {
            guard let column = row.choice.mappedColumn else { continue }
            mapping[row.field.name] = column
        }
        return mapping
    }

    internal var hasMappedField: Bool {
        rows.contains { $0.choice.mappedColumn != nil }
    }

    // Exact names: the choices are the catalog's spellings, and PostgreSQL holds `Name` and `name` as two columns.
    internal var mapsOneColumnTwice: Bool {
        let targets = rows.compactMap(\.choice.mappedColumn)
        return Set(targets).count != targets.count
    }

    // Only when the saved mapping covers a field of this source.
    internal var canUseSavedMapping: Bool {
        guard !saved.isEmpty else { return false }
        let restored = savedChoices
        guard restored != choices else { return false }
        return !ImportColumnMatcher.restoredFields(saved, fields: fields, columns: columns, choices: restored).isEmpty
    }

    internal var allIncluded: Bool {
        !rows.isEmpty && rows.allSatisfy(\.choice.include)
    }

    internal func clear() {
        table = nil
        columns = []
        matchKeys = []
        rows = []
        saved = [:]
        showsSavedMapping = false
        loadedRead = nil
    }

    // A reload of the same table prefers this sheet's choices, then the saved ones, then the name match. A copy between
    // two tables starts from the name match, and its saved mapping is one Use Saved Mapping away.
    internal func load(
        fields: [PluginImportField],
        columns: [String],
        matchKeys: [ImportMatchKey] = [],
        for scope: TableScope,
        read: AnyHashable? = nil,
        appliesSavedMapping: Bool = true
    ) {
        let remembered = store.overrides(for: scope)
        let reloading = table == scope
        var tiers = appliesSavedMapping ? [remembered.mapValues(\.choice)] : []
        if reloading {
            let session = Dictionary(rows.map { ($0.field.name, $0.choice) }, uniquingKeysWith: { first, _ in first })
            tiers.insert(session, at: 0)
        } else if let seed, seed.table == scope {
            tiers.insert(seed.choices, at: 0)
            self.seed = nil
        }
        table = scope
        saved = remembered
        self.columns = columns
        self.matchKeys = matchKeys
        let names = fields.map(\.name)
        apply(ImportColumnMatcher.resolve(fields: names, columns: columns, preferring: tiers), to: fields)
        showsSavedMapping = (reloading ? showsSavedMapping : appliesSavedMapping) && appliesSavedChoice
        loadedRead = read
    }

    internal func matchByName() {
        apply(ImportColumnMatcher.byName(fields: fields, columns: columns))
        showsSavedMapping = false
    }

    internal func matchByPosition() {
        apply(ImportColumnMatcher.byPosition(fields: fields, columns: columns))
        showsSavedMapping = false
    }

    internal func useSavedMapping() {
        apply(savedChoices)
        showsSavedMapping = appliesSavedChoice
    }

    internal func setAllIncluded(_ include: Bool) {
        for index in rows.indices {
            rows[index].choice.include = include
        }
    }

    internal func setChoice(_ choice: ImportFieldChoice, for field: String) {
        guard let index = rows.firstIndex(where: { $0.field.name == field }) else { return }
        rows[index].choice = choice
    }

    // Called when a run starts, whether it succeeds or not, with the plan it runs: a mapping built by hand is the
    // costliest part of the sheet to redo.
    internal func remember(
        fields: [String],
        columns: [String],
        columnMapping: [String: String],
        in scope: TableScope
    ) {
        Self.remember(fields: fields, columns: columns, columnMapping: columnMapping, in: scope, store: store)
        if table == scope {
            saved = store.overrides(for: scope)
        }
    }

    internal static func remember(
        fields: [String],
        columns: [String],
        columnMapping: [String: String],
        in scope: TableScope,
        store: ImportColumnMappingStore = .shared
    ) {
        let choices = fields.map { field in
            columnMapping[field].map { ImportFieldChoice(include: true, column: $0) } ?? .skipped
        }
        let overrides = ImportColumnMatcher.overrides(fields: fields, columns: columns, choices: choices)
        store.remember(overrides, forFields: fields, in: scope)
    }

    private var appliesSavedChoice: Bool {
        !ImportColumnMatcher.restoredFields(saved, fields: fields, columns: columns, choices: choices).isEmpty
    }

    private var savedChoices: [ImportFieldChoice] {
        ImportColumnMatcher.applying(saved, fields: fields, columns: columns)
    }

    private func apply(_ choices: [ImportFieldChoice]) {
        apply(choices, to: rows.map(\.field))
    }

    private func apply(_ choices: [ImportFieldChoice], to fields: [PluginImportField]) {
        rows = zip(fields, choices).map { Row(field: $0, choice: $1) }
    }
}
