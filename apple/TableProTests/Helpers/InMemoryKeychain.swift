//
//  InMemoryKeychain.swift
//  TableProTests
//

import Foundation
@testable import TablePro

final class InMemoryKeychain: KeychainStoring, @unchecked Sendable {
    private let lock = NSLock()
    private var store: [String: String] = [:]
    private var refusesRemovals = false

    @discardableResult
    func writeString(_ value: String, forKey key: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        store[key] = value
        return true
    }

    func readStringResult(forKey key: String) -> KeychainStringResult {
        lock.lock()
        defer { lock.unlock() }
        guard let value = store[key] else { return .notFound }
        return .found(value)
    }

    func delete(forKey key: String) {
        lock.lock()
        defer { lock.unlock() }
        store[key] = nil
    }

    func refuseRemovals(_ refuses: Bool) {
        lock.lock()
        defer { lock.unlock() }
        refusesRemovals = refuses
    }

    @discardableResult
    func removeOwnItem(forKey key: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard !refusesRemovals else { return false }
        store[key] = nil
        return true
    }

    func deviceOnlyKeys(endingWith suffix: String) -> [String]? {
        lock.lock()
        defer { lock.unlock() }
        return store.keys.filter { $0.hasSuffix(suffix) }
    }
}
