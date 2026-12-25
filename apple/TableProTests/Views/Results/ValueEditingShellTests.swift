//
//  ValueEditingShellTests.swift
//  TableProTests
//

import AppKit
import Combine
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

// The popover shell, the value window shell and the questions they ask.
@MainActor
struct ValueEditingShellTests {
    // MARK: - Heading

    @Test("A date's heading names the zone it is edited in, after the type")
    func headingNamesTheZone() throws {
        let plus7 = try #require(TimeZone(secondsFromGMT: 7 * 3_600))
        let minus330 = try #require(TimeZone(secondsFromGMT: -(3 * 3_600 + 30 * 60)))
        #expect(PopoverEditorHeading.zoneName(plus7) == "UTC+07:00")
        #expect(PopoverEditorHeading.zoneName(minus330) == "UTC-03:30")
        #expect(PopoverEditorHeading.zoneName(try #require(TimeZone(secondsFromGMT: 0))) == "UTC")
        #expect(PopoverEditorHeading.detail(type: "timestamptz", zone: plus7) == "timestamptz, UTC+07:00")
        #expect(PopoverEditorHeading.detail(type: "jsonb") == "jsonb")
        #expect(PopoverEditorHeading.detail(type: nil) == nil)
        #expect(PopoverEditorHeading(column: nil).title == String(localized: "Value"))
        #expect(PopoverEditorHeading(column: "doc", detail: "").detail == nil)
    }

    // MARK: - Value window shell

    @Test("A value window's subtitle says where the value came from")
    func locationSubtitle() {
        #expect(SecondaryWindowShell.locationSubtitle(table: "orders", row: 3)
            == String(format: String(localized: "%@, row %d"), "orders", 3))
        #expect(SecondaryWindowShell.locationSubtitle(table: nil, row: 3) == String(format: String(localized: "Row %d"), 3))
        #expect(SecondaryWindowShell.locationSubtitle(table: "orders", row: nil) == "orders")
        #expect(SecondaryWindowShell.locationSubtitle(table: "", row: nil) == nil)
        #expect(ValueEditOrigin.tableName(of: ValueEditOrigin.table(database: "shop", schema: "public", name: "orders")) == "orders")
        #expect(ValueEditOrigin.tableName(of: nil) == nil)
    }

    @Test("The JSON window is titled by its column, says its row, switches modes in its toolbar and types at once")
    func jsonWindowShell() async throws {
        let session = ValueEditSession(value: #"{"a":1}"#, format: .json, stage: { _ in .staged })
        let controller = JSONViewerWindowController.open(
            session: session,
            columnName: "doc",
            subtitle: "orders, row 3"
        )
        let window = try #require(controller.window)
        defer { window.close() }

        #expect(window.title == "doc")
        #expect(window.subtitle == "orders, row 3")
        #expect(window.styleMask.contains(.fullSizeContentView))
        #expect(window.toolbarStyle == .unified)
        let group = try #require(window.toolbar?.items.compactMap { $0 as? NSToolbarItemGroup }.first)
        #expect(group.subitems.map(\.label) == JSONViewerView.modeTitles)
        #expect(group.selectionMode == .selectOne)

        try await waitUntil { window.firstResponder is NSTextInputClient }
        #expect(window.firstResponder is NSTextInputClient)

        session.draft = #"{"a":2}"#
        try await waitUntil { window.isDocumentEdited }
        #expect(window.subtitle == "orders, row 3")
    }

    @Test("The image window keeps zoom, Copy and Quick Look in its toolbar")
    func imageWindowToolbar() throws {
        let svg = Data(#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#.utf8)
        let controller = CellImageWindowController.open(data: svg, format: .svg, sourceKind: .markup, columnName: "logo")
        let window = try #require(controller.window)
        defer { window.close() }
        let labels = window.toolbar?.items.map(\.label) ?? []
        for label in ["Zoom In", "Zoom Out", "Actual Size", "Zoom to Fit", "Copy Image", "Quick Look"] {
            #expect(labels.contains(label))
        }
        #expect(CellImageQuickLook.fileName("a/b:c", format: .svg) == "a-b-c.svg")
        #expect(CellImageQuickLook.fileName("", format: .raster("public.png")) == "Image.png")
    }

    @Test("The binary value window's switcher is in its toolbar, dimmed until the value decodes")
    func binaryWindowToolbar() async throws {
        // MessagePack for {"a": 1}.
        let decodable = BinaryValueViewerWindowController.open(
            data: Data([0x81, 0xA1, 0x61, 0x01]), format: .messagePack, columnName: "payload", subtitle: "orders, row 3"
        )
        defer { decodable.close() }
        let group = try #require(decodable.toolbar?.items.compactMap { $0 as? NSToolbarItemGroup }.first)
        #expect(group.subitems.map(\.label) == BinaryValueViewerView.modeTitles)
        group.validate()
        #expect(group.subitems.allSatisfy { !$0.isEnabled })
        try await waitUntil { group.subitems.allSatisfy { $0.isEnabled } }
    }

    @Test("A secondary window's toolbar follows the condition its commands wait for")
    func toolbarFollowsItsCondition() {
        let isReady = CurrentValueSubject<Bool, Never>(false)
        let toolbar = SecondaryWindowToolbar(identifier: "test.toolbar", items: [])
        toolbar.enableCommands(while: isReady)
        let item = NSToolbarItem(itemIdentifier: NSToolbarItem.Identifier("test.mode"))

        #expect(!toolbar.validateToolbarItem(item))
        isReady.send(true)
        #expect(toolbar.validateToolbarItem(item))
    }

    // MARK: - Set values

    @Test("Several picks give one value, in the declared order")
    func setPicksKeepTheDeclaredOrder() {
        var selection = SetValueSelection(declaredValues: ["a", "b", "c"], text: "c")
        selection.set("b", isSelected: true)
        selection.set("a", isSelected: true)
        #expect(selection.isEdited)
        #expect(selection.text == "a,b,c")
    }

    @Test("A value outside the declared set stays listed, last, and can be picked again")
    func undeclaredSetValueStays() {
        var selection = SetValueSelection(declaredValues: ["a", "b"], text: "a, zz")
        #expect(selection.undeclaredValues == ["zz"])
        #expect(selection.contains("zz"))
        selection.set("b", isSelected: true)
        #expect(selection.text == "a,b,zz")
        selection.set("zz", isSelected: false)
        #expect(selection.undeclaredValues == ["zz"])
        #expect(selection.text == "a,b")
    }

    @Test("A set nobody changed keeps its stored text, and clearing every value gives the empty set")
    func untouchedAndEmptiedSets() {
        var selection = SetValueSelection(declaredValues: ["a", "b"], text: "b,a")
        selection.set("a", isSelected: false)
        selection.set("a", isSelected: true)
        #expect(!selection.isEdited)
        #expect(selection.text == "b,a")

        selection.set("a", isSelected: false)
        selection.set("b", isSelected: false)
        #expect(selection.isEdited)
        #expect(selection.text == "")
        #expect(!SetValueSelection(declaredValues: ["a"], text: nil).isEdited)
    }

    // MARK: - Foreign key failures

    @Test("A foreign key popover names the table and gives the server's first line")
    func foreignKeyFailureKeepsTheServersWords() {
        let failure = ForeignKeyReadFailure(
            table: "customers",
            error: DatabaseError.queryFailed("permission denied for table customers\nLINE 1: SELECT")
        )
        #expect(failure.title == String(format: String(localized: "Couldn't Read “%@”"), "customers"))
        #expect(failure.message == "permission denied for table customers")
        #expect(failure.canRetry)
    }

    @Test("A key nobody can read offers no retry, since the answer would be the same")
    func unreadableKeyHasNoRetry() {
        let failure = ForeignKeyReadFailure(table: "customers", error: ForeignKeyRowFetcher.FetchFailure.unreadableKey)
        #expect(failure.message == ForeignKeyRowFetcher.FetchFailure.unreadableKeyMessage)
        #expect(!failure.canRetry)
        #expect(ForeignKeyReadFailure(table: "customers", error: ForeignKeyRowFetcher.FetchFailure.noConnection).canRetry)
    }

    // MARK: - Invalid JSON

    @Test("Invalid JSON is one question: Keep as Text takes Return, Discard Changes only when closing and red")
    func invalidJSONAlert() {
        let saving = InvalidJSONAlert.content(closing: false)
        #expect(saving.kind.buttons.map(\.title) == [String(localized: "Keep as Text"), String(localized: "Cancel")])
        #expect(saving.kind.buttons.first?.keyEquivalent == "\r")

        let closing = InvalidJSONAlert.content(closing: true).kind.buttons
        #expect(closing.map(\.title) == [String(localized: "Keep as Text"), String(localized: "Cancel"), String(localized: "Discard Changes")])
        #expect(closing.last?.isDestructive == true)
        #expect(closing.last?.keyEquivalent == "")
        #expect(closing[1].keyEquivalent == "\u{1B}")

        let kind = InvalidJSONAlert.content(closing: true).kind
        func answer(_ index: Int) -> InvalidJSONAlert.Answer {
            let response = NSApplication.ModalResponse(rawValue: NSApplication.ModalResponse.alertFirstButtonReturn.rawValue + index)
            return InvalidJSONAlert.answer(to: AlertResult(role: kind.role(for: response), suppressed: false, withdrawn: false))
        }
        #expect(answer(0) == .keepAsText)
        #expect(answer(1) == .cancel)
        #expect(answer(2) == .discard)
    }

    // MARK: - Typed menus

    @Test("The enum menu lists its values, then NULL last with a checkmark when it is the value")
    func enumMenuPutsNullLast() {
        let nullMenu = EnumMenuPicker.makeEnumMenu(
            allowedValues: ["paid", "shipped"], currentValue: nil, isNullable: true, defaultValue: nil
        ) { _ in }
        #expect(nullMenu.items.map(\.title) == ["paid", "shipped", "", String(localized: "NULL")])
        #expect(nullMenu.items.last?.state == .on)
        #expect(nullMenu.items.first?.state == .off)

        let valueMenu = EnumMenuPicker.makeEnumMenu(
            allowedValues: ["paid", "shipped"], currentValue: "shipped", isNullable: true, defaultValue: nil
        ) { _ in }
        #expect(valueMenu.items[1].state == .on)
        #expect(valueMenu.items.last?.state == .off)

        let required = EnumMenuPicker.makeEnumMenu(
            allowedValues: ["paid"], currentValue: "paid", isNullable: false, defaultValue: nil
        ) { _ in }
        #expect(required.items.map(\.title) == ["paid"])
    }

    // MARK: - Dates

    @Test("A date edited in the picker is written in its own spelling and zone")
    func dateRoundTripKeepsFormatAndZone() throws {
        let parsed = try #require(DatabaseDateParser.parse("2026-12-10 16:30:00+07"))
        #expect(parsed.carriesItsOwnZone)
        let later = parsed.wholeSecond.addingTimeInterval(90)
        #expect(DateEditingService.string(from: later, like: parsed, offered: .dateAndTime) == "2026-12-10 16:31:30+07")

        let naive = try #require(DatabaseDateParser.parse("2026-12-10T09:00:00.25"))
        let edited = DateEditingService.string(from: naive.wholeSecond.addingTimeInterval(3_600), like: naive, offered: .dateAndTime)
        #expect(edited == "2026-12-10T10:00:00.25")

        let date = try #require(DatabaseDateParser.parse("2026-12-24"))
        #expect(DateEditingService.string(from: date.wholeSecond.addingTimeInterval(86_400), like: date, offered: .dateOnly) == "2026-12-25")
    }

    @Test("The picker shows the parts the column has, with seconds")
    func pickerElements() {
        #expect(SystemDatePicker.elements(for: .dateOnly) == .yearMonthDay)
        #expect(SystemDatePicker.elements(for: .timeOnly) == .hourMinuteSecond)
        #expect(SystemDatePicker.elements(for: .dateAndTime) == [.yearMonthDay, .hourMinuteSecond])
    }
}
