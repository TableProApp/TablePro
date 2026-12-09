//
//  SupportLinksTests.swift
//  TablePro
//
//  The attribution parameter is the one part of the support links that can rot in silence: a link
//  that opens the right page with the wrong shape looks identical to a working one. The core builds
//  them; these pin what the Mac receives from it.
//

import Foundation
@testable import TablePro
import TableProFFI
import Testing

struct SupportLinksTests {
    private static let everyReferrer: [SupportReferrerArg] =
        [.ask, .support, .sidebar, .welcome, .about, .settings, .share]
            + ProFeature.allCases.map { .gate(feature: $0.rawValue) }

    private static func components(_ url: URL) -> URLComponents? {
        URLComponents(url: url, resolvingAgainstBaseURL: false)
    }

    @Test("Every pricing link carries its ref in the query and still lands on the pricing section")
    func pricingLinksAreTagged() throws {
        for referrer in Self.everyReferrer {
            let url = SupportLinks.pricing(referrer)
            let parts = try #require(Self.components(url))

            #expect(parts.host == "tablepro.app")
            #expect(parts.fragment == "pricing")
            #expect(parts.queryItems == [URLQueryItem(name: "ref", value: SupportLinks.code(referrer))])
        }
    }

    /// Written `#pricing?ref=…` the parameter is part of the fragment, which never reaches the
    /// server and never appears in `location.search`, so nothing can read it. The query has to
    /// come first.
    @Test("No pricing link hides its parameter inside the fragment")
    func pricingQueryPrecedesTheFragment() throws {
        for referrer in Self.everyReferrer {
            let address = SupportLinks.pricing(referrer).absoluteString
            let query = try #require(address.firstIndex(of: "?"))
            let fragment = try #require(address.firstIndex(of: "#"))

            #expect(query < fragment)
        }
    }

    /// GitHub Sponsors reads `metadata_<key>` and ignores `ref`, and it caps a value at 100
    /// characters of alphanumerics, dashes and underscores.
    @Test("Every sponsor link uses the parameter GitHub Sponsors actually records")
    func sponsorLinksUseGitHubMetadata() throws {
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-_"))

        for referrer in Self.everyReferrer {
            let url = SupportLinks.sponsors(referrer)
            let parts = try #require(Self.components(url))
            let code = SupportLinks.code(referrer)

            #expect(parts.host == "github.com")
            #expect(parts.path == "/sponsors/datlechin")
            #expect(parts.queryItems == [URLQueryItem(name: "metadata_campaign", value: code)])
            #expect(code.count <= 100)
            #expect(code.unicodeScalars.allSatisfy { allowed.contains($0) })
        }
    }

    @Test("Every referrer names a different place")
    func referrerValuesAreDistinct() {
        let values = Self.everyReferrer.map { SupportLinks.code($0) }

        #expect(Set(values).count == values.count)
    }

    /// The site keeps each code with its orders, so a code once shipped never changes. iCloud Sync
    /// reads `app-gate-icloud-sync` from the feature code, as the other apps send it.
    @Test("The Mac sends the codes the site already records, a gate's from its feature code")
    func codesAreTheShippedOnes() {
        #expect(SupportLinks.code(.ask) == "app-ask")
        #expect(SupportLinks.code(.support) == "app-support")
        #expect(SupportLinks.code(.about) == "app-about")
        #expect(SupportLinks.code(.settings) == "app-settings")
        #expect(SupportLinks.code(.welcome) == "app-welcome")
        #expect(SupportLinks.code(.share) == "app-share")
        #expect(SupportLinks.code(.sidebar) == "app-sidebar")
        #expect(SupportLinks.code(.gate(feature: ProFeature.queryInsights.rawValue)) == "app-gate-query-insights")
        #expect(SupportLinks.code(.gate(feature: ProFeature.iCloudSync.rawValue)) == "app-gate-icloud-sync")
        #expect(SupportLinks.code(.gate(feature: ProFeature.compareSync.rawValue)) == "app-gate-compare-sync")
    }

    @Test("No support link states a price, which only the checkout may do")
    func linksNeverCarryAPrice() {
        for referrer in Self.everyReferrer {
            #expect(!SupportLinks.pricing(referrer).absoluteString.contains("$"))
            #expect(!SupportLinks.sponsors(referrer).absoluteString.contains("$"))
        }
    }

    @Test("Every ask to buy reads Buy a License, and signed out opens the pricing page, whichever place it is in")
    func oneLabelAndThePricingPageSignedOut() {
        let signedOut = AccountState()
        #expect(LicensePurchase.title == "Buy a License")
        #expect(LicenseNoticeAction.purchase.title == LicensePurchase.title)
        #expect(LicenseNoticeAction.purchase.opensPurchase)
        #expect(LicensePurchase.hint(state: signedOut) == "Opens the pricing page in your browser.")
        for referrer in Self.everyReferrer {
            #expect(LicensePurchase.url(referrer, state: signedOut) == SupportLinks.pricing(referrer))
        }
    }

    // The pricing page checks out a guest, so its order goes to the account of the email that paid.
    @Test("Signed in, every ask to buy opens the portal's checkout for the account, tagged with the place")
    func signedInBuysForTheAccount() throws {
        let signedIn = AccountState(isSignedIn: true)
        #expect(LicensePurchase.hint(state: signedIn) == "Opens checkout for your account in your browser.")
        for referrer in Self.everyReferrer {
            let parts = try #require(Self.components(LicensePurchase.url(referrer, state: signedIn)))

            #expect(parts.host == "account.tablepro.app")
            #expect(parts.path == "/buy")
            #expect(parts.queryItems == [URLQueryItem(name: "utm_source", value: SupportLinks.code(referrer))])
        }
    }

    // The portal compares it with the browser's own account and offers to switch when they differ.
    @Test("Signed in, the checkout names the account the app is signed in as, and nothing else about it")
    func checkoutNamesTheAccount() throws {
        let entitlement = Entitlement(
            accountID: "acct_01k8d6wk00f8xsr79e7x052rkk",
            features: [],
            licenses: [],
            email: "ada@example.com",
            name: "Ada",
            expiresAt: Date().addingTimeInterval(86_400),
            isOffline: false
        )
        let state = AccountState(isSignedIn: true, entitlement: entitlement, plans: [.teamLibrary: "team"])
        let settings = try #require(Self.components(LicensePurchase.url(.settings, state: state)))
        let gate = try #require(Self.components(LicensePurchase.url(.gate(feature: ProFeature.teamLibrary.rawValue), state: state)))
        let signedOut = LicensePurchase.url(.settings, state: AccountState(entitlement: entitlement))

        #expect(settings.queryItems == [
            URLQueryItem(name: "utm_source", value: "app-settings"),
            URLQueryItem(name: "account", value: "acct_01k8d6wk00f8xsr79e7x052rkk"),
        ])
        #expect(gate.queryItems == [
            URLQueryItem(name: "plan", value: "team"),
            URLQueryItem(name: "utm_source", value: "app-gate-team-library"),
            URLQueryItem(name: "account", value: "acct_01k8d6wk00f8xsr79e7x052rkk"),
        ])
        #expect(signedOut == SupportLinks.pricing(.settings))
        #expect(settings.string?.contains("ada") == false)
    }

    @Test("Signed in, a gate buys the plan the server's catalog says unlocks its feature")
    func gateBuysTheCatalogPlan() throws {
        let state = AccountState(isSignedIn: true, plans: [.teamLibrary: "team", .queryInsights: "starter"])
        let team = try #require(Self.components(LicensePurchase.url(.gate(feature: ProFeature.teamLibrary.rawValue), state: state)))
        let pro = try #require(Self.components(LicensePurchase.url(.gate(feature: ProFeature.queryInsights.rawValue), state: state)))
        let unknown = try #require(Self.components(LicensePurchase.url(.gate(feature: ProFeature.compareSync.rawValue), state: state)))

        #expect(team.queryItems == [URLQueryItem(name: "plan", value: "team"), URLQueryItem(name: "utm_source", value: "app-gate-team-library")])
        #expect(pro.queryItems == [URLQueryItem(name: "plan", value: "starter"), URLQueryItem(name: "utm_source", value: "app-gate-query-insights")])
        #expect(unknown.queryItems == [URLQueryItem(name: "utm_source", value: "app-gate-compare-sync")])
    }

    @Test("Signed in to a company server, whose portal sells nothing, an ask to buy opens the pricing page")
    func companyServerOpensThePricingPage() throws {
        let company = AccountServer(
            apiOrigin: try #require(URL(string: "https://api.example.com")),
            accountOrigin: try #require(URL(string: "https://account.example.com")),
            host: "example.com",
            isProduction: false,
            isManaged: true,
            othersAllowed: false
        )
        let state = AccountState(isSignedIn: true, server: company)
        #expect(LicensePurchase.hint(state: state) == "Opens the pricing page in your browser.")
        for referrer in Self.everyReferrer {
            #expect(LicensePurchase.url(referrer, state: state) == SupportLinks.pricing(referrer))
        }
    }

    // A new entry point that brought its own label or link would pass the test above, so the app source is read too.
    @Test("Only LicensePurchase names a purchase label or builds the pricing link")
    func purchaseLabelAndPageHaveOneHome() throws {
        var app = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { app.deleteLastPathComponent() }
        app.appendPathComponent("TablePro")
        let home = app.appendingPathComponent("Core/Services/SupportLinks.swift").standardizedFileURL.path
        let owned = ["\"Buy a License\"", "SupportLinks.pricing("]
        let retired = ["\"Purchase License\"", "\"Upgrade Plan\"", "\"Upgrade to %@\"", "\"Upgrade…\"", "\"View Plans…\"", "\"See Plans\""]
        let files = try #require(FileManager.default.enumerator(at: app, includingPropertiesForKeys: nil))
        var scanned = 0
        for case let file as URL in files where file.pathExtension == "swift" {
            let source = try String(contentsOf: file, encoding: .utf8)
            scanned += 1
            for term in retired {
                #expect(!source.contains(term), "\(file.lastPathComponent) shows \(term)")
            }
            guard file.standardizedFileURL.path != home else { continue }
            for term in owned {
                #expect(!source.contains(term), "\(file.lastPathComponent) uses \(term) instead of LicensePurchase")
            }
        }
        #expect(scanned > 100)
    }

    @Test("The licensing guide is the docs page")
    func licensingGuide() {
        #expect(SupportLinks.licensingGuide.absoluteString == "https://docs.tablepro.app/features/licensing")
    }
}
