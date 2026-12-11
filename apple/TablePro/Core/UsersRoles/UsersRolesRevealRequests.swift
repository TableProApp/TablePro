//
//  UsersRolesRevealRequests.swift
//  TablePro
//

import Combine
import Foundation
import TableProPluginKit

// Show in Users & Roles: the role to select and the object to show it on. The tab may not exist yet or may live in
// another window, so a request waits here per connection until that tab has loaded its list and takes it.
@MainActor
final class UsersRolesRevealRequests {
    static let shared = UsersRolesRevealRequests()

    struct Request: Equatable {
        let principal: PluginPrincipalRef
        let scope: PluginPrivilegeScope?
    }

    let posted = PassthroughSubject<UUID, Never>()
    private var pending: [UUID: Request] = [:]

    func post(_ request: Request, connectionId: UUID) {
        pending[connectionId] = request
        posted.send(connectionId)
    }

    func take(connectionId: UUID) -> Request? {
        pending.removeValue(forKey: connectionId)
    }
}
