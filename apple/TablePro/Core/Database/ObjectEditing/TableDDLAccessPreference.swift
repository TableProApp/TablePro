//
//  TableDDLAccessPreference.swift
//  TablePro
//

import Combine
import Foundation

// View > Include Owner and Privileges: whether a table's DDL carries its OWNER TO and GRANT statements. On by
// default, as pg_dump writes them; off gives a copy for a server with other roles. Export keeps its own options.
enum TableDDLAccessPreference {
    static let key = "tableDDLIncludesOwnerAndPrivileges"

    @MainActor static let changed = PassthroughSubject<Bool, Never>()

    static var isIncluded: Bool {
        AppStorageEnvironment.shared.defaults.object(forKey: key) as? Bool ?? true
    }

    @MainActor
    static func toggle() {
        let included = !isIncluded
        AppStorageEnvironment.shared.defaults.set(included, forKey: key)
        changed.send(included)
    }
}
