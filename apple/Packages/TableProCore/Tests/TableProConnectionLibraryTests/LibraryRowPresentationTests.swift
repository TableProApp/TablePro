import TableProConnectionLibrary
import Testing

struct LibraryRowPresentationTests {
    @Test("The detail line names the engine, then the place when there is one")
    func detailLineLeadsWithTheEngine() {
        let server = LibraryRowPresentation(title: "Shop", engineName: "PostgreSQL", place: "localhost:5433/shop")
        #expect(server.detailLine == "PostgreSQL, localhost:5433/shop")

        let placeless = LibraryRowPresentation(title: "Scratch", engineName: "DuckDB", place: "")
        #expect(placeless.detailLine == "DuckDB")
    }

    @Test("Two tags show and the rest are counted after the group")
    func labelsShowTwoTagsAndACount() {
        let row = LibraryRowPresentation(
            title: "Billing",
            engineName: "MySQL",
            place: "billing",
            groupName: "Production",
            tagNames: ["finance", "replica", "eu", "legacy"]
        )
        #expect(row.visibleTagNames == ["finance", "replica"])
        #expect(row.hiddenTagCount == 2)
        #expect(row.labelsText == "Production, finance, replica, +2")
    }

    @Test("Empty names are dropped rather than shown as blank labels")
    func emptyNamesAreDropped() {
        let row = LibraryRowPresentation(
            title: "Cache",
            engineName: "Redis",
            place: "cache",
            environmentName: "",
            groupName: "",
            tagNames: ["", "hot"]
        )
        #expect(row.environmentName == nil)
        #expect(row.groupName == nil)
        #expect(row.labelsText == "hot")
    }

    @Test("A live session reads as text, a session on its way or gone as its state, a closed one as nothing")
    func statusText() {
        func text(_ status: ConnectionDisplayStatus) -> String? {
            LibraryRowPresentation(title: "Shop", engineName: "PostgreSQL", place: "", status: status).statusText
        }
        #expect(text(.notConnected) == nil)
        #expect(text(.connected) == "Connected")
        #expect(text(.connecting) == ConnectionStatusPresentation(.connecting).title)
        #expect(text(.lost(cause: nil)) == ConnectionStatusPresentation(.lost(cause: nil)).title)
    }

    @Test("VoiceOver hears the name, engine and environment, then the state and the rest as the value")
    func accessibility() {
        let row = LibraryRowPresentation(
            title: "Orders",
            engineName: "PostgreSQL",
            place: "orders-db",
            environmentName: "Production environment",
            groupName: "Production",
            tagNames: ["finance"],
            status: .connected,
            notes: ["Favorite"]
        )
        #expect(row.accessibilityLabel == "Orders, PostgreSQL, Production environment")
        #expect(row.accessibilityValue == "connected, orders-db, Production, finance, Favorite")

        let closed = LibraryRowPresentation(title: "Orders", engineName: "PostgreSQL", place: "orders-db")
        #expect(closed.accessibilityValue == "orders-db")
    }
}
