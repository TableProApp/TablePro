import Foundation
@testable import TableProUtilities
import Testing

struct SidebarNameFilterTests {
    // MARK: - Matching

    @Test("Empty or whitespace query matches everything")
    func emptyQueryMatches() {
        #expect(SidebarNameFilter.matches(query: "", candidate: "users"))
        #expect(SidebarNameFilter.matches(query: "   ", candidate: "users"))
    }

    @Test("Substring in the middle of the name matches")
    func substringMatches() {
        #expect(SidebarNameFilter.matches(query: "ser", candidate: "users"))
        #expect(SidebarNameFilter.matches(query: "log", candidate: "audit_log"))
    }

    @Test("Scattered subsequence no longer matches")
    func subsequenceDoesNotMatch() {
        #expect(!SidebarNameFilter.matches(query: "usr", candidate: "users"))
        #expect(!SidebarNameFilter.matches(query: "ur", candidate: "user"))
        #expect(!SidebarNameFilter.matches(query: "upv", candidate: "user_profile_view"))
        #expect(!SidebarNameFilter.matches(query: "user", candidate: "purchase_events_registry"))
    }

    @Test("Matching is case and diacritic insensitive")
    func caseAndDiacriticInsensitive() {
        #expect(SidebarNameFilter.matches(query: "USER", candidate: "users"))
        #expect(SidebarNameFilter.matches(query: "user", candidate: "USERS"))
        #expect(SidebarNameFilter.matches(query: "cafe", candidate: "café_orders"))
    }

    @Test("Leading and trailing whitespace is trimmed")
    func whitespaceTrimmed() {
        #expect(SidebarNameFilter.tier(query: "  user  ", candidate: "users") == .prefix)
    }

    // MARK: - Tiers

    @Test("Exact match reports the exact tier")
    func exactTier() {
        #expect(SidebarNameFilter.tier(query: "users", candidate: "users") == .exact)
        #expect(SidebarNameFilter.tier(query: "USERS", candidate: "users") == .exact)
    }

    @Test("Prefix match reports the prefix tier")
    func prefixTier() {
        #expect(SidebarNameFilter.tier(query: "user", candidate: "users") == .prefix)
        #expect(SidebarNameFilter.tier(query: "user", candidate: "user_log") == .prefix)
    }

    @Test("Interior substring reports the substring tier")
    func substringTier() {
        #expect(SidebarNameFilter.tier(query: "ser", candidate: "users") == .substring)
        #expect(SidebarNameFilter.tier(query: "log", candidate: "user_log") == .substring)
    }

    @Test("Non-match reports no tier")
    func noTier() {
        #expect(SidebarNameFilter.tier(query: "usr", candidate: "users") == nil)
        #expect(SidebarNameFilter.tier(query: "zzz", candidate: "users") == nil)
    }

    // MARK: - Ranking

    @Test("Empty query keeps the original order")
    func rankedEmptyQueryPreservesOrder() {
        let result = SidebarNameFilter.ranked(["orders", "users"], query: "", name: { $0 })
        #expect(result == ["orders", "users"])
    }

    @Test("Prefix matches sort above interior-substring matches")
    func rankedPrefixBeforeSubstring() {
        let names = ["audit_user", "users", "user_log", "orders"]
        let result = SidebarNameFilter.ranked(names, query: "user", name: { $0 })
        #expect(result == ["users", "user_log", "audit_user"])
    }

    @Test("Exact match sorts above prefix matches")
    func rankedExactBeforePrefix() {
        let names = ["user_log", "user", "users"]
        let result = SidebarNameFilter.ranked(names, query: "user", name: { $0 })
        #expect(result == ["user", "user_log", "users"])
    }

    @Test("Within a tier the original order is stable")
    func rankedStableWithinTier() {
        let names = ["ab_x", "ab_a", "ab_m"]
        let result = SidebarNameFilter.ranked(names, query: "ab", name: { $0 })
        #expect(result == ["ab_x", "ab_a", "ab_m"])
    }

    @Test("A prepared query trims once and ranks like the text it was made from")
    func preparedQueryRanksLikeText() {
        let query = SidebarNameQuery("  user ")
        let names = ["audit_user", "users", "user", "orders", "user_log"]
        #expect(query.text == "user")
        #expect(query.tier(of: "USERS") == .prefix)
        #expect(SidebarNameFilter.ranked(names, query: query, name: { $0 })
            == SidebarNameFilter.ranked(names, query: "  user ", name: { $0 }))
        #expect(SidebarNameFilter.ranked(names, query: query, name: { $0 }) == ["user", "users", "user_log", "audit_user"])
    }

    @Test("An empty prepared query matches every name as exact")
    func emptyPreparedQuery() {
        let query = SidebarNameQuery("   ")
        #expect(query.isEmpty)
        #expect(query.tier(of: "anything") == .exact)
        #expect(SidebarNameFilter.ranked(["b", "a"], query: query, name: { $0 }) == ["b", "a"])
    }

    // MARK: - Folding

    // Each pair has a character outside ASCII, so it takes the locale-aware search and answers what that search answers
    // in the current locale: Turkish folds `I` to a dotless `ı`, so a fixed answer would hold in one locale only.
    @Test(
        "A name or query outside ASCII keeps the locale-aware answer",
        arguments: [
            ("strasse", "straße"),
            ("STRASSE", "Straße"),
            ("straße", "strasse"),
            ("fi", "\u{FB01}le"),
            ("file", "\u{FB01}le"),
            ("\u{FB01}", "file"),
            ("i", "İstanbul"),
            ("istanbul", "İSTANBUL"),
            ("I", "ılık"),
            ("cafe", "café"),
            ("café", "CAFE"),
            ("cafe", "cafe\u{301}"),
            ("ae", "æther"),
            ("o", "Ørsted"),
        ]
    )
    func nonASCIIKeepsLocaleAnswer(query: String, candidate: String) {
        #expect(SidebarNameQuery(query).tier(of: candidate) == Self.localeAwareTier(query, candidate))
    }

    @Test("Every ASCII query ranks every ASCII name as the locale-aware search does")
    func asciiMatchesLocaleAwareSearch() {
        let names = [
            "users", "USERS", "User_Log", "audit_user", "a", "A", "orders2024", "order-items", "x.y", "ab ab",
            "~tilde", "^caret", "`tick`", "[bracket]", "{brace}", "back\\slash", "q\"uote", "tab\tname", "e^", "",
        ]
        let queries = ["u", "U", "user", "USER_L", "log", "a", "2024", "-", ".", " ab", "~", "^", "`", "]", "\\", "\"", "e", "zz"]
        for query in queries {
            let prepared = SidebarNameQuery(query)
            for name in names {
                #expect(prepared.tier(of: name) == Self.localeAwareTier(prepared.text, name), "\(query) in \(name)")
            }
        }
    }

    @Test("Han, kana and Hangul text, and what the locale folds beside it, rank as the locale-aware search ranks them")
    func cjkTextMatchesLocaleAwareSearch() {
        let names = [
            "客户表", "t_客户", "客户user表", "订单_2024", "\u{F900}客", "\u{8C48}", "かな_log", "ガス", "한국어 users",
            "2sａ", "0ｕser", "1．_0", "a\u{3099}b", "x\u{302A}y", "〇0", "〡1", "数据　表", "「客户」", "一二三", "",
            "2024\u{3000}sales", "2024\u{3000}客户", "1\u{301D}2\u{301F}", "v1\u{301E}", "1、2", "1。",
        ]
        let queries = [
            "客户", "户表", "客", "user", "2sa", "0u", "1._0", "ab", "xy", "0", "1", "数据 表", "\u{8C48}", "一", "s表", "log",
            "2024 sales", "2024 客户", "1\"2\"", "v1\"", "1,2", "1.",
        ]
        for query in queries {
            let prepared = SidebarNameQuery(query)
            for name in names {
                #expect(prepared.tier(of: name) == Self.localeAwareTier(prepared.text, name), "\(query) in \(name)")
            }
        }
    }

    @Test("A locale that folds I to a dotless i sends ASCII names to the locale-aware search")
    func turkishFoldsByLocale() {
        #expect(!AsciiFolding.matchesLocale(Locale(identifier: "tr_TR")))
        #expect(AsciiFolding.matchesLocale(Locale(identifier: "en_US")))
    }

    private static func localeAwareTier(_ query: String, _ candidate: String) -> SidebarNameMatchTier? {
        guard !query.isEmpty else { return .exact }
        let candidateString = candidate as NSString
        let range = candidateString.localizedStandardRange(of: query)
        guard range.location != NSNotFound else { return nil }
        guard range.location == 0 else { return .substring }
        return range.length == candidateString.length ? .exact : .prefix
    }
}
