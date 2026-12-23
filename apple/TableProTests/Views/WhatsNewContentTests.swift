import AppKit
import Foundation
@testable import TablePro
import Testing

struct WhatsNewContentTests {
    @Test("The window heads the notes with the release they name, and the changelog pointer with its own title")
    @MainActor
    func headingNamesTheRelease() {
        #expect(WhatsNewView.heading(for: "TablePro 0.90.0") == String(format: String(localized: "What's New in %@"), "TablePro 0.90.0"))
        #expect(WhatsNewView.heading(for: WhatsNewContent.changelogPointer.title) == String(localized: "What's New"))
    }

    @Test("Takes the title from the leading heading and keeps the rest as body")
    func parsesTitleAndBody() {
        let content = WhatsNewContent.parse("""
        # TablePro 0.75.0

        Map view for results holding a geometry column.
        Row-number gutter held at the left edge.
        """)

        #expect(content.title == "TablePro 0.75.0")
        #expect(content.rows.count == 2)
        #expect(String(content.rows[0].detail.characters).contains("Map view"))
        #expect(String(content.rows[1].detail.characters).contains("Row-number gutter"))
    }

    @Test("A line's bold lead-in is the row's title, its mark names the symbol, and the rest is the detail")
    func rowHasSymbolTitleAndDetail() throws {
        let row = WhatsNewRow(line: "**Cell editors.** Values open in `macOS` controls. <!-- symbol: tablecells -->")

        #expect(try String(#require(row.title).characters) == "Cell editors")
        #expect(String(row.detail.characters) == "Values open in macOS controls.")
        #expect(row.symbolName == "tablecells")
        #expect(row.availableSymbolName == "tablecells")
    }

    @Test("A plain line, as older releases wrote them, is a row with the default symbol and no title")
    func plainLineIsARow() {
        let row = WhatsNewRow(line: "**Map view** for geometry columns.")

        #expect(row.title == nil)
        #expect(String(row.detail.characters) == "Map view for geometry columns.")
        #expect(row.symbolName == WhatsNewRow.defaultSymbolName)
    }

    @Test("A symbol this Mac doesn't have falls back to the default one")
    func unknownSymbolFallsBack() {
        let row = WhatsNewRow(line: "**Sync.** Faster. <!-- symbol: no.such.symbol -->")

        #expect(row.symbolName == "no.such.symbol")
        #expect(row.availableSymbolName == WhatsNewRow.defaultSymbolName)
    }

    @Test("The window has the setup guide's style, with its title set and not drawn")
    @MainActor
    func windowStyle() throws {
        let window = try #require(WhatsNewWindowController().window)

        #expect(window.styleMask.contains(.fullSizeContentView))
        #expect(window.titlebarAppearsTransparent)
        #expect(window.titleVisibility == .hidden)
        #expect(window.title == String(localized: "What's New"))
    }

    @Test("Keeps each line as its own row")
    func keepsLinesSeparate() {
        let content = WhatsNewContent.parse("# T\n\nOne.\nTwo.\nThree.\n")

        #expect(content.rows.count == 3)
    }

    @Test("Renders inline markdown rather than showing its syntax")
    func rendersInlineMarkdown() {
        let content = WhatsNewContent.parse("# T\n\n**Map view** for `geometry` columns.\n")
        let rendered = String(content.rows[0].detail.characters)

        #expect(!rendered.contains("**"))
        #expect(!rendered.contains("`"))
        #expect(rendered.contains("Map view"))
        #expect(rendered.contains("geometry"))
    }

    @Test("Falls back to a pointer when the file holds nothing")
    func fallsBackWhenEmpty() {
        let content = WhatsNewContent.parse("")

        #expect(!content.title.isEmpty)
        #expect(content.rows.count == 1)
    }

    @Test("A file with only a heading still offers something to read")
    func headingOnly() {
        let content = WhatsNewContent.parse("# TablePro 0.75.0\n")

        #expect(content.title == "TablePro 0.75.0")
        #expect(content.rows.count == 1)
    }

    @Test("A bundle with notes loads them")
    func bundleWithNotesLoads() throws {
        try withBundle(version: "0.82.0", notes: "# TablePro 0.82.0\n\nBeta updates.\n") { bundle in
            let content = try #require(WhatsNewContent.load(from: bundle))

            #expect(content.title == "TablePro 0.82.0")
            #expect(content.rows.map { String($0.detail.characters) } == ["Beta updates."])
        }
    }

    @Test("A bundle without notes loads nothing")
    func bundleWithoutNotesLoadsNothing() throws {
        try withBundle(version: "0.0.0-dev", notes: nil) { bundle in
            #expect(WhatsNewContent.load(from: bundle) == nil)
        }
    }

    @Test("Without notes the Welcome link stays hidden and the seen version is not written")
    func noNotesNoLinkNoWrite() throws {
        let suite = try EphemeralDefaults()
        suite.defaults.set("0.81.0", forKey: PreferenceKeys.lastSeenAppVersion.name)

        try withBundle(version: "0.0.0-dev", notes: nil) { bundle in
            let showsLink = WhatsNewNotice(bundle: bundle, defaults: suite.defaults).recordLaunch()

            #expect(!showsLink)
            #expect(suite.defaults.string(forKey: PreferenceKeys.lastSeenAppVersion.name) == "0.81.0")
        }
    }

    @Test("With notes a newer build shows the Welcome link and is recorded as seen")
    func notesShowLinkForNewerBuild() throws {
        let suite = try EphemeralDefaults()
        suite.defaults.set(810_099, forKey: PreferenceKeys.lastSeenAppBuild.name)

        try withBundle(version: "0.82.0", build: 820_099, notes: "# TablePro 0.82.0\n") { bundle in
            let showsLink = WhatsNewNotice(bundle: bundle, defaults: suite.defaults).recordLaunch()

            #expect(showsLink)
            #expect(suite.defaults.integer(forKey: PreferenceKeys.lastSeenAppBuild.name) == 820_099)
        }
    }

    @Test("A first launch records the build without the Welcome link")
    func firstLaunchHasNoLink() throws {
        let suite = try EphemeralDefaults()

        try withBundle(version: "0.82.0", build: 820_099, notes: "# TablePro 0.82.0\n") { bundle in
            let showsLink = WhatsNewNotice(bundle: bundle, defaults: suite.defaults).recordLaunch()

            #expect(!showsLink)
            #expect(suite.defaults.integer(forKey: PreferenceKeys.lastSeenAppBuild.name) == 820_099)
        }
    }

    @Test("An older build shows no link and leaves the newer build recorded")
    func olderBuildIsQuiet() throws {
        let suite = try EphemeralDefaults()
        suite.defaults.set(830_099, forKey: PreferenceKeys.lastSeenAppBuild.name)
        suite.defaults.set("0.83.0", forKey: PreferenceKeys.lastSeenAppVersion.name)

        try withBundle(version: "0.82.0", build: 820_099, notes: "# TablePro 0.82.0\n") { bundle in
            let showsLink = WhatsNewNotice(bundle: bundle, defaults: suite.defaults).recordLaunch()

            #expect(!showsLink)
            #expect(suite.defaults.integer(forKey: PreferenceKeys.lastSeenAppBuild.name) == 830_099)
            #expect(suite.defaults.string(forKey: PreferenceKeys.lastSeenAppVersion.name) == "0.83.0")
        }
    }

    @Test("The stable after its beta shows the link, and a relaunch does not")
    func stableAfterBetaShowsLinkOnce() throws {
        let suite = try EphemeralDefaults()
        suite.defaults.set(830_002, forKey: PreferenceKeys.lastSeenAppBuild.name)

        try withBundle(version: "0.83.0", build: 830_099, notes: "# TablePro 0.83.0\n") { bundle in
            let notice = WhatsNewNotice(bundle: bundle, defaults: suite.defaults)

            #expect(notice.recordLaunch())
            #expect(!notice.recordLaunch())
        }
    }

    @Test("The first build to record a build number shows the link after an older version")
    func legacyVersionRecordCarriesOver() throws {
        let suite = try EphemeralDefaults()
        suite.defaults.set("0.81.0", forKey: PreferenceKeys.lastSeenAppVersion.name)

        try withBundle(version: "0.82.0", build: 820_099, notes: "# TablePro 0.82.0\n") { bundle in
            let showsLink = WhatsNewNotice(bundle: bundle, defaults: suite.defaults).recordLaunch()

            #expect(showsLink)
            #expect(suite.defaults.integer(forKey: PreferenceKeys.lastSeenAppBuild.name) == 820_099)
        }
    }

    private func withBundle(
        version: String,
        build: Int = 1,
        notes: String?,
        _ body: (Bundle) throws -> Void
    ) throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("WhatsNewContentTests-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let bundleURL = root.appendingPathComponent("Probe.bundle", isDirectory: true)
        let resources = bundleURL.appendingPathComponent("Contents/Resources", isDirectory: true)
        try FileManager.default.createDirectory(at: resources, withIntermediateDirectories: true)
        let info = [
            "CFBundleIdentifier": "com.TablePro.WhatsNewProbe",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": String(build),
        ]
        let plist = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
        try plist.write(to: bundleURL.appendingPathComponent("Contents/Info.plist"))
        if let notes {
            try Data(notes.utf8).write(to: resources.appendingPathComponent("WhatsNew.md"))
        }
        let bundle = try #require(Bundle(url: bundleURL))
        try body(bundle)
    }
}
