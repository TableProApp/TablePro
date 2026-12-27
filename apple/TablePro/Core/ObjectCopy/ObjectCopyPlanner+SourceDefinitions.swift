//
//  ObjectCopyPlanner+SourceDefinitions.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal enum ObjectCopyDefinitionOutcome: Equatable, Sendable {
    case runnable(String)
    case skipped(String)
}

internal struct ObjectCopyDefinitionInput: Sendable {
    internal let id: String
    internal let identity: CompareObjectIdentity
    internal let definition: String
    internal let read: RoutineSourceRead
    internal let targetCarriesIndexes: Bool
    internal let drop: CompareObjectResult?
}

internal enum ObjectCopyDefinitionBuild: Sendable {
    case built(drop: [SyncStatement], create: [SyncStatement], note: String?)
    case refused(String)
}

internal extension ObjectCopyPlanner {
    nonisolated static func definitionBuild(
        for input: ObjectCopyDefinitionInput,
        using builder: SourceObjectSyncBuilder
    ) throws -> ObjectCopyDefinitionBuild {
        var sourceIndexes: [EditableIndexDefinition]?
        var note: String?
        switch SourceObjectIndexCopy.decide(
            for: input.read, targetCarries: input.targetCarriesIndexes, indexSchema: builder.indexSchema
        ) {
        case .none:
            break
        case .write(let indexes):
            sourceIndexes = indexes
        case .leaveOut(let text):
            note = text
        case .refuse(let reason):
            return .refused(reason)
        }
        let create = CompareObjectResult(
            identity: input.identity,
            status: .onlyInSource,
            sourceDefinition: [input.definition],
            sourceIndexes: sourceIndexes
        )
        let drop = try input.drop.map { existing -> [SyncStatement] in
            guard !builder.replacesInPlace(existing.identity, with: create) else { return [] }
            return try builder.build(for: existing, action: .drop)
        } ?? []
        return .built(drop: drop, create: try builder.build(for: create, action: .create), note: note)
    }

    nonisolated static func definitionOutcome(
        _ read: RoutineSourceRead?,
        sentAs scriptText: SQLScriptText
    ) -> ObjectCopyDefinitionOutcome {
        guard let read else { return .skipped(noDefinition) }
        guard let defect = SourceDefinitionDefect.of(read, sentAs: scriptText) else { return .runnable(read.source) }
        switch defect {
        case .unreadable(let reason):
            return .skipped(reason)
        case .empty:
            return .skipped(noDefinition)
        case .notACreateStatement:
            return .skipped(ObjectCopyEligibility.definitionNotExecutableRefusal)
        case .severalStatements:
            return .skipped(defect.reason(on: .source))
        }
    }

    nonisolated static func sourceDefinitionReads(
        for selections: [ObjectCopySelection],
        views: [TableStructureRead],
        triggerTables: [String],
        schema: String?,
        endpointName: String,
        using plugin: any PluginDatabaseDriver
    ) async throws -> [String: RoutineSourceRead] {
        var reads: [String: RoutineSourceRead] = [:]

        let viewSelections = selections.filter { $0.kind == .view || $0.kind == .materializedView }
        if !viewSelections.isEmpty {
            let found = try await CompareMetadataService.readViewDefinitions(
                views, schema: schema, forNewViews: true, using: plugin
            )
            for (selection, read) in pairedByName(viewSelections, found, name: \.name) {
                reads[selection.id] = read
            }
        }

        let routines = selections.filter { $0.kind == .procedure || $0.kind == .function }
        if !routines.isEmpty {
            do {
                let found = try await CompareMetadataService.readRoutineDefinitions(
                    schema: schema, endpointName: endpointName, readsCreationScopes: true, using: plugin
                )
                let paired = pairedByName(routines, found, name: \.name, fits: { selection, read, _ in
                    selection.kind == read.kind && CatalogName.same(selection.signature ?? "", read.signature ?? "")
                })
                for (selection, read) in paired {
                    reads[selection.id] = read
                }
            } catch {
                try reads.merge(listingFailure(error, for: routines), uniquingKeysWith: { _, failed in failed })
            }
        }

        let triggers = selections.filter { $0.kind == .trigger }
        if !triggers.isEmpty {
            do {
                let found = try await CompareMetadataService.readTriggerDefinitions(
                    tables: triggerTables,
                    schema: schema,
                    endpointName: endpointName,
                    readsCreationScopes: true,
                    using: plugin
                )
                let paired = pairedByName(triggers, found, name: \.name, accepts: { selection, read in
                    selection.owner.map { Self.sameFolded($0, read.signature ?? "") } ?? true
                }) { selection, read, exactly in
                    selection.owner.map { owner in
                        exactly
                            ? CatalogName.same(owner, read.signature ?? "")
                            : Self.foldsAlike(owner, read.signature ?? "")
                    } ?? true
                }
                for (selection, read) in paired {
                    reads[selection.id] = read
                }
            } catch {
                try reads.merge(listingFailure(error, for: triggers), uniquingKeysWith: { _, failed in failed })
            }
        }
        return reads
    }

    // Each selection takes the read spelled with its own bytes, then a case-folded one only where the pairing is one
    // to one: PostgreSQL holds quoted `K` and `\u{212A}` (Kelvin) side by side, both fold to `k`, and a fold that
    // reached both would put one object's definition, or rows, in the other.
    nonisolated static func pairedByName<Read>(
        _ selections: [ObjectCopySelection],
        _ reads: [Read],
        name: (Read) -> String,
        rivals: [ObjectCopySelection] = [],
        accepts: (ObjectCopySelection, Read) -> Bool = { _, _ in true },
        fits: (ObjectCopySelection, Read, _ exactly: Bool) -> Bool = { _, _, _ in true }
    ) -> [(ObjectCopySelection, Read)] {
        pairing(selections, reads, name: name, rivals: rivals, accepts: accepts, fits: fits).pairs
    }

    // `pairedByName`, plus the selections a fold reached but could not settle. A target object one of them may
    // stand for is not absent: creating over it, or writing rows into it, could reach an object nobody chose.
    // `rivals` nil means the other side's catalog could not be read whole, so no fold is settled.
    nonisolated static func pairing<Read>(
        _ selections: [ObjectCopySelection],
        _ reads: [Read],
        name: (Read) -> String,
        rivals: [ObjectCopySelection]? = [],
        accepts: (ObjectCopySelection, Read) -> Bool = { _, _ in true },
        fits: (ObjectCopySelection, Read, _ exactly: Bool) -> Bool = { _, _, _ in true }
    ) -> (pairs: [(ObjectCopySelection, Read)], ambiguous: [ObjectCopySelection]) {
        var ambiguous: [ObjectCopySelection] = []
        var pairs: [(ObjectCopySelection, Read)] = []
        var pairedSelections = [Bool](repeating: false, count: selections.count)
        var pairedReads = [Bool](repeating: false, count: reads.count)
        var exact: [String: [Int]] = [:]
        for (index, selection) in selections.enumerated() {
            exact[CatalogName(selection.name).exactKey, default: []].append(index)
        }
        for (readIndex, read) in reads.enumerated() {
            let candidates = exact[CatalogName(name(read)).exactKey] ?? []
            guard let index = candidates.first(where: { !pairedSelections[$0] && fits(selections[$0], read, true) })
            else { continue }
            pairs.append((selections[index], read))
            pairedSelections[index] = true
            pairedReads[readIndex] = true
        }
        // Unique across the whole catalog, not only what the exact pass left: with `Foo` and `foo` both in the
        // target, `FOO` names neither. `rivals` are objects the other side holds unselected, so a folded match also
        // needs one claimant there: Kelvin selected beside an unselected `K` does not land in the target's `K`.
        // Grouped by String, which hashes by canonical form, so a group also holds café composed beside café
        // decomposed and Kelvin beside `k`: a server whose collation equates them sees one name.
        var foldedSelections: [String: [Int]] = [:]
        for index in selections.indices {
            foldedSelections[selections[index].name.lowercased(), default: []].append(index)
        }
        var foldedReads: [String: [Int]] = [:]
        for readIndex in reads.indices {
            foldedReads[name(reads[readIndex]).lowercased(), default: []].append(readIndex)
        }
        var foldedRivals: [String: [ObjectCopySelection]] = [:]
        for rival in rivals ?? [] {
            foldedRivals[rival.name.lowercased(), default: []].append(rival)
        }
        for (key, group) in foldedSelections {
            for index in group where !pairedSelections[index] {
                let selection = selections[index]
                // Unique within the whole group before any spelling is ruled out: with `k` and `K` in the target,
                // Kelvin names neither, though String rules out `K` for being Kelvin's canonical form. So `fits`
                // folds loosely, and `accepts` and `sameFolded` rule on the one candidate left. A selection that
                // reached a candidate and settled none is not absent, so it is not created over or written into.
                let candidates = (foldedReads[key] ?? []).filter { fits(selection, reads[$0], false) }
                guard !candidates.isEmpty else { continue }
                guard rivals != nil, candidates.count == 1, let readIndex = candidates.first, !pairedReads[readIndex],
                      sameFolded(selection.name, name(reads[readIndex])), accepts(selection, reads[readIndex])
                else {
                    ambiguous.append(selection)
                    continue
                }
                // Whole identities, so two triggers named alike on `Orders` and `orders` are two claimants.
                let claimants = group.map { selections[$0] }.filter { fits($0, reads[readIndex], false) }
                var identities = Set(claimants.map(identity))
                for rival in foldedRivals[key] ?? [] where fits(rival, reads[readIndex], false) {
                    identities.insert(identity(rival))
                }
                guard identities.count == 1 else {
                    ambiguous.append(selection)
                    continue
                }
                pairs.append((selection, reads[readIndex]))
                pairedReads[readIndex] = true
                pairedSelections[index] = true
            }
        }
        return (pairs, ambiguous)
    }

    // Name, signature and owner by bytes: a source catalog's own entry for a selection is the same object, whatever
    // kind or schema spelling the selection carries.
    nonisolated private static func identity(_ selection: ObjectCopySelection) -> String {
        [selection.name, selection.signature ?? "", selection.owner ?? ""]
            .map { CatalogName($0).exactKey }
            .joined(separator: "\u{1F}")
    }

    // Case folded as the server folds an unquoted name, but by bytes otherwise: String equates two spellings of é
    // the server keeps apart as two objects. Scalar by scalar, so a difference is only ever a case pair, and never a
    // scalar such as Kelvin `\u{212A}` that is another's canonical form: `\u{212A}EY` and `Key` both lowercase to
    // `key`, yet they are two objects, not one in two cases.
    nonisolated static func sameFolded(_ lhs: String, _ rhs: String) -> Bool {
        if CatalogName.same(lhs, rhs) { return true }
        // The whole name folds alike first, as `foldsAlike` and the overlap check compare it, so the three agree.
        guard foldsAlike(lhs, rhs) else { return false }
        let left = Array(lhs.unicodeScalars)
        let right = Array(rhs.unicodeScalars)
        guard left.count == right.count else { return false }
        return zip(left, right).allSatisfy { pair in
            pair.0 == pair.1 || (isCanonical(pair.0) && isCanonical(pair.1)
                && CatalogName.same(String(pair.0).lowercased(), String(pair.1).lowercased()))
        }
    }

    nonisolated private static func isCanonical(_ scalar: Unicode.Scalar) -> Bool {
        let text = String(scalar)
        return text.precomposedStringWithCanonicalMapping.unicodeScalars.elementsEqual(text.unicodeScalars)
    }

    // The fold alone, Kelvin and `K` included: what counts as a rival when asking whether a fold names one object.
    nonisolated static func foldsAlike(_ lhs: String, _ rhs: String) -> Bool {
        CatalogName.same(lhs.lowercased(), rhs.lowercased())
    }

    /// The source tables a same-engine copy builds its `CREATE TABLE` from, read under the source's
    /// read scope inside the caller's lease: MariaDB renders a TIMESTAMP default in the session's
    /// zone, so the DDL is only right when it is written in the zone it was read in. `isPinned` is
    /// false when the driver has no scope, and the DDL then runs as the session is.
    nonisolated static func pinnedTableReads(
        names: Set<String>,
        schema: String?,
        databaseType: DatabaseType,
        using plugin: any PluginDatabaseDriver
    ) async throws -> (reads: [TableStructureRead], isPinned: Bool) {
        let wanted = Set(names.map { $0.lowercased() })
        let scopes = await VerbatimTransferScopes.open(reading: SessionScopeHandle(plugin))
        do {
            let listed = try await plugin.fetchTables(schema: schema)
            let reads = try await CompareMetadataService.read(
                tables: listed.filter { wanted.contains($0.name.lowercased()) },
                schema: schema,
                profile: .structure,
                narrowed: CompareMetadataService.narrows(listed, to: wanted),
                databaseType: databaseType,
                indexedKinds: SourceObjectIndexes.carriedKinds(on: databaseType),
                using: plugin
            )
            await scopes?.close()
            return (reads, scopes != nil)
        } catch {
            await scopes?.close()
            throw error
        }
    }

    nonisolated private static func listingFailure(
        _ error: Error,
        for selections: [ObjectCopySelection]
    ) throws -> [String: RoutineSourceRead] {
        guard !(error is CancellationError), !Task.isCancelled else { throw CancellationError() }
        let reason = error.localizedDescription
        return Dictionary(
            selections.map { selection in
                (
                    selection.id,
                    RoutineSourceRead(
                        name: selection.name,
                        kind: selection.kind,
                        schema: selection.schema,
                        signature: selection.signature ?? selection.owner,
                        source: "",
                        failure: reason
                    )
                )
            },
            uniquingKeysWith: { first, _ in first }
        )
    }
}

// The objects a target holds, matched by their own spelling first and by `objectKey`'s case fold only while one
// object answers it: a Replace that dropped the folded match could drop an object nobody chose.
internal struct ObjectCopyTargetObjects: Sendable {
    let all: [ObjectCopySelection]
    // Kinds the target could not list, so `all` holds none of them whatever the target has.
    let unlisted: Set<CompareObjectKind>
    let routinesShareOneNamespace: Bool
    // Tables and views by their folded name, built once: the owner and relation checks ask it for every fold.
    private let relations: [String: [ObjectCopySelection]]
    // Triggers by their owner's folded name, so a replace of thousands of tables does not scan the catalog for each.
    private let triggersByOwner: [String: [ObjectCopySelection]]

    init(
        _ objects: [ObjectCopySelection],
        unlisted: Set<CompareObjectKind> = [],
        routinesShareOneNamespace: Bool = true
    ) {
        all = objects
        self.unlisted = unlisted
        self.routinesShareOneNamespace = routinesShareOneNamespace
        relations = Self.relationsByFold(objects)
        triggersByOwner = Dictionary(grouping: objects.filter { $0.kind == .trigger && $0.owner != nil }) {
            ($0.owner ?? "").lowercased()
        }
    }

    func triggers(onFolded owner: String) -> [ObjectCopySelection] {
        triggersByOwner[owner.lowercased()] ?? []
    }

    func relationCount(folding name: String) -> Int {
        relations[name.lowercased()]?.count ?? 0
    }

    // Keyed by String, which compares by canonical form, so Unicode twins share a key.
    private static func relationsByFold(_ objects: [ObjectCopySelection]) -> [String: [ObjectCopySelection]] {
        Dictionary(grouping: objects.filter { [.table, .view, .materializedView].contains($0.kind) }) {
            $0.name.lowercased()
        }
    }

    // Paired as a group, as `pairedByName` pairs tables, so one target object never answers two selections.
    func matched(
        _ selections: [ObjectCopySelection],
        rivals: [ObjectCopySelection]? = []
    ) -> (matches: [ObjectCopySelection: ObjectCopySelection], ambiguous: [ObjectCopySelection]) {
        let sourceRelations = Self.relationsByFold(rivals ?? [])
        let paired = ObjectCopyPlanner.pairing(
            selections, all, name: \.name, rivals: rivals,
            accepts: { selection, object in
                ObjectCopyPlanner.sameFolded(selection.signature ?? "", object.signature ?? "")
                    && ObjectCopyPlanner.sameFolded(selection.owner ?? "", object.owner ?? "")
                    && !ownsElsewhere(selection, object, source: sourceRelations)
                    && !namesAnotherRelation(selection, object, source: sourceRelations)
            }
        ) { selection, object, exactly in
            // The name is `pairing`'s to compare, by fold or by canonical form; here only the rest of the identity.
            exactly
                ? exactKey(selection) == exactKey(object)
                : shape(of: selection) == shape(of: object)
        }
        return (Dictionary(paired.pairs, uniquingKeysWith: { first, _ in first }), paired.ambiguous)
    }

    private func exactKey(_ selection: ObjectCopySelection) -> String {
        ObjectCopyPlanner.exactObjectKey(for: selection, routinesShareOneNamespace: routinesShareOneNamespace)
    }

    // `objectKey` without the name: the family, signature and owner, case folded and compared as String compares,
    // so an owner in another Unicode form counts as a candidate. `accepts` then settles it by bytes, and an owner a
    // collation may equate leaves the trigger unsettled rather than absent.
    private func shape(of selection: ObjectCopySelection) -> [String] {
        [ObjectCopyPlanner.family(of: selection.kind, routinesShareOneNamespace: routinesShareOneNamespace),
         (selection.signature ?? "").lowercased(), (selection.owner ?? "").lowercased()]
    }

    // A trigger on `ORDERS` folded onto one on `orders` may belong to another relation: when the target holds two
    // relations that fold to the owner, Unicode twins included, or one spelled otherwise than the trigger's owner;
    // or when the source holds two, so the fold cannot say which of them the selected trigger is on.
    private func ownsElsewhere(
        _ selection: ObjectCopySelection, _ object: ObjectCopySelection, source: [String: [ObjectCopySelection]]
    ) -> Bool {
        guard let owner = selection.owner, let objectOwner = object.owner, !CatalogName.same(owner, objectOwner)
        else { return false }
        let targets = relations[owner.lowercased()] ?? []
        guard targets.count <= 1, (source[owner.lowercased()] ?? []).count <= 1 else { return true }
        return targets.first.map { !CatalogName.same($0.name, objectOwner) } ?? false
    }

    // Tables and views share one namespace, so a view folded onto the target's `orders` is unsettled while either
    // side holds two relations that fold to its name, a table among them: the fold cannot say which is meant.
    private func namesAnotherRelation(
        _ selection: ObjectCopySelection, _ object: ObjectCopySelection, source: [String: [ObjectCopySelection]]
    ) -> Bool {
        guard [.table, .view, .materializedView].contains(selection.kind), !CatalogName.same(selection.name, object.name)
        else { return false }
        let key = selection.name.lowercased()
        return (relations[key] ?? []).count > 1 || (source[key] ?? []).count > 1
    }

    // True when every pair names its target by the same bytes, so no other source spelling could have claimed it.
    func allExact(_ matches: [ObjectCopySelection: ObjectCopySelection]) -> Bool {
        matches.allSatisfy { exactKey($0.key) == exactKey($0.value) }
    }
}
