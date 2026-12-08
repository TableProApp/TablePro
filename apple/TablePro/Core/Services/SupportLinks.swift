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

    static func url(_ referrer: SupportReferrerArg) -> URL {
        SupportLinks.pricing(referrer)
    }
}
