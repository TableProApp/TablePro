//
//  KeychainHelper.swift
//  TablePro
//

import Foundation
import os
import Security

enum KeychainResult: Sendable, Equatable {
    case found(Data)
    case notFound
    case locked
    case userCancelled
    case authFailed
    case error(OSStatus)
}

enum KeychainStringResult: Sendable, Equatable {
    case found(String)
    case notFound
    case locked
    case userCancelled
    case authFailed
    case error(OSStatus)
}

protocol KeychainStoring: Sendable {
    @discardableResult
    func writeString(_ value: String, forKey key: String) -> Bool
    // deviceOnly keeps the item out of iCloud Keychain whatever the password sync setting says.
    @discardableResult
    func writeString(_ value: String, forKey key: String, deviceOnly: Bool) -> Bool
    func readStringResult(forKey key: String) -> KeychainStringResult
    // deviceOnly reads this Mac's own item before one iCloud Keychain delivered.
    func readStringResult(forKey key: String, deviceOnly: Bool) -> KeychainStringResult
    func delete(forKey key: String)
    // deviceOnly removes this Mac's own item and leaves the one iCloud Keychain holds, which every device shares.
    func delete(forKey key: String, deviceOnly: Bool)
    // As delete(forKey:deviceOnly: true), and false when the keychain refused the removal; an item that was not there
    // counts as removed.
    @discardableResult
    func removeOwnItem(forKey key: String) -> Bool
    // Removes the iCloud Keychain copy, which removes it from every device. Refused while this Mac has no item of its own.
    @discardableResult
    func removeSyncedCopy(forKey key: String) -> Bool
    // This Mac's own items whose key ends with the suffix, such as everything one connection id owns. Nil when the
    // keychain could not be read, as while it is locked.
    func deviceOnlyKeys(endingWith suffix: String) -> [String]?
    // Gives each iCloud Keychain item an item of this Mac's own where it has none, and leaves the iCloud item in place.
    // False when an item could not be read or written, so the caller tries again.
    func addDeviceOnlyCopies() -> Bool
    // How many times the item was written or removed here, never going back; nil from a store that does not count.
    func writes(forKey key: String) -> UInt64?
}

extension KeychainStoring {
    func readStringResult(forKey key: String, deviceOnly: Bool) -> KeychainStringResult {
        readStringResult(forKey: key)
    }

    func delete(forKey key: String, deviceOnly: Bool) {
        delete(forKey: key)
    }

    @discardableResult
    func removeOwnItem(forKey key: String) -> Bool {
        delete(forKey: key, deviceOnly: true)
        return true
    }

    @discardableResult
    func writeString(_ value: String, forKey key: String, deviceOnly: Bool) -> Bool {
        writeString(value, forKey: key)
    }

    // A store with one item per key has no synced copy apart from the one it holds.
    @discardableResult
    func removeSyncedCopy(forKey key: String) -> Bool {
        true
    }

    func deviceOnlyKeys(endingWith suffix: String) -> [String]? {
        []
    }

    func addDeviceOnlyCopies() -> Bool {
        true
    }

    func writes(forKey key: String) -> UInt64? {
        nil
    }
}

// Each item's count of writes and removals, kept beside the Keychain because a removed item keeps nothing. It only
// grows, so a secret saved and cleared again between two of the core's reads still reads as changed (core ADR 0121).
nonisolated protocol KeychainWriteCounting: Sendable {
    func count(forKey key: String) -> UInt64
    func noteWrite(forKey key: String)
}

nonisolated final class DefaultsKeychainWriteCounts: KeychainWriteCounting, @unchecked Sendable {
    static let countsKeyPrefix = "com.TablePro.keychainWrites."

    // One entry per item, so a write of one item never rewrites another's count. Every helper of a service shares the
    // entries, so one lock covers them all.
    private static let lock = NSLock()

    private let prefix: String
    private let defaults: @Sendable () -> UserDefaults

    init(service: String, defaults: @escaping @Sendable () -> UserDefaults = { AppStorageEnvironment.shared.defaults }) {
        prefix = Self.countsKeyPrefix + service + "/"
        self.defaults = defaults
    }

    func count(forKey key: String) -> UInt64 {
        Self.lock.withLock { UInt64(max(0, defaults().integer(forKey: prefix + key))) }
    }

    func noteWrite(forKey key: String) {
        Self.lock.withLock {
            let store = defaults()
            store.set(store.integer(forKey: prefix + key) + 1, forKey: prefix + key)
        }
    }
}

struct KeychainCopiedItem: Sendable {
    let status: OSStatus
    let data: Data?
    let modified: Date?
}

protocol KeychainItemStore: Sendable {
    func add(_ attributes: [String: Any]) -> OSStatus
    func update(_ query: [String: Any], attributes: [String: Any]) -> OSStatus
    // The first item the query matches, with its data and modification date.
    func copyItem(_ query: [String: Any]) -> KeychainCopiedItem
    func delete(_ query: [String: Any]) -> OSStatus
    func accounts(_ query: [String: Any]) -> [String]
    // With the status, so a locked keychain is not read as one holding nothing.
    func accountList(_ query: [String: Any]) -> KeychainAccountList
}

struct KeychainAccountList: Sendable {
    let status: OSStatus
    let accounts: [String]
}

extension KeychainItemStore {
    func accounts(_ query: [String: Any]) -> [String] {
        accountList(query).accounts
    }

    func accountList(_ query: [String: Any]) -> KeychainAccountList {
        KeychainAccountList(status: errSecSuccess, accounts: [])
    }
}

struct SystemKeychainItemStore: KeychainItemStore {
    func add(_ attributes: [String: Any]) -> OSStatus {
        SecItemAdd(attributes as CFDictionary, nil)
    }

    func update(_ query: [String: Any], attributes: [String: Any]) -> OSStatus {
        SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
    }

    func copyItem(_ query: [String: Any]) -> KeychainCopiedItem {
        var query = query
        query[kSecReturnData as String] = true
        query[kSecReturnAttributes as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        let item = result as? [String: Any]
        return KeychainCopiedItem(
            status: status,
            data: item?[kSecValueData as String] as? Data,
            modified: item?[kSecAttrModificationDate as String] as? Date
        )
    }

    func delete(_ query: [String: Any]) -> OSStatus {
        SecItemDelete(query as CFDictionary)
    }

    func accountList(_ query: [String: Any]) -> KeychainAccountList {
        var query = query
        query[kSecReturnAttributes as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitAll
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess else {
            return KeychainAccountList(status: status == errSecItemNotFound ? errSecSuccess : status, accounts: [])
        }
        let items = result as? [[String: Any]] ?? []
        return KeychainAccountList(
            status: status,
            accounts: items.compactMap { $0[kSecAttrAccount as String] as? String }
        )
    }
}

final class KeychainHelper: KeychainStoring {
    static let shared = KeychainHelper()
    static let passwordSyncEnabledKey = "com.TablePro.keychainPasswordSyncEnabled"

    private let service: String
    private let accessGroup: String? = KeychainHelper.resolveAccessGroup()
    private static let logger = Logger(subsystem: "com.TablePro", category: "KeychainHelper")

    private static let accessGroupSuffix = ".com.TablePro.shared"
    private static let teamPrefixedGroupPattern = #"^[A-Z0-9]{10}\..+"#

    static func resolveAccessGroup() -> String? {
        guard let task = SecTaskCreateFromSelf(nil),
              let groups = SecTaskCopyValueForEntitlement(task, "keychain-access-groups" as CFString, nil) as? [String]
        else { return nil }
        let candidate = groups.first { $0.hasSuffix(accessGroupSuffix) } ?? groups.first
        guard let candidate,
              candidate.range(of: teamPrefixedGroupPattern, options: .regularExpression) != nil
        else { return nil }
        return candidate
    }

    // Off for a credential bound to this Mac, which another Mac must never receive through iCloud.
    private let followsPasswordSync: Bool
    private let passwordSyncSetting: @Sendable () -> Bool
    private let provider: any KeychainProviderRecord
    private let items: any KeychainItemStore
    private let writeCounts: any KeychainWriteCounting
    // A removal and a copy of the same item never interleave, so a copy cannot bring back what was just removed.
    private let copyLock = NSLock()

    // Nil while the password sync switch decides.
    private var tableProSync: KeychainProviderState? {
        guard followsPasswordSync else { return nil }
        let state = provider.state
        return state.onTableProSync ? state : nil
    }

    private var isPasswordSyncEnabled: Bool {
        followsPasswordSync && passwordSyncSetting() && tableProSync == nil
    }

    // A profile that leaves iCloud out, ICloudSyncAllowed=false included, writes every item device-only from then on;
    // items already synced stay and stay readable, since deleting one deletes it on every device (core ADR 0055).
    static func storedPasswordSyncSetting(policy: any ManagedPolicyReading = ManagedPolicyReader.shared) -> Bool {
        SyncProviderPolicy.iCloud(ManagedPolicySnapshot(reading: policy)).isAllowed
            && AppStorageEnvironment.shared.defaults.bool(forKey: passwordSyncEnabledKey)
    }

    init(
        service: String = "com.TablePro",
        followsPasswordSync: Bool = true,
        passwordSyncSetting: @escaping @Sendable () -> Bool = { KeychainHelper.storedPasswordSyncSetting() },
        provider: any KeychainProviderRecord = DefaultsKeychainProviderRecord(),
        items: any KeychainItemStore = SystemKeychainItemStore(),
        writeCounts: (any KeychainWriteCounting)? = nil
    ) {
        self.service = service
        self.followsPasswordSync = followsPasswordSync
        self.passwordSyncSetting = passwordSyncSetting
        self.provider = provider
        self.items = items
        self.writeCounts = writeCounts ?? DefaultsKeychainWriteCounts(service: service)
    }

    // MARK: - Data API

    @discardableResult
    func write(_ data: Data, forKey key: String) -> Bool {
        write(data, forKey: key, deviceOnly: false)
    }

    // Synchronizable is part of an item's identity, so a key can hold a synced and a local item at once. The write
    // goes to the one the setting selects. A synced item is never removed here: deleting it reaches every device.
    @discardableResult
    func write(_ data: Data, forKey key: String, deviceOnly: Bool) -> Bool {
        copyLock.withLock { writeUnlocked(data, forKey: key, deviceOnly: deviceOnly) }
    }

    private func writeUnlocked(_ data: Data, forKey key: String, deviceOnly: Bool) -> Bool {
        let synchronizable = !deviceOnly && isPasswordSyncEnabled
        let accessible = accessibility(forSync: synchronizable)
        let target = itemQuery(forKey: key, synchronizable: synchronizable)

        var status = items.update(target, attributes: [
            kSecValueData as String: data,
            kSecAttrAccessible as String: accessible
        ])
        if status == errSecItemNotFound {
            var attributes = target
            attributes[kSecValueData as String] = data
            attributes[kSecAttrAccessible as String] = accessible
            status = items.add(attributes)
        }

        if status != errSecSuccess {
            log(status: status, operation: "write", key: key)
            return false
        }
        writeCounts.noteWrite(forKey: key)

        if tableProSync != nil {
            provider.noteSavedHere(key)
        }
        if synchronizable {
            let stale = items.delete(itemQuery(forKey: key, synchronizable: false))
            if stale != errSecSuccess, stale != errSecItemNotFound {
                log(status: stale, operation: "remove the local copy", key: key)
            }
        }
        return true
    }

    func read(forKey key: String) -> KeychainResult {
        read(forKey: key, deviceOnly: false)
    }

    // With sync on, a newer local item is a save made while sync was off; with sync off, this Mac's own item always wins.
    // On TablePro Sync a secret removed here stays removed: once every iCloud item has a copy here no read falls back to
    // one, and before that only to one not removed here.
    func read(forKey key: String, deviceOnly: Bool) -> KeychainResult {
        let prefersSynced = !deviceOnly && isPasswordSyncEnabled
        let first = items.copyItem(itemQuery(forKey: key, synchronizable: prefersSynced))
        guard first.status == errSecItemNotFound else {
            guard first.status == errSecSuccess, prefersSynced else {
                return result(for: first, key: key)
            }
            let other = items.copyItem(itemQuery(forKey: key, synchronizable: !prefersSynced))
            return result(for: Self.isNewer(other, than: first) ? other : first, key: key)
        }
        if let state = tableProSync, state.deviceCopiesAdded || provider.isRemovedHere(key) {
            return .notFound
        }

        var fallback = baseQuery(forKey: key)
        fallback[kSecAttrSynchronizable as String] = kSecAttrSynchronizableAny
        return result(for: items.copyItem(fallback), key: key)
    }

    private static func isNewer(_ candidate: KeychainCopiedItem, than current: KeychainCopiedItem) -> Bool {
        guard candidate.status == errSecSuccess, let candidateDate = candidate.modified,
              let currentDate = current.modified else { return false }
        return candidateDate > currentDate
    }

    private func result(for copied: KeychainCopiedItem, key: String) -> KeychainResult {
        switch copied.status {
        case errSecSuccess:
            if let data = copied.data {
                return .found(data)
            }
            return .notFound
        case errSecItemNotFound:
            return .notFound
        case errSecInteractionNotAllowed:
            Self.logger.warning("Keychain locked (before first unlock) for '\(key, privacy: .public)'")
            return .locked
        case errSecUserCanceled:
            Self.logger.notice("Keychain prompt cancelled for '\(key, privacy: .public)'")
            return .userCancelled
        case errSecAuthFailed:
            Self.logger.warning("Keychain auth failed for '\(key, privacy: .public)'")
            return .authFailed
        default:
            log(status: copied.status, operation: "read", key: key)
            return .error(copied.status)
        }
    }

    func delete(forKey key: String) {
        delete(forKey: key, deviceOnly: false)
    }

    func deviceOnlyKeys(endingWith suffix: String) -> [String]? {
        var query = baseQuery(forKey: "")
        query.removeValue(forKey: kSecAttrAccount as String)
        let listed = items.accountList(query)
        guard listed.status == errSecSuccess || listed.status == errSecItemNotFound else { return nil }
        return listed.accounts.filter { $0.hasSuffix(suffix) }
    }

    // On TablePro Sync only this Mac's own item goes: the iCloud one belongs to the devices still on iCloud.
    func delete(forKey key: String, deviceOnly: Bool) {
        copyLock.withLock {
            guard let state = tableProSync else {
                var query = baseQuery(forKey: key)
                if !deviceOnly {
                    query[kSecAttrSynchronizable as String] = kSecAttrSynchronizableAny
                }
                deleteItems(query, key: key)
                return
            }
            // The removal is noted first: a quit between the two then leaves this Mac's item and a note a save clears,
            // never a removed item whose iCloud copy reads back.
            if !state.deviceCopiesAdded {
                provider.noteRemovedHere(key)
            }
            deleteItems(baseQuery(forKey: key), key: key)
        }
    }

    @discardableResult
    func removeOwnItem(forKey key: String) -> Bool {
        copyLock.withLock {
            if let state = tableProSync, !state.deviceCopiesAdded {
                provider.noteRemovedHere(key)
            }
            return deleteItems(baseQuery(forKey: key), key: key)
        }
    }

    // Only a removal that took an item counts: an editor that saves an empty field deletes what was never there.
    @discardableResult
    private func deleteItems(_ query: [String: Any], key: String) -> Bool {
        let status = items.delete(query)
        if status != errSecSuccess, status != errSecItemNotFound {
            log(status: status, operation: "delete", key: key)
            return false
        }
        if status == errSecSuccess {
            writeCounts.noteWrite(forKey: key)
        }
        return true
    }

    func writes(forKey key: String) -> UInt64? {
        writeCounts.count(forKey: key)
    }

    @discardableResult
    func removeSyncedCopy(forKey key: String) -> Bool {
        if tableProSync != nil {
            return true
        }
        let own = items.copyItem(itemQuery(forKey: key, synchronizable: false))
        guard own.status == errSecSuccess, own.data != nil else {
            log(status: own.status, operation: "find the local copy before removing the synced one", key: key)
            return false
        }
        let status = items.delete(itemQuery(forKey: key, synchronizable: true))
        guard status == errSecSuccess || status == errSecItemNotFound else {
            log(status: status, operation: "remove the synced copy", key: key)
            return false
        }
        return true
    }

    func addDeviceOnlyCopies() -> Bool {
        var query = baseQuery(forKey: "")
        query.removeValue(forKey: kSecAttrAccount as String)
        query[kSecAttrSynchronizable as String] = true
        let listed = items.accountList(query)
        guard listed.status == errSecSuccess else {
            log(status: listed.status, operation: "list the iCloud Keychain items", key: "")
            return false
        }
        var complete = true
        for key in Set(listed.accounts).sorted() where !addDeviceOnlyCopy(forKey: key) {
            complete = false
        }
        return complete
    }

    private func addDeviceOnlyCopy(forKey key: String) -> Bool {
        copyLock.withLock { addDeviceOnlyCopyUnlocked(forKey: key) }
    }

    // Off TablePro Sync again, a copy still under way stops: the password sync switch decides from then on.
    private func addDeviceOnlyCopyUnlocked(forKey key: String) -> Bool {
        if tableProSync == nil || provider.isRemovedHere(key) {
            return true
        }
        let own = items.copyItem(itemQuery(forKey: key, synchronizable: false))
        guard own.status == errSecItemNotFound else {
            return own.status == errSecSuccess
        }
        let synced = items.copyItem(itemQuery(forKey: key, synchronizable: true))
        guard synced.status == errSecSuccess, let data = synced.data else {
            return synced.status == errSecItemNotFound
        }
        var attributes = itemQuery(forKey: key, synchronizable: false)
        attributes[kSecValueData as String] = data
        attributes[kSecAttrAccessible as String] = accessibility(forSync: false)
        let status = items.add(attributes)
        guard status == errSecSuccess || status == errSecDuplicateItem else {
            log(status: status, operation: "copy an iCloud Keychain item to this Mac", key: key)
            return false
        }
        if status == errSecSuccess {
            writeCounts.noteWrite(forKey: key)
        }
        return true
    }

    // MARK: - String Convenience

    @discardableResult
    func writeString(_ value: String, forKey key: String) -> Bool {
        guard let data = value.data(using: .utf8) else {
            Self.logger.error("UTF-8 encode failed for '\(key, privacy: .public)'")
            return false
        }
        return write(data, forKey: key, deviceOnly: false)
    }

    @discardableResult
    func writeString(_ value: String, forKey key: String, deviceOnly: Bool) -> Bool {
        guard let data = value.data(using: .utf8) else {
            Self.logger.error("UTF-8 encode failed for '\(key, privacy: .public)'")
            return false
        }
        return write(data, forKey: key, deviceOnly: deviceOnly)
    }

    func readString(forKey key: String) -> String? {
        if case .found(let value) = readStringResult(forKey: key) {
            return value
        }
        return nil
    }

    func readStringResult(forKey key: String) -> KeychainStringResult {
        readStringResult(forKey: key, deviceOnly: false)
    }

    func readStringResult(forKey key: String, deviceOnly: Bool) -> KeychainStringResult {
        switch read(forKey: key, deviceOnly: deviceOnly) {
        case .found(let data):
            guard let value = String(data: data, encoding: .utf8) else {
                Self.logger.error("UTF-8 decode failed for '\(key, privacy: .public)'")
                return .error(errSecDecode)
            }
            return .found(value)
        case .notFound: return .notFound
        case .locked: return .locked
        case .userCancelled: return .userCancelled
        case .authFailed: return .authFailed
        case .error(let status): return .error(status)
        }
    }

    // MARK: - Private

    // No synchronizable key matches local items only, in the file-based keychain too.
    private func itemQuery(forKey key: String, synchronizable: Bool) -> [String: Any] {
        var query = baseQuery(forKey: key)
        if synchronizable {
            query[kSecAttrSynchronizable as String] = true
        }
        return query
    }

    private func baseQuery(forKey key: String) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key
        ]
        if Self.canUseDataProtectionKeychain {
            query[kSecUseDataProtectionKeychain as String] = true
        }
        if let accessGroup {
            query[kSecAttrAccessGroup as String] = accessGroup
        }
        return query
    }

    private static let canUseDataProtectionKeychain: Bool = {
        #if DEBUG
        guard let task = SecTaskCreateFromSelf(nil),
              SecTaskCopyValueForEntitlement(task, "com.apple.application-identifier" as CFString, nil) != nil
        else {
            logger.warning("No application-identifier entitlement; falling back to the file-based keychain (DEBUG build)")
            return false
        }
        return true
        #else
        return true
        #endif
    }()

    private func accessibility(forSync synchronizable: Bool) -> CFString {
        synchronizable
            ? kSecAttrAccessibleAfterFirstUnlock
            : kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
    }

    private func log(status: OSStatus, operation: String, key: String) {
        let message = SecCopyErrorMessageString(status, nil) as String? ?? "OSStatus \(status)"
        Self.logger.error(
            "Keychain \(operation, privacy: .public) failed for '\(key, privacy: .public)': \(message, privacy: .public)"
        )
    }
}
