//
//  SupportLinks.swift
//  TablePro
//

import Foundation
import TableProFFI

// The core builds every purchase and support address and names every referrer, so the three apps send the site and
// usage data the same codes. The place a link was clicked is a `SupportReferrerArg`; a gate is
// `.gate(feature: feature.rawValue)`, by its feature code.
internal enum SupportLinks {
    internal static let licensingGuide = url(licensingGuideUrl())

    internal static func pricing(_ referrer: SupportReferrerArg) -> URL {
        url(supportPageUrl(page: .pricing, referrer: referrer))
    }

    internal static func sponsors(_ referrer: SupportReferrerArg) -> URL {
        url(supportPageUrl(page: .sponsors, referrer: referrer))
    }

    // What usage data calls the place.
    internal static func code(_ referrer: SupportReferrerArg) -> String {
        supportReferrerCode(referrer: referrer)
    }

    // The core joins a fixed https page and a code of letters, digits and dashes, which always parses.
    private static func url(_ address: String) -> URL {
        guard let url = URL(string: address) else {
            preconditionFailure("The core built an address that is no URL: \(address)")
        }
        return url
    }
}

// Every place that asks the person to buy reads this label and opens this page; the referrer only names the place.
internal enum LicensePurchase {
    static var title: String {
        String(localized: "Buy a License")
    }

    // The pricing page checks out a guest, whose order goes to the account of the email that paid, so a signed-in
    // account buys through the portal's checkout, which buys for the account signed in there.
    static func url(_ referrer: SupportReferrerArg, state: AccountState) -> URL {
        guard buysForAccount(state) else { return SupportLinks.pricing(referrer) }
        return AccountPortal(server: state.server).portalBuy(
            plan: plan(for: referrer, state: state),
            source: SupportLinks.code(referrer),
            account: state.entitlement?.accountID
        )
    }

    static func hint(state: AccountState) -> String {
        buysForAccount(state)
            ? String(localized: "Opens checkout for your account in your browser.")
            : String(localized: "Opens the pricing page in your browser.")
    }

    static func offer(_ referrer: SupportReferrerArg, state: AccountState) -> LicensePurchaseOffer {
        LicensePurchaseOffer(referrer: referrer, title: title, url: url(referrer, state: state), hint: hint(state: state))
    }

    // A company server's portal sells nothing.
    private static func buysForAccount(_ state: AccountState) -> Bool {
        state.isSignedIn && state.server.isProduction
    }

    // A gate sells the plan the server's catalog says unlocks its feature; anywhere else the portal opens Get Pro.
    private static func plan(for referrer: SupportReferrerArg, state: AccountState) -> String? {
        guard case .gate(let code) = referrer, let feature = ProFeature(rawValue: code) else { return nil }
        return state.plans[feature]
    }
}

// What a buy control shows and opens. Only LicensePurchase makes one, and a surface's model hands it to the control, so a
// test reads what the surface offers.
internal struct LicensePurchaseOffer: Equatable {
    let referrer: SupportReferrerArg
    let title: String
    let url: URL
    let hint: String

    fileprivate init(referrer: SupportReferrerArg, title: String, url: URL, hint: String) {
        self.referrer = referrer
        self.title = title
        self.url = url
        self.hint = hint
    }
}
