//
//  ExportObjectCache.swift
//  TablePro
//

import Foundation
import TableProPluginKit

/// One database's routine, trigger and type lists, held for the life of a single export.
///
/// A driver addresses a routine, trigger or type through the info object it handed out, and that
/// object carries an opaque identity an export item cannot reproduce. Every DDL read therefore has
/// to match its item back onto the driver's own object, and without this each read would re-list
/// the whole database.
actor ExportObjectCache {
    private var routinesByDatabase: [CatalogName: [PluginRoutineInfo]] = [:]
    private var triggersByDatabase: [CatalogName: [PluginTriggerInfo]] = [:]
    private var userTypesByDatabase: [CatalogName: [PluginUserDefinedTypeInfo]] = [:]
    private var eventsByDatabase: [CatalogName: [PluginEventInfo]] = [:]
    private var sequencesByDatabase: [CatalogName: [PluginSequenceInfo]] = [:]

    func routines(
        forDatabase database: String,
        load: () async throws -> [PluginRoutineInfo]
    ) async throws -> [PluginRoutineInfo] {
        if let cached = routinesByDatabase[CatalogName(database)] { return cached }
        let loaded = try await load()
        routinesByDatabase[CatalogName(database)] = loaded
        return loaded
    }

    func triggers(
        forDatabase database: String,
        load: () async throws -> [PluginTriggerInfo]
    ) async throws -> [PluginTriggerInfo] {
        if let cached = triggersByDatabase[CatalogName(database)] { return cached }
        let loaded = try await load()
        triggersByDatabase[CatalogName(database)] = loaded
        return loaded
    }

    func events(
        forDatabase database: String,
        load: () async throws -> [PluginEventInfo]
    ) async throws -> [PluginEventInfo] {
        if let cached = eventsByDatabase[CatalogName(database)] { return cached }
        let loaded = try await load()
        eventsByDatabase[CatalogName(database)] = loaded
        return loaded
    }

    func sequences(
        forDatabase database: String,
        load: () async throws -> [PluginSequenceInfo]
    ) async throws -> [PluginSequenceInfo] {
        if let cached = sequencesByDatabase[CatalogName(database)] { return cached }
        let loaded = try await load()
        sequencesByDatabase[CatalogName(database)] = loaded
        return loaded
    }

    func userTypes(
        forDatabase database: String,
        load: () async throws -> [PluginUserDefinedTypeInfo]
    ) async throws -> [PluginUserDefinedTypeInfo] {
        if let cached = userTypesByDatabase[CatalogName(database)] { return cached }
        let loaded = try await load()
        userTypesByDatabase[CatalogName(database)] = loaded
        return loaded
    }
}
