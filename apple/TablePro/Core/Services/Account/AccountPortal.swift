//
//  AccountPortal.swift
//  TablePro
//

import Foundation

// Pages of the account portal on the server the core signs in to (tablepro-cloud web/apps/portal/src/routes).
internal struct AccountPortal: Equatable, Sendable {
    let accountURL: URL

    init(server: AccountServer) {
        accountURL = server.accountOrigin
    }

    var portalBilling: URL {
        accountURL.appendingPathComponent("billing")
    }

    // The checkout dialog over Billing, for the account signed in to the portal, as the server's own sign-in links
    // open it. No plan opens Get Pro; utm_source keeps the place on the order as the pricing page's ref does. The portal
    // compares account with the browser's own and offers to switch; it reads nothing else by it.
    func portalBuy(plan: String?, source: String, account: String?) -> URL {
        let query = [
            plan.map { URLQueryItem(name: "plan", value: $0) },
            URLQueryItem(name: "utm_source", value: source),
            account.map { URLQueryItem(name: "account", value: $0) },
        ]
        return accountURL.appendingPathComponent("buy").appending(queryItems: query.compactMap { $0 })
    }

    var portalDevices: URL {
        accountURL.appendingPathComponent("devices")
    }

    var portalSharedLinks: URL {
        accountURL.appendingPathComponent("shared-links")
    }

    func portalTeam(_ teamID: String) -> URL {
        accountURL.appendingPathComponent("teams").appendingPathComponent(teamID)
    }

    func portalTeamBilling(_ teamID: String) -> URL {
        portalTeam(teamID).appendingPathComponent("billing")
    }
}
