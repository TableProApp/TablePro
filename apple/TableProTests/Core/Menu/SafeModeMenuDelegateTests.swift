//
//  SafeModeMenuDelegateTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProUIModels
import Testing

@MainActor
struct SafeModeMenuDelegateTests {
    private static let agentFloor = SafeModeFloor(level: .alert, reason: .agentMode)
    private static let touchID = DeviceOwnerProof(biometry: .touchID, secret: .password)

    private static func populate(_ status: SafeModeStatus?) -> NSMenu {
        let menu = NSMenu()
        SafeModeMenuDelegate.populate(menu, with: status, proof: touchID)
        return menu
    }

    private static func tileItems(in menu: NSMenu) -> [NSMenuItem] {
        let titles = Set(SafeModeTile.allCases.map { $0.title(proof: touchID) })
        return menu.items.filter { titles.contains($0.title) }
    }

    private static func switchItem(in menu: NSMenu) -> NSMenuItem? {
        menu.items.first { $0.title == SafeModeMenuDelegate.everyStatementTitle }
    }

    @Test("The menu lists the picker's four choices, then the every-statement switch")
    func listsTheTilesThenTheSwitch() {
        let menu = Self.populate(SafeModeStatus(level: .silent, floor: nil))

        #expect(Self.tileItems(in: menu).map { $0.title } == SafeModeTile.allCases.map { $0.title(proof: Self.touchID) })
        #expect(menu.items.count == SafeModeTile.allCases.count + 2)
        #expect(menu.items[SafeModeTile.allCases.count].isSeparatorItem)
        #expect(menu.items.last?.title == SafeModeMenuDelegate.everyStatementTitle)
    }

    @Test("Under a floor the menu offers only the choices the floor allows")
    func listOffersOnlyAllowedTiles() {
        let menu = Self.populate(SafeModeStatus(level: .alert, floor: Self.agentFloor))

        #expect(Self.tileItems(in: menu).map { $0.title } == [SafeModeTile.askFirst, .askWithProof, .readOnly].map { $0.title(proof: Self.touchID) })
    }

    @Test("A choice keeps the switch's position, so picking it sets the level it names", arguments: [
        (SafeModeLevel.alert, [SafeModeLevel.silent, .alert, .safeMode, .readOnly]),
        (.alertFull, [.silent, .alertFull, .safeModeFull, .readOnly]),
    ])
    func tilesKeepTheSwitch(current: SafeModeLevel, targets: [SafeModeLevel]) {
        let menu = Self.populate(SafeModeStatus(level: current, floor: nil))

        #expect(Self.tileItems(in: menu).compactMap { ($0.representedObject as? String).flatMap(SafeModeLevel.init) } == targets)
    }

    @Test("The checkmark is on the choice in force")
    func checkmarkFollowsTheLevelInForce() {
        let menu = Self.populate(SafeModeStatus(level: .safeModeFull, floor: Self.agentFloor))

        let checked = Self.tileItems(in: menu).filter { $0.state == .on }
        #expect(checked.map { $0.title } == [SafeModeTile.askWithProof.title(proof: Self.touchID)])
        #expect(Self.switchItem(in: menu)?.state == .on)
    }

    @Test("The switch moves between the two levels of the choice in force", arguments: [
        (SafeModeLevel.alert, SafeModeLevel.alertFull), (.alertFull, .alert), (.safeMode, .safeModeFull), (.safeModeFull, .safeMode),
    ])
    func switchTogglesWithinTheTile(current: SafeModeLevel, target: SafeModeLevel) {
        let menu = Self.populate(SafeModeStatus(level: current, floor: nil))

        #expect(Self.switchItem(in: menu)?.representedObject as? String == target.rawValue)
    }

    @Test("The switch sets nothing on a choice that never asks, or where the floor rules out the other level", arguments: [
        SafeModeStatus(level: .silent, floor: nil),
        SafeModeStatus(level: .readOnly, floor: nil),
        SafeModeStatus(level: .alertFull, floor: SafeModeFloor(level: .alertFull, reason: .managedPolicy)),
    ])
    func switchIsDimmedWhereItCannotMove(status: SafeModeStatus) {
        let menu = Self.populate(status)

        #expect(Self.switchItem(in: menu)?.representedObject == nil)
    }

    @Test("The floor's reason closes the list as a disabled footnote", arguments: [
        SafeModeFloor(level: .alert, reason: .agentMode),
        SafeModeFloor(level: .readOnly, reason: .readOnlyEngine),
        SafeModeFloor(level: .readOnly, reason: .remoteDatabaseFile),
        SafeModeFloor(level: .safeMode, reason: .managedPolicy),
    ])
    func floorReasonIsTheFootnote(floor: SafeModeFloor) throws {
        let menu = Self.populate(SafeModeStatus(level: floor.level, floor: floor))

        let footnote = try #require(menu.items.last)
        #expect(menu.items.dropLast().last?.isSeparatorItem == true)
        #expect(!footnote.isEnabled)
        #expect(footnote.action == nil)
        #expect(Self.unwrapped(footnote) == floor.explanation)
    }

    @Test("With no session every choice is listed, unchecked, and the switch sets nothing")
    func noSessionListsEveryTileUnchecked() {
        let menu = Self.populate(nil)

        #expect(Self.tileItems(in: menu).count == SafeModeTile.allCases.count)
        #expect(Self.tileItems(in: menu).allSatisfy { $0.state == .off })
        #expect(Self.switchItem(in: menu)?.representedObject == nil)
    }

    @Test("Opening the list again rebuilds it rather than appending")
    func repopulatingReplacesTheItems() {
        let menu = NSMenu()
        let status = SafeModeStatus(level: .alert, floor: Self.agentFloor)

        SafeModeMenuDelegate.populate(menu, with: status, proof: Self.touchID)
        let first = menu.items.count
        SafeModeMenuDelegate.populate(menu, with: status, proof: Self.touchID)

        #expect(menu.items.count == first)
    }

    @Test("The footnote wraps to the list's width instead of widening it")
    func footnoteWraps() throws {
        let explanation = SafeModeFloor(level: .readOnly, reason: .remoteDatabaseFile).explanation
        let item = MenuFootnote.item(explanation)
        let lines = try #require(item.attributedTitle?.string.components(separatedBy: "\n"))

        #expect(lines.count > 1)
        for line in lines {
            let width = (line as NSString).size(withAttributes: [.font: MenuFootnote.font]).width
            #expect(width <= MenuFootnote.wrapWidth + 1, "\(line)")
        }
        #expect(Self.unwrapped(item) == explanation)
    }

    private static func unwrapped(_ item: NSMenuItem) -> String? {
        item.attributedTitle?.string.replacingOccurrences(of: "\n", with: " ")
    }
}
