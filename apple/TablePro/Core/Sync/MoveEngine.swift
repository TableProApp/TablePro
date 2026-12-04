//
//  MoveEngine.swift
//  TablePro
//

import Foundation
import TableProFFI

// What a move between providers asks of the core's sync service (core ADR 0054, Moving between providers), so the
// moves are tested over a fake engine.
nonisolated protocol SyncMoveEngine: AnyObject, Sendable {
    func status() -> SyncStatusInfo
    func scopeStatuses() -> [ScopeStatusInfo]
    func syncNow(why: PassReasonTag) async throws
    // A pass of the engine holding the account's keys alone, with no iCloud pass.
    func syncKeysNow() async throws
    func chooseProvider(provider: SyncProviderTag) async throws
    func setCategories(categories: SyncCategoriesArg) async throws
    func keyState() async throws -> KeyStateInfo
    func planMoveToService() async throws -> MovePlanInfo
    func moveToService() async throws
    func moveToServiceWithoutIcloud() async throws
    func planMoveToIcloud() async throws -> MoveBackPlanInfo
    func moveToIcloud(confirmedDeletions: UInt64) async throws
    func planNewIdentity() async throws -> NewIdentityPlanInfo
    func chooseForNewIdentity(choice: NewIdentityChoiceTag, account: String) async throws
    func deleteIcloudZone() async throws
    func openMove() async throws -> OpenMoveInfo?
}

extension SyncService: SyncMoveEngine {}
