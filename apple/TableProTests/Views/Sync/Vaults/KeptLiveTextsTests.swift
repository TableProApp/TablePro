//
//  KeptLiveTextsTests.swift
//  TableProTests
//

@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct KeptLiveTextsTests {
    private static let lost = UnsentLiveTextInfo(vault: "v1", queryId: "q1", text: "\n  select 1\nfrom t", vaultLost: true)

    private func library(_ texts: [UnsentLiveTextInfo]) async throws -> TeamLibraryFixture {
        let engine = FakeTeamLibraryEngine()
        engine.live.hold(unsent: texts)
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        return fixture
    }

    @Test("Only text of a vault this account lost is offered; the rest still goes out")
    func lists() async throws {
        let waiting = UnsentLiveTextInfo(vault: "v2", queryId: "q2", text: "select 2", vaultLost: false)
        let fixture = try await library([Self.lost, waiting])
        #expect(fixture.library.keptLiveTexts == [Self.lost])
        #expect(await fixture.library.unsentLiveTextCount() == 2)
        #expect(KeptLiveTextsModel.title(Self.lost) == "select 1")
    }

    @Test("It leaves this Mac only once the copy is in My Queries")
    func copies() async throws {
        let fixture = try await library([Self.lost])
        var saved: [SQLFavorite] = []
        var takes = false
        let model = KeptLiveTextsModel(library: fixture.library) { favorite in
            saved.append(favorite)
            return takes
        }
        await model.copy(Self.lost)
        #expect(model.failure != nil)
        #expect(fixture.engine.live.discarded.isEmpty)
        takes = true
        await model.copy(Self.lost)
        #expect(saved.last?.query == Self.lost.text)
        #expect(fixture.engine.live.discarded == ["q1"])
        #expect(fixture.library.keptLiveTexts.isEmpty)
    }

    @Test("Sign Out says that typing is lost, and counts as discarding something")
    func signOut() {
        let plain = AccountSignOutConfirmation(teamChanges: [], removesOfflineFile: false)
        let typed = AccountSignOutConfirmation(teamChanges: [], removesOfflineFile: false, liveTexts: 1)
        let unknown = AccountSignOutConfirmation(teamChanges: [], removesOfflineFile: false, liveTexts: nil)
        #expect(!plain.discardsSomething)
        #expect(typed.discardsSomething)
        #expect(unknown.discardsSomething)
        #expect(typed.message != plain.message)
        #expect(unknown.message != typed.message)
    }
}
