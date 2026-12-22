//
//  ConnectionStorage+PassLanding.swift
//  TablePro
//

import Foundation
import os

extension ConnectionStorage {
    nonisolated private static let landingLogger = Logger(subsystem: "com.TablePro", category: "ConnectionStorage")

    // A sync pass can have written the library since the caller read `base`. A person's save over that write would
    // rebuild the file from what the caller read and drop the pull, so the save lands on what was pulled instead, and
    // `base` becomes the pulled records. Nil refuses the save.
    func landingOnPass(
        _ saving: [DatabaseConnection],
        madeFrom base: [DatabaseConnection]
    ) -> (saving: [DatabaseConnection], base: [DatabaseConnection])? {
        // A save naming one id twice goes on to the core's refusal, which the landing would hide.
        guard Set(saving.map(\.id)).count == saving.count, readCoreWrites(onlyVerified: true) else { return (saving, base) }
        let pulled = loadConnections()
        guard !lastLoadFailed else { return nil }
        guard let landed = Self.landing(saving, madeFrom: base, on: pulled) else {
            Self.landingLogger.error("Refused a connection save over a pulled change to the same connection")
            return nil
        }
        return (landed, pulled)
    }

    // What `saving` changed from `base`, record by record, over what a pull left. Nil when the pull changed or deleted
    // a record the save changed too: either way one side's change would be lost.
    static func landing(
        _ saving: [DatabaseConnection],
        madeFrom base: [DatabaseConnection],
        on pulled: [DatabaseConnection]
    ) -> [DatabaseConnection]? {
        let baseById = Dictionary(base.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let savingById = Dictionary(saving.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let pulledIds = Set(pulled.map(\.id))
        var landed: [DatabaseConnection] = []
        for record in pulled {
            guard let before = baseById[record.id] else {
                if let saved = savingById[record.id], !saved.isSameRecord(as: record) { return nil }
                landed.append(record)
                continue
            }
            guard let saved = savingById[record.id] else { continue }
            if saved.isSameRecord(as: before) || saved.isSameRecord(as: record) {
                landed.append(record)
            } else if record.isSameRecord(as: before) {
                landed.append(saved)
            } else {
                return nil
            }
        }
        for saved in saving where !pulledIds.contains(saved.id) {
            if let before = baseById[saved.id] {
                guard saved.isSameRecord(as: before) else { return nil }
            } else {
                landed.append(saved)
            }
        }
        return landed
    }

    // A change made to the records as stored now applies over anything a sync pass pulled, field by field.
    func connectionsToChange() -> [DatabaseConnection] {
        readCoreWrites(onlyVerified: true)
        return loadConnections()
    }
}
