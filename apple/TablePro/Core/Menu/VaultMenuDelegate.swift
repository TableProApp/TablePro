//
//  VaultMenuDelegate.swift
//  TablePro
//

import AppKit
import TableProFFI

// File > Vault, hidden while no team offers vaults.
@MainActor
internal enum VaultMenuGroup {
    internal static let identifier = NSUserInterfaceItemIdentifier("file.vault")

    internal static func update(in fileMenu: NSMenu) {
        apply(isShown: isAvailable(TeamVaults.shared), in: fileMenu)
    }

    internal static func isAvailable(_ vaults: TeamVaults) -> Bool {
        vaults.teams.contains { vaults.offersVaults($0.id) }
    }

    internal static func apply(isShown: Bool, in fileMenu: NSMenu) {
        guard let item = fileMenu.items.first(where: { $0.identifier == identifier }), item.isHidden == isShown else { return }
        item.isHidden = !isShown
    }
}

@MainActor
internal final class VaultMenuDelegate: NSObject, NSMenuDelegate {
    private let vaults: @MainActor () -> TeamVaults
    private let offersEditTogether: @MainActor () -> Bool

    internal init(
        vaults: @escaping @MainActor () -> TeamVaults = { .shared },
        offersEditTogether: @escaping @MainActor () -> Bool = { !TeamLibrary.shared.liveVaultIDs.isEmpty }
    ) {
        self.vaults = vaults
        self.offersEditTogether = offersEditTogether
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        let vaults = vaults()
        let new = NSMenuItem(
            title: String(localized: "New Vault…"),
            action: vaults.teamsToMakeIn.isEmpty ? nil : #selector(AppDelegate.newVault(_:)),
            keyEquivalent: ""
        )
        menu.addItem(new)
        if offersEditTogether() {
            menu.addItem(NSMenuItem(
                title: String(localized: "Edit Together"),
                action: #selector(MainSplitViewController.toggleEditTogether(_:)),
                keyEquivalent: ""
            ))
        }
        let offered = vaults.teams.filter { vaults.offersVaults($0.id) }
        guard !offered.isEmpty else { return }
        menu.addItem(.separator())
        menu.addItem(.sectionHeaderCompat(title: String(localized: "Vault Settings")))
        for team in offered {
            let titles = vaults.titles(of: team.id)
            for vault in vaults.lists[team.id]?.vaults ?? [] {
                let name = titles[vault.id] ?? vault.name
                let title = offered.count > 1
                    ? String(format: String(localized: "%1$@, %2$@", comment: "A vault, then its team"), name, team.name)
                    : name
                let item = NSMenuItem(
                    title: String(format: String(localized: "%@…"), title),
                    action: #selector(AppDelegate.openVaultSettings(_:)),
                    keyEquivalent: ""
                )
                item.representedObject = VaultMenuTarget(id: vault.id, name: name, teamID: team.id)
                menu.addItem(item)
            }
        }
    }

    // No row carries a key equivalent, so a keystroke never needs the list built.
    func menuHasKeyEquivalent(
        _ menu: NSMenu,
        for event: NSEvent,
        target: AutoreleasingUnsafeMutablePointer<AnyObject?>,
        action: UnsafeMutablePointer<Selector?>
    ) -> Bool {
        false
    }
}

internal struct VaultMenuTarget: Equatable {
    let id: String
    let name: String
    let teamID: String
}
