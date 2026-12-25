import Foundation
import SwiftUI
import TableProModels
@testable import TableProMobile
import Testing

struct RowLayoutTests {
    @Test("With no choice made, a narrow window shows cards and a wide one the grid")
    func defaultFollowsWidth() {
        #expect(RowLayout.resolved(preferred: nil, widthClass: .compact) == .cards)
        #expect(RowLayout.resolved(preferred: nil, widthClass: .regular) == .grid)
        #expect(RowLayout.resolved(preferred: nil, widthClass: nil) == .cards)
    }

    @Test("A choice the user made wins at every width", arguments: RowLayout.allCases)
    func choiceWinsAtEveryWidth(layout: RowLayout) {
        for widthClass in [UserInterfaceSizeClass.compact, .regular] {
            #expect(RowLayout.resolved(preferred: layout, widthClass: widthClass) == layout)
        }
    }

    @Test("A stored choice is read back by a later browser")
    func storedChoiceIsRemembered() throws {
        let suite = "RowLayoutTests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let writer = AppStorage<RowLayout?>(AppPreferences.rowLayoutKey, store: defaults)
        #expect(writer.wrappedValue == nil)
        writer.wrappedValue = .grid

        let reader = AppStorage<RowLayout?>(AppPreferences.rowLayoutKey, store: defaults)
        #expect(reader.wrappedValue == .grid)
        #expect(defaults.string(forKey: AppPreferences.rowLayoutKey) == "grid")
    }

    @Test("An unknown stored value falls back to the default")
    func unknownStoredValueIsIgnored() throws {
        let suite = "RowLayoutTests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set("table", forKey: AppPreferences.rowLayoutKey)

        let stored = AppStorage<RowLayout?>(AppPreferences.rowLayoutKey, store: defaults).wrappedValue
        #expect(stored == nil)
        #expect(RowLayout.resolved(preferred: stored, widthClass: .compact) == .cards)
    }
}

struct RowKeyTests {
    private static let columns = ["created_at", "name", "id", "code"].map { ColumnInfo(name: $0, typeName: "text") }

    @Test("The first primary key column in table order names the row")
    func primaryKeyNamesTheRow() {
        #expect(RowKey.columnIndex(columns: Self.columns, primaryKeys: ["id"]) == 2)
        #expect(RowKey.columnIndex(columns: Self.columns, primaryKeys: ["code", "id"]) == 2)
    }

    @Test("Without a primary key the first column names the row, and no columns name nothing")
    func firstColumnWithoutKey() {
        #expect(RowKey.columnIndex(columns: Self.columns, primaryKeys: []) == 0)
        #expect(RowKey.columnIndex(columns: [], primaryKeys: ["id"]) == nil)
    }

    @Test("A card shows its key first, then the other columns in table order, up to the limit")
    func cardColumnsStartWithTheKey() {
        #expect(RowKey.cardColumns(columnCount: 6, keyColumn: 2, limit: 4) == [2, 0, 1, 3])
        #expect(RowKey.cardColumns(columnCount: 3, keyColumn: 0, limit: 4) == [0, 1, 2])
        #expect(RowKey.cardColumns(columnCount: 0, keyColumn: nil, limit: 4).isEmpty)
    }

    @Test("A grid row is read as its key and its number, and a long key as its first line")
    func rowLabelIsShort() {
        let label = RowKey.accessibilityLabel(column: "id", value: "42\nsecond line", rowNumber: 103)
        #expect(label.contains("id 42…"))
        #expect(label.contains("103"))
        #expect(!label.contains("second line"))
        #expect(RowKey.accessibilityLabel(column: "id", value: nil, rowNumber: 1).contains("id NULL"))
    }

    @MainActor
    @Test("Only a narrow iPad window moves Add Row into More, to leave the table's name its place")
    func addRowGivesWayToTheTitle() {
        #expect(!DataBrowserView.addRowHasOwnButton(widthClass: .compact, idiom: .pad))
        #expect(DataBrowserView.addRowHasOwnButton(widthClass: .regular, idiom: .pad))
        #expect(DataBrowserView.addRowHasOwnButton(widthClass: .compact, idiom: .phone))
    }
}
