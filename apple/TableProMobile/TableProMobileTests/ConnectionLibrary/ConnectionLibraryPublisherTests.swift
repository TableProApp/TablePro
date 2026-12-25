import CoreSpotlight
import Foundation
@testable import TableProMobile
import TableProModels
import Testing

@MainActor
@Suite("Connection library publisher")
struct ConnectionLibraryPublisherTests {
    // Outlives a publisher, as the app group file and the defaults outlive a launch.
    private final class Recorder {
        var shortcutRefreshes = 0
        var widgetFile: [WidgetConnectionItem] = []
        var widgetWrites: [[WidgetConnectionItem]] = []
    }

    private let index = RecordingSearchIndex()
    private let recorder = Recorder()
    private let defaults: UserDefaults

    init() throws {
        defaults = try #require(UserDefaults(suiteName: "com.TablePro.tests.LibraryPublisher.\(UUID().uuidString)"))
    }

    private func makePublisher(build: String = "1") -> ConnectionLibraryPublisher {
        let recorder = recorder
        return ConnectionLibraryPublisher(
            searchIndex: index,
            readWidgetItems: { recorder.widgetFile },
            writeWidgetItems: { items in
                recorder.widgetFile = items
                recorder.widgetWrites.append(items)
            },
            refreshShortcutParameters: { recorder.shortcutRefreshes += 1 },
            defaults: defaults,
            build: build
        )
    }

    private func connection(_ name: String, host: String = "db.example.com", sortOrder: Int = 0) -> DatabaseConnection {
        DatabaseConnection(name: name, type: .postgresql, host: host, port: 5_432, sortOrder: sortOrder)
    }

    @Test("Each publish replaces the whole domain, so a removed connection leaves the index")
    func publishReplacesTheDomain() async {
        let publisher = makePublisher()
        let first = connection("A")
        let second = connection("B")

        publisher.publish([first, second])
        await publisher.settle()
        publisher.publish([first])
        await publisher.settle()
        #expect(index.indexedIds == [first.id])

        publisher.publish([])
        await publisher.settle()
        #expect(index.contents.isEmpty)
        #expect(index.replacements.count == 3)
    }

    @Test("Publishes made in one turn cost one replace, with the newest list")
    func burstCoalesces() async {
        let publisher = makePublisher()
        let first = connection("A")
        let second = connection("B")
        let third = connection("C")

        publisher.publish([first])
        publisher.publish([first, second])
        publisher.publish([third])
        await publisher.settle()

        let replacements = index.replacements
        #expect(replacements.count == 1)
        #expect(replacements.first?.map(\.id) == [third.id])
    }

    @Test("A publish during a replace waits its turn, and only the newest of the waiting lists runs")
    func replacesNeverOverlap() async {
        let publisher = makePublisher()
        let first = connection("A")
        let second = connection("B")
        let third = connection("C")

        index.holdNextReplace()
        publisher.publish([first])
        await index.waitUntilHeld()
        publisher.publish([first, second])
        publisher.publish([third])
        index.release()
        await publisher.settle()

        #expect(index.replacements.map { $0.map(\.id) } == [[first.id], [third.id]])
        #expect(index.maxConcurrent == 1)
        #expect(index.indexedIds == [third.id])
    }

    @Test("Reordering or favoriting changes nothing the index or Shortcuts shows")
    func presentationOnlyChangesAreSkipped() async {
        let publisher = makePublisher()
        let first = connection("A")
        let second = connection("B")
        publisher.publish([first, second])
        await publisher.settle()

        var reordered = first
        reordered.sortOrder = 9
        var favorite = second
        favorite.isFavorite = true
        publisher.publish([favorite, reordered])
        await publisher.settle()

        #expect(index.replacements.count == 1)
        #expect(recorder.shortcutRefreshes == 1)
        #expect(recorder.widgetWrites.count == 2)
    }

    @Test("A failed replace is tried again on the next publish")
    func failureRetries() async {
        let publisher = makePublisher()
        let first = connection("A")
        index.failNext()

        publisher.publish([first])
        await publisher.settle()
        #expect(index.contents.isEmpty)

        publisher.publish([first])
        await publisher.settle()
        #expect(index.replacements.count == 2)
        #expect(index.indexedIds == [first.id])
    }

    @Test("Shortcut suggestions refresh on add, rename, host change and delete")
    func shortcutRefreshTriggers() async {
        let publisher = makePublisher()
        let first = connection("A")
        publisher.publish([first])
        #expect(recorder.shortcutRefreshes == 1)

        let second = connection("B")
        publisher.publish([first, second])
        #expect(recorder.shortcutRefreshes == 2)

        var renamed = second
        renamed.name = "Renamed"
        publisher.publish([first, renamed])
        #expect(recorder.shortcutRefreshes == 3)

        var rehosted = renamed
        rehosted.host = "replica.example.com"
        publisher.publish([first, rehosted])
        #expect(recorder.shortcutRefreshes == 4)

        publisher.publish([first])
        #expect(recorder.shortcutRefreshes == 5)
        await publisher.settle()
    }

    @Test("A launch over an unchanged library touches neither Spotlight, the widget nor Shortcuts")
    func unchangedLibraryOnRelaunchPublishesNothing() async {
        let library = [connection("A"), connection("B", sortOrder: 1)]
        let first = makePublisher()
        first.publish(library)
        await first.settle()
        #expect(index.replacements.count == 1)
        #expect(recorder.widgetWrites.count == 1)
        #expect(recorder.shortcutRefreshes == 1)

        let relaunched = makePublisher()
        relaunched.publish(library)
        await relaunched.settle()

        #expect(index.replacements.count == 1)
        #expect(recorder.widgetWrites.count == 1)
        #expect(recorder.shortcutRefreshes == 1)
        #expect(index.stateReads == 2)
        #expect(index.indexedIds == Set(library.map(\.id)))
    }

    @Test("A library changed between launches is published again on the next one")
    func changedLibraryOnRelaunchPublishes() async {
        let kept = connection("A")
        let first = makePublisher()
        first.publish([kept])
        await first.settle()

        var renamed = kept
        renamed.name = "Renamed"
        let added = connection("B", sortOrder: 1)
        let relaunched = makePublisher()
        relaunched.publish([renamed, added])
        await relaunched.settle()

        #expect(index.replacements.count == 2)
        #expect(index.indexedIds == [kept.id, added.id])
        #expect(index.contents.first { $0.id == kept.id }?.title == "Renamed")
        #expect(recorder.widgetWrites.count == 2)
        #expect(recorder.widgetFile.map(\.name) == ["Renamed", "B"])
        #expect(recorder.shortcutRefreshes == 2)
    }

    @Test("A launch that cannot read the index's state writes the index rather than trust it")
    func unreadableStateReindexes() async {
        let library = [connection("A")]
        let first = makePublisher()
        first.publish(library)
        await first.settle()

        index.failNextStateRead()
        let relaunched = makePublisher()
        relaunched.publish(library)
        await relaunched.settle()

        #expect(index.replacements.count == 2)
        #expect(index.indexedIds == [library[0].id])
    }

    @Test("A new build indexes and refreshes Shortcuts once, and leaves an unchanged widget file alone")
    func newBuildPublishesOnce() async {
        let library = [connection("A")]
        let first = makePublisher(build: "1")
        first.publish(library)
        await first.settle()

        let updated = makePublisher(build: "2")
        updated.publish(library)
        await updated.settle()
        let relaunched = makePublisher(build: "2")
        relaunched.publish(library)
        await relaunched.settle()

        #expect(index.replacements.count == 2)
        #expect(recorder.shortcutRefreshes == 2)
        #expect(recorder.widgetWrites.count == 1)
    }

    @Test("A widget file written by an older build is rewritten once")
    func olderWidgetFileIsRewritten() async {
        let current = connection("A")
        recorder.widgetFile = [
            WidgetConnectionItem(id: current.id, name: "A", type: current.type.rawValue, sortOrder: 0, glyph: nil)
        ]

        for _ in 0..<2 {
            let publisher = makePublisher()
            publisher.publish([current])
            await publisher.settle()
        }

        #expect(recorder.widgetWrites.count == 1)
        #expect(recorder.widgetFile.first?.glyph != nil)
    }

    @Test("Widget items sort by order, then name, and a blank name shows the host")
    func widgetItemMapping() {
        let unnamed = DatabaseConnection(name: "", type: .mysql, host: "cache.local", sortOrder: 1)
        let later = connection("Zulu", sortOrder: 1)
        let first = connection("Alpha", sortOrder: 0)

        let items = ConnectionLibraryPublisher.widgetItems(for: [later, unnamed, first])

        #expect(items.map(\.name) == ["Alpha", "cache.local", "Zulu"])
        #expect(items.map(\.sortOrder) == [0, 1, 2])
    }

    @Test("Favorites come first in the widget, in the order the list keeps them, then the rest in the library's order")
    func widgetItemsPutFavoritesFirst() {
        var second = connection("Second favorite", sortOrder: 4)
        second.isFavorite = true
        var first = connection("First favorite", sortOrder: 5)
        first.isFavorite = true
        var unplaced = connection("Favorite from another device", sortOrder: 0)
        unplaced.isFavorite = true
        let plain = connection("Plain", sortOrder: 1)
        let later = connection("Later", sortOrder: 2)

        let items = ConnectionLibraryPublisher.widgetItems(
            for: [later, plain, second, unplaced, first],
            favoritesOrder: [first.id, plain.id, second.id]
        )

        #expect(items.map(\.id) == [first.id, second.id, unplaced.id, plain.id, later.id])
        #expect(items.map(\.sortOrder) == [0, 1, 2, 3, 4])
    }

    @Test("A widget item draws the custom icon when this device can, and the engine glyph otherwise")
    func widgetItemGlyphPrefersCustomIcon() {
        let custom = DatabaseConnection(name: "A", type: .postgresql, iconName: "flame", sortOrder: 0)
        let unknown = DatabaseConnection(name: "B", type: .postgresql, iconName: "made.up.symbol", sortOrder: 1)
        let plain = DatabaseConnection(name: "C", type: .postgresql, sortOrder: 2)

        let glyphs = ConnectionLibraryPublisher.widgetItems(for: [custom, unknown, plain]).map(\.glyph)

        #expect(glyphs == [
            ConnectionGlyph(source: .symbol, name: "flame"),
            ConnectionGlyph(source: .asset, name: "postgresql-icon"),
            ConnectionGlyph(source: .asset, name: "postgresql-icon")
        ])
    }

    /// The widget kept its own copy of the engine glyph map, which had drifted from the list.
    @Test("A widget item draws the same engine glyph as the connection list")
    func widgetItemGlyphMatchesTheList() {
        let types = IOSDriverFactory.supportedTypeList
        let connections = types.enumerated().map { index, type in
            DatabaseConnection(name: "C\(index)", type: type, sortOrder: index)
        }

        let glyphs = ConnectionLibraryPublisher.widgetItems(for: connections).map(\.glyph)

        #expect(glyphs == types.map { type -> ConnectionGlyph? in LibraryGlyph.engineGlyph(for: type) })
        #expect(glyphs.contains(ConnectionGlyph(source: .asset, name: "mysql-icon")))
    }

    @Test("The widget leaves out a connection this device cannot open")
    func widgetSkipsMacOnlyConnections() {
        let cassandra = DatabaseConnection(name: "Documents", type: .cassandra, sortOrder: 0)
        let socket = DatabaseConnection(
            name: "Local",
            type: .mysql,
            additionalFields: ["localSocketPath": "/tmp/mysql.sock"],
            sortOrder: 1
        )
        let plugin = DatabaseConnection(name: "Future", type: DatabaseType(rawValue: "FuturePlugin"), sortOrder: 2)
        let postgres = connection("Orders", sortOrder: 3)

        let items = ConnectionLibraryPublisher.widgetItems(for: [cassandra, socket, plugin, postgres])

        #expect(items.map(\.name) == ["Orders"])
    }

    @Test("A Spotlight item keeps the identifier and domain earlier builds indexed under")
    func spotlightItemFields() {
        let searchable = SearchableConnection(connection: connection("Orders"))
        let item = SpotlightConnectionIndex.searchableItem(for: searchable)

        #expect(item.uniqueIdentifier == searchable.id.uuidString)
        #expect(item.domainIdentifier == "com.TablePro.connections")
        #expect(item.attributeSet.title == "Orders")
        #expect(item.attributeSet.contentDescription == searchable.summary)
    }
}
