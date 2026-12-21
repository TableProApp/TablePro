//
//  ExportProfileStorage.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Format options and the last format persist elsewhere; this keeps the selection a user would rebuild by hand.
struct ExportProfile: Codable, Identifiable, Equatable {
    struct Entry: Codable, Equatable {
        let container: String
        let name: String
        let kind: String
        let optionValues: [Bool]
        let rowScope: PluginExportRowScope
        // Nil in a profile saved before they were kept, whose entry then matches every object of its name and kind.
        let routineKind: String?
        let identity: String?
        let parentTable: String?

        init(
            container: String,
            name: String,
            kind: PluginExportObjectKind,
            optionValues: [Bool],
            rowScope: PluginExportRowScope,
            routineKind: PluginRoutineKind? = nil,
            identity: String? = nil,
            parentTable: String? = nil
        ) {
            self.container = container
            self.name = name
            self.kind = kind.rawValue
            self.optionValues = optionValues
            self.rowScope = rowScope
            self.routineKind = routineKind?.rawValue
            self.identity = identity
            self.parentTable = parentTable
        }

        var key: ExportObjectKey {
            ExportObjectKey(
                container: container, kind: kind, name: name,
                routineKind: routineKind, identity: identity, parentTable: parentTable
            )
        }
    }

    let id: UUID
    var name: String
    var formatId: String
    var entries: [Entry]

    init(id: UUID = UUID(), name: String, formatId: String, entries: [Entry]) {
        self.id = id
        self.name = name
        self.formatId = formatId
        self.entries = entries
    }

    // The entry for an object: the one naming it exactly, or one saved without the parts that tell its twins apart.
    func entry(for key: ExportObjectKey, among grouped: [ExportObjectKey: [Entry]]) -> Entry? {
        guard let candidates = grouped[key.named] else { return nil }
        return candidates.last { $0.key == key } ?? candidates.last { $0.key.admits(key) }
    }

    var entriesByName: [ExportObjectKey: [Entry]] {
        Dictionary(grouping: entries) { $0.key.named }
    }
}

// Device-local: a profile names tables on one server, which the other Mac's connection may not have.
@MainActor
final class ExportProfileStorage {
    static let shared = ExportProfileStorage()

    private let directory: URL
    private var cache: [UUID: [ExportProfile]] = [:]

    init(directory: URL? = nil) {
        self.directory = directory ?? Self.defaultDirectory()
    }

    private static func defaultDirectory() -> URL {
        AppStorageEnvironment.shared.supportDirectory
            .appendingPathComponent("ExportProfiles", isDirectory: true)
    }

    func profiles(for connectionId: UUID) -> [ExportProfile] {
        if let cached = cache[connectionId] { return cached }
        let loaded = load(connectionId)
        cache[connectionId] = loaded
        return loaded
    }

    // Saving under a name that already exists replaces it, so the picker never shows one label twice.
    func save(_ profile: ExportProfile, for connectionId: UUID) {
        var profiles = profiles(for: connectionId)
        if let index = profiles.firstIndex(where: { $0.name == profile.name }) {
            profiles[index] = profile
        } else {
            profiles.append(profile)
        }
        profiles.sort { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
        persist(profiles, for: connectionId)
    }

    func delete(id: UUID, for connectionId: UUID) {
        let profiles = profiles(for: connectionId).filter { $0.id != id }
        persist(profiles, for: connectionId)
    }

    func clear(for connectionId: UUID) {
        persist([], for: connectionId)
    }

    // MARK: - Building and applying

    nonisolated static func makeProfile(
        name: String,
        formatId: String,
        databases: [ExportDatabaseItem]
    ) -> ExportProfile {
        let entries = databases.flatMap { database in
            database.objects.filter(\.isSelected).map { object in
                ExportProfile.Entry(
                    container: database.name,
                    name: object.name,
                    kind: object.kind,
                    optionValues: object.optionValues,
                    rowScope: object.rowScope,
                    routineKind: object.routineKind,
                    identity: object.identity,
                    parentTable: object.parentTable
                )
            }
        }
        return ExportProfile(name: name, formatId: formatId, entries: entries)
    }

    // A gone object stays gone and an unnamed one is deselected, so applying a profile twice gives the same selection.
    nonisolated static func apply(_ profile: ExportProfile, to databases: [ExportDatabaseItem]) -> [ExportDatabaseItem] {
        let entries = profile.entriesByName
        return databases.map { database in
            var updated = database
            updated.objects = database.objects.map { object in
                var applied = object
                let key = ExportObjectKey(container: database.name, object: object)
                guard let entry = profile.entry(for: key, among: entries) else {
                    applied.isSelected = false
                    return applied
                }
                applied.isSelected = true
                applied.optionValues = entry.optionValues
                applied.rowScope = entry.rowScope
                return applied
            }
            return updated
        }
    }

    // Lets the picker say a profile has gone stale instead of silently selecting fewer rows than it names.
    nonisolated static func matchCount(_ profile: ExportProfile, in databases: [ExportDatabaseItem]) -> Int {
        let present = Dictionary(grouping: databases.flatMap { database in
            database.objects.map { ExportObjectKey(container: database.name, object: $0) }
        }) { $0.named }
        return profile.entries.count { entry in
            present[entry.key.named]?.contains { entry.key.admits($0) } == true
        }
    }

    // MARK: - Persistence

    private func file(for connectionId: UUID) -> JSONFileStore<[ExportProfile]> {
        JSONFileStore(url: directory.appendingPathComponent("\(connectionId.uuidString).json"))
    }

    private func load(_ connectionId: UUID) -> [ExportProfile] {
        file(for: connectionId).read().value ?? []
    }

    private func persist(_ profiles: [ExportProfile], for connectionId: UUID) {
        cache[connectionId] = profiles
        let store = file(for: connectionId)
        guard !profiles.isEmpty else {
            try? store.remove()
            return
        }
        try? store.write(profiles)
    }
}
