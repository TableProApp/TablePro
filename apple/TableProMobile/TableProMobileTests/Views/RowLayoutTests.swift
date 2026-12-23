import Foundation
import SwiftUI
import TableProModels
@testable import TableProMobile
import Testing
import UIKit

struct RowLayoutTests {
    @Test("With no choice made, iPhone keeps the cards and every other device opens the grid")
    func defaultFollowsIdiom() {
        #expect(RowLayout.resolved(preferred: nil, idiom: .phone) == .cards)
        #expect(RowLayout.resolved(preferred: nil, idiom: .pad) == .grid)
        #expect(RowLayout.resolved(preferred: nil, idiom: .mac) == .grid)
    }

    @Test("A choice the user made wins on every device", arguments: RowLayout.allCases)
    func choiceWinsOnEveryDevice(layout: RowLayout) {
        for idiom in [UIUserInterfaceIdiom.phone, .pad, .mac] {
            #expect(RowLayout.resolved(preferred: layout, idiom: idiom) == layout)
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

    @Test("An unknown stored value falls back to the device default")
    func unknownStoredValueIsIgnored() throws {
        let suite = "RowLayoutTests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set("table", forKey: AppPreferences.rowLayoutKey)

        let stored = AppStorage<RowLayout?>(AppPreferences.rowLayoutKey, store: defaults).wrappedValue
        #expect(stored == nil)
        #expect(RowLayout.resolved(preferred: stored, idiom: .phone) == .cards)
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
}
