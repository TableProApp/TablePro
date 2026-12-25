import Foundation
@testable import TableProMobile
import TableProModels
import Testing

@MainActor
struct AppStateWidgetFavoritesTests {
    private final class Recorder {
        var widgetFile: [WidgetConnectionItem] = []
    }

    @Test("The widget follows a connection added to Favorites, moved within them and removed")
    func widgetFollowsFavorites() throws {
        let fixture = try AppStateFixture()
        let recorder = Recorder()
        let state = fixture.makeState(syncEnabled: false, libraryPublisher: ConnectionLibraryPublisher(
            searchIndex: RecordingSearchIndex(),
            readWidgetItems: { recorder.widgetFile },
            writeWidgetItems: { recorder.widgetFile = $0 },
            refreshShortcutParameters: {},
            defaults: fixture.defaults
        ))
        let a = DatabaseConnection(name: "A", type: .mysql, sortOrder: 0)
        let b = DatabaseConnection(name: "B", type: .mysql, sortOrder: 1)
        let c = DatabaseConnection(name: "C", type: .mysql, sortOrder: 2)
        for connection in [a, b, c] {
            #expect(state.addConnection(connection))
        }
        #expect(recorder.widgetFile.map(\.id) == [a.id, b.id, c.id])

        state.setFavorite([c.id], isFavorite: true)
        #expect(recorder.widgetFile.map(\.id) == [c.id, a.id, b.id])

        state.setFavorite([b.id], isFavorite: true)
        #expect(recorder.widgetFile.map(\.id) == [c.id, b.id, a.id])

        state.reorderFavorites([b.id, c.id])
        #expect(recorder.widgetFile.map(\.id) == [b.id, c.id, a.id])

        state.setFavorite([b.id, c.id], isFavorite: false)
        #expect(recorder.widgetFile.map(\.id) == [a.id, b.id, c.id])
    }
}
