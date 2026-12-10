//
//  DataFileMenuGroupTests.swift
//  TableProTests
//

import AppKit
import Carbon.HIToolbox
@testable import TablePro
import Testing

private final class FiringTarget: NSObject {
    var fired = 0
    @objc func fire(_ sender: Any?) { fired += 1 }
}

@MainActor
struct DataFileMenuGroupTests {
    private func dataMenu() throws -> NSMenu {
        try #require(DataMenuBuilder.build(keyboard: KeyboardSettings()).submenu)
    }

    private func flatten(_ items: [NSMenuItem]) -> [NSMenuItem] {
        items.flatMap { [$0] + flatten($0.submenu?.items ?? []) }
    }

    private func group(in menu: NSMenu) -> [NSMenuItem] {
        flatten(Array(DataFileMenuGroup.items(in: menu)))
    }

    private func others(in menu: NSMenu) -> [NSMenuItem] {
        let start = menu.items.firstIndex { $0.identifier == DataFileMenuGroup.separatorIdentifier } ?? menu.items.count
        return flatten(Array(menu.items[..<start]))
    }

    private func headerRowItem(in menu: NSMenu) throws -> NSMenuItem {
        let identifier = MenuItemFactory.identifier(for: .toggleHeaderRow)
        return try #require(group(in: menu).first { $0.identifier == identifier })
    }

    private func commandShiftH() throws -> NSEvent {
        let event = try #require(CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(kVK_ANSI_H), keyDown: true))
        event.flags = [.maskCommand, .maskShift]
        return try #require(NSEvent(cgEvent: event))
    }

    @Test("The data file section closes the Data menu and is built hidden, down to every leaf")
    func builtHidden() throws {
        let menu = try dataMenu()
        let section = DataFileMenuGroup.items(in: menu)
        #expect(section.first?.isSeparatorItem == true)
        #expect(section.last === menu.items.last)
        #expect(group(in: menu).count > 20)
        #expect(group(in: menu).allSatisfy { $0.isHidden })
    }

    @Test("Showing and hiding the section leaves every other Data item visible")
    func togglesOnlyTheGroup() throws {
        let menu = try dataMenu()
        let others = others(in: menu)
        #expect(!others.isEmpty)

        DataFileMenuGroup.setShown(true, in: menu)
        #expect(group(in: menu).allSatisfy { !$0.isHidden })
        #expect(others.allSatisfy { !$0.isHidden })

        DataFileMenuGroup.setShown(false, in: menu)
        #expect(group(in: menu).allSatisfy { $0.isHidden })
        #expect(others.allSatisfy { !$0.isHidden })
    }

    @Test("Delete Rows and the sort commands sit in the part every window shows, once each")
    func rowCommandsLiveOutsideTheDataFileSection() throws {
        let menu = try dataMenu()
        let shownActions = others(in: menu).compactMap { $0.action }
        let commands = [
            #selector(RowDeleteCommandResponding.deleteSelectedRows(_:)),
            #selector(GridSortCommandResponding.sortAscendingByActiveColumn(_:)),
            #selector(GridSortCommandResponding.sortDescendingByActiveColumn(_:)),
            #selector(GridSortCommandResponding.clearSortFromDataMenu(_:)),
        ]
        let everyAction = flatten(menu.items).compactMap { $0.action }
        for command in commands {
            #expect(shownActions.contains(command), "\(command)")
            #expect(everyAction.filter { $0 == command }.count == 1, "\(command)")
        }
    }

    @Test("A connection window and a data file window both answer Delete Rows")
    func bothWindowsAnswerDeleteRows() {
        let delete = #selector(RowDeleteCommandResponding.deleteSelectedRows(_:))
        #expect(MainSplitViewController.instancesRespond(to: delete))
        #expect(DataFileSplitViewController.instancesRespond(to: delete))
        #expect(DataGridViewController.instancesRespond(to: #selector(GridSortCommandResponding.sortAscendingByActiveColumn(_:))))
    }

    @Test("Only a data file window's controller shows the section")
    func onlyADataFileReceiverShowsTheGroup() {
        #expect(DataFileMenuGroup.isShown(forReceiver: DataFileSplitViewController(document: DataFileDocument())))
        #expect(!DataFileMenuGroup.isShown(forReceiver: nil))
        #expect(!DataFileMenuGroup.isShown(forReceiver: NSObject()))
    }

    @Test("A hidden section's shortcut does not match and a shown one does")
    func hiddenShortcutDoesNotMatch() throws {
        let menu = try dataMenu()
        menu.delegate = nil
        let target = FiringTarget()
        let item = try headerRowItem(in: menu)
        item.target = target
        item.action = #selector(FiringTarget.fire(_:))

        #expect(!menu.performKeyEquivalent(with: try commandShiftH()))
        #expect(target.fired == 0)

        DataFileMenuGroup.setShown(true, in: menu)
        #expect(menu.performKeyEquivalent(with: try commandShiftH()))
        #expect(target.fired == 1)
    }

    // The test host has no data file window, so the delegate must hide a section left shown before AppKit matches the chord.
    @Test("The Data menu's delegate updates the section before a shortcut is matched")
    func delegateRunsBeforeKeyEquivalentMatching() throws {
        let menu = try dataMenu()
        #expect(menu.delegate is DataMenuDelegate)
        let target = FiringTarget()
        let item = try headerRowItem(in: menu)
        item.target = target
        item.action = #selector(FiringTarget.fire(_:))
        DataFileMenuGroup.setShown(true, in: menu)

        #expect(!menu.performKeyEquivalent(with: try commandShiftH()))
        #expect(target.fired == 0)
        #expect(group(in: menu).allSatisfy { $0.isHidden })
    }
}
