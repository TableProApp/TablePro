//
//  StructureDiffEngine+Members.swift
//  TablePro
//
//  Column, primary key, index and foreign key comparison.
//  Indexes and foreign keys are matched on structure rather than on name, so a
//  system-generated name difference never reports an object as changed.
//

import Foundation
import TableProPluginKit

internal extension StructureDiffEngine {
    struct MemberOutcome {
        internal let changes: [SchemaChange]
        internal let notes: [String]
    }

    func columnChanges(
        source: TableStructureSnapshot,
        target: TableStructureSnapshot
    ) -> [SchemaChange] {
        let targetByKey = Dictionary(
            target.columns.map { (options.matchKey($0.name), $0) },
            uniquingKeysWith: { first, _ in first }
        )
        let sourceKeys = Set(source.columns.map { options.matchKey($0.name) })

        var changes: [SchemaChange] = []
        for column in source.columns {
            guard let existing = targetByKey[options.matchKey(column.name)] else {
                changes.append(.addColumn(column))
                continue
            }
            guard columnSignature(column, against: existing) != columnSignature(existing, against: column)
                || incrementDiffers(column, existing)
                || identityKindDiffers(column, existing)
            else { continue }
            changes.append(.modifyColumn(old: existing, new: modifiedColumn(column, replacing: existing)))
        }
        for column in target.columns where !sourceKeys.contains(options.matchKey(column.name)) {
            changes.append(.deleteColumn(column))
        }
        return changes
    }

    // Two formulas are alike only when both were read, and a read-only login on SQL Server reads none.
    func unreadExpressionNotes(source: TableStructureSnapshot, target: TableStructureSnapshot) -> [String] {
        let targetByKey = Dictionary(
            target.columns.map { (options.matchKey($0.name), $0) },
            uniquingKeysWith: { first, _ in first }
        )
        return source.columns.compactMap { column in
            guard let existing = targetByKey[options.matchKey(column.name)],
                  column.isComputed, existing.isComputed,
                  column.hasUnreadExpression || existing.hasUnreadExpression
            else { return nil }
            return String(
                format: String(localized: "The expression of computed column %@ could not be read, so it was not compared."),
                column.name
            )
        }
    }

    func primaryKeyChanges(
        source: TableStructureSnapshot,
        target: TableStructureSnapshot
    ) -> [SchemaChange] {
        let sourceKey = source.primaryKeyColumns
        let targetKey = target.primaryKeyColumns
        guard options.columnListKey(sourceKey) != options.columnListKey(targetKey) else { return [] }
        return [.modifyPrimaryKey(old: targetKey, new: sourceKey)]
    }

    func indexChanges(
        source: TableStructureSnapshot,
        target: TableStructureSnapshot
    ) -> MemberOutcome {
        indexChanges(source: source.indexes, target: target.indexes)
    }

    func indexChanges(
        source: [EditableIndexDefinition],
        target: [EditableIndexDefinition]
    ) -> MemberOutcome {
        let sourceIndexes = source.filter { !$0.isPrimary }
        let targetIndexes = target.filter { !$0.isPrimary }

        var remaining = targetIndexes
        var matches: [UUID: EditableIndexDefinition] = [:]
        for byName in [true, false] {
            for index in sourceIndexes where matches[index.id] == nil {
                guard let position = remaining.firstIndex(where: { pairs(index, $0, byName: byName) }) else { continue }
                matches[index.id] = remaining.remove(at: position)
            }
        }
        var notes: [String] = []
        for index in sourceIndexes {
            guard let matched = matches[index.id] else { continue }
            if index.hasUnreadFilter || matched.hasUnreadFilter {
                notes.append(String(
                    format: String(localized: "The filter of index %@ could not be read, so it was not compared."),
                    index.name
                ))
            }
            guard options.matchKey(matched.name) != options.matchKey(index.name) else { continue }
            notes.append(String(
                format: String(localized: "Index %@ matches %@ on the target but the names differ."),
                index.name, matched.name
            ))
        }
        let unpaired = unpairedIndexChanges(
            missing: sourceIndexes.filter { matches[$0.id] == nil }, extra: remaining, target: target
        )
        return MemberOutcome(changes: unpaired.changes, notes: notes + unpaired.notes)
    }

    // Nothing is dropped on a guess, and nothing is added that can't be written or whose name stays taken. Each index
    // left as it is says why.
    private func unpairedIndexChanges(
        missing: [EditableIndexDefinition],
        extra: [EditableIndexDefinition],
        target: [EditableIndexDefinition]
    ) -> MemberOutcome {
        var notes: [String] = []
        var dropped: [EditableIndexDefinition] = []
        for index in extra {
            if let twin = missing.first(where: { filterIsUnread($0, index) && sameBesidesFilter($0, index) }) {
                notes.append(String(
                    format: String(localized: "Index %1$@ on the target isn't dropped, because it may be the same as %2$@."),
                    index.name, twin.name
                ))
            } else if missing.contains(where: { $0.hasUnreadFilter && $0.name.lowercased() == index.name.lowercased() }) {
                notes.append(String(
                    format: String(localized: "Index %@ on the target isn't dropped, because the one to replace it can't be created."),
                    index.name
                ))
            } else {
                dropped.append(index)
            }
        }

        let droppedIDs = Set(dropped.map(\.id))
        // Without case whatever the option says: MySQL and most SQL Server databases refuse `I2` beside `i2`.
        let takenNames = Set(target.filter { !droppedIDs.contains($0.id) }.map { $0.name.lowercased() })
        var added: [EditableIndexDefinition] = []
        for index in missing {
            if let note = index.notCreatedNote {
                notes.append(note)
            } else if takenNames.contains(index.name.lowercased()) {
                notes.append(String(
                    format: String(localized: "Index %@ isn't created, because the target keeps another index of that name."),
                    index.name
                ))
            } else {
                added.append(index.besideItsTable())
            }
        }
        return MemberOutcome(changes: added.map(SchemaChange.addIndex) + dropped.map(SchemaChange.deleteIndex), notes: notes)
    }

    // A filter one login can't read pairs only with the index of its name, where nothing else says they are the same.
    private func pairs(_ source: EditableIndexDefinition, _ target: EditableIndexDefinition, byName: Bool) -> Bool {
        if byName, options.matchKey(source.name) != options.matchKey(target.name) { return false }
        if filterIsUnread(source, target) { return byName && sameBesidesFilter(source, target) }
        return sameBesidesFilter(source, target)
            && options.normalizedText(source.whereClause) ?? "" == options.normalizedText(target.whereClause) ?? ""
    }

    // With a filter on one side only, the two differ whatever it says.
    private func filterIsUnread(_ source: EditableIndexDefinition, _ target: EditableIndexDefinition) -> Bool {
        source.whereClause?.isEmpty == false && target.whereClause?.isEmpty == false
            && (source.hasUnreadFilter || target.hasUnreadFilter)
    }

    private func sameBesidesFilter(_ source: EditableIndexDefinition, _ target: EditableIndexDefinition) -> Bool {
        indexSignature(source) == indexSignature(target) && Self.agree(source.keyNullsOrder, target.keyNullsOrder)
    }

    // A side that doesn't say its order is no difference.
    private static func agree(_ source: [String]?, _ target: [String]?) -> Bool {
        guard let source, let target else { return true }
        return source == target
    }

    func foreignKeyChanges(
        source: TableStructureSnapshot,
        target: TableStructureSnapshot
    ) -> MemberOutcome {
        var remaining = target.foreignKeys
        var changes: [SchemaChange] = []
        var notes: [String] = []

        for foreignKey in source.foreignKeys {
            let signature = foreignKeySignature(foreignKey)
            guard let position = remaining.firstIndex(where: { foreignKeySignature($0) == signature }) else {
                changes.append(.addForeignKey(foreignKey))
                continue
            }
            let matched = remaining.remove(at: position)
            guard options.matchKey(matched.name) != options.matchKey(foreignKey.name) else { continue }
            notes.append(String(
                format: String(localized: "Foreign key %@ matches %@ on the target but the names differ."),
                foreignKey.name, matched.name
            ))
        }
        for foreignKey in remaining {
            changes.append(.deleteForeignKey(foreignKey))
        }
        return MemberOutcome(changes: changes, notes: notes)
    }
}

private extension StructureDiffEngine {
    /// A collation the comparison does not report as changed is not a change it may make, whether it
    /// ignores collation or finds the two equal. A driver writes a modified column's collation from
    /// the new definition: MySQL restates the whole column to alter any part of it, and PostgreSQL
    /// retypes when the schema-qualified spelling differs, which it does for two collations of one
    /// name in two schemas.
    ///
    /// Only while the column keeps the target's type, because a collation is read on its type: MySQL
    /// refuses `INT CHARACTER SET utf8mb4`, and PostgreSQL `integer COLLATE "C"`.
    func modifiedColumn(
        _ source: EditableColumnDefinition,
        replacing existing: EditableColumnDefinition
    ) -> EditableColumnDefinition {
        // Before the type check: an engine that can retype an identity column still cannot change its seed.
        var column = options.ignoreAutoIncrementSeed ? source.keepingIdentitySeed(of: existing) : source
        // A driver writes every part of the new definition that differs, so a comment that does not count as a difference
        // stays the target's.
        if options.ignoreCommentsAndOwners
            || options.normalizedText(column.comment) == options.normalizedText(existing.comment) {
            column.comment = existing.comment
        }
        guard options.normalizedType(column.dataType) == options.normalizedType(existing.dataType) else {
            return column
        }
        guard options.ignoreCollationAndCharset || collationKey(column) == collationKey(existing) else {
            return column
        }
        return column.keepingCollation(of: existing)
    }

    func collationKey(_ column: EditableColumnDefinition) -> String {
        [options.matchKey(column.charset ?? ""), options.matchKey(column.collation ?? "")]
            .joined(separator: "\u{1F}")
    }

    // An empty option was not read, as Oracle and SAP HANA read none, so it says nothing against the other side's.
    func identityKey(_ column: EditableColumnDefinition, against other: EditableColumnDefinition) -> String {
        func part(_ own: String?, _ theirs: String?) -> String {
            own?.isEmpty == true || theirs?.isEmpty == true ? "" : own ?? ""
        }
        return [
            part(column.identity?.seed, other.identity?.seed),
            part(column.identity?.increment, other.identity?.increment)
        ].joined(separator: "\u{1F}")
    }

    // Compared even when the seed is ignored, since the step decides every later key; one side's nil says nothing.
    func incrementDiffers(_ column: EditableColumnDefinition, _ existing: EditableColumnDefinition) -> Bool {
        guard let increment = column.identity?.increment, let other = existing.identity?.increment,
              !increment.isEmpty, !other.isEmpty else { return false }
        return increment != other
    }

    // Compared even when the seed is ignored; one side's nil says nothing, since SQL Server and DM8 read no kind.
    func identityKindDiffers(_ column: EditableColumnDefinition, _ existing: EditableColumnDefinition) -> Bool {
        guard let kind = column.identity?.kind, let other = existing.identity?.kind else { return false }
        return kind != other
    }

    /// A nullable column behaves the same with a NULL default and with none, and engines report the
    /// pair differently: MySQL and MariaDB spell it `DEFAULT NULL`, PostgreSQL stores no default at
    /// all. Compared as written, every nullable column of a MySQL table reads as changed against the
    /// same table on another engine.
    func comparableDefault(_ column: EditableColumnDefinition) -> String? {
        column.isNullable && column.hasNullDefault ? nil : column.defaultValue
    }

    func columnSignature(_ column: EditableColumnDefinition, against other: EditableColumnDefinition) -> String {
        var parts: [String] = [
            options.matchKey(column.name),
            options.normalizedType(column.dataType),
            String(column.isNullable),
            String(column.autoIncrement),
            String(column.unsigned),
            options.normalizedText(comparableDefault(column)) ?? "",
            options.normalizedText(column.onUpdate) ?? "",
            options.normalizedText(strippedExtra(column.extra)) ?? "",
            column.hasUnreadExpression || other.hasUnreadExpression
                ? "" : options.normalizedText(column.generationExpression) ?? "",
            column.generationKind?.rawValue ?? ""
        ]
        if !options.ignoreCollationAndCharset {
            parts.append(collationKey(column))
        }
        if !options.ignoreAutoIncrementSeed {
            parts.append(identityKey(column, against: other))
        }
        if !options.ignoreCommentsAndOwners {
            parts.append(options.normalizedText(column.comment) ?? "")
        }
        return parts.joined(separator: "\u{1F}")
    }

    // A clustered columnstore index holds every column of its table, and no columnstore index has a key with an order.
    func indexKey(_ index: EditableIndexDefinition) -> String {
        switch index.type.rawValue {
        case "CLUSTERED COLUMNSTORE": ""
        case "NONCLUSTERED COLUMNSTORE": index.columns.map { options.matchKey($0) }.sorted().joined(separator: "\u{1F}")
        default: options.columnListKey(index.columns)
        }
    }

    /// `INCLUDE` columns are compared on their own: they are stored in the index without being part
    /// of its key, so `(a) INCLUDE (b)` and `(a, b)` are different indexes.
    func indexSignature(_ index: EditableIndexDefinition) -> String {
        var parts: [String] = [
            indexKey(index),
            options.columnListKey(index.columns.filter(index.descendingColumns.contains)),
            String(index.isUnique),
            options.matchKey(index.type.rawValue),
            options.columnListKey(index.includedColumns),
            String(index.isHidden)
        ]
        if !options.ignoreCommentsAndOwners {
            parts.append(options.normalizedText(index.catalogComment) ?? "")
        }
        let prefixes = index.columnPrefixes
            .sorted { $0.key.localizedStandardCompare($1.key) == .orderedAscending }
            .map { "\(options.matchKey($0.key)):\($0.value)" }
        parts.append(prefixes.joined(separator: ","))
        return parts.joined(separator: "\u{1F}")
    }

    func foreignKeySignature(_ foreignKey: EditableForeignKeyDefinition) -> String {
        [
            options.columnListKey(foreignKey.columns),
            options.matchKey(foreignKey.referencedTable),
            options.columnListKey(foreignKey.referencedColumns),
            options.matchKey(foreignKey.referencedSchema ?? ""),
            foreignKey.onDelete.rawValue,
            foreignKey.onUpdate.rawValue
        ].joined(separator: "\u{1F}")
    }

    func strippedExtra(_ extra: String?) -> String? {
        guard let extra else { return nil }
        guard options.ignoreAutoIncrementSeed else { return extra }
        return extra.replacingOccurrences(
            of: "auto_increment=[0-9]+",
            with: "auto_increment",
            options: [.regularExpression, .caseInsensitive]
        )
    }
}
