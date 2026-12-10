//
//  HelpMenuBuilder.swift
//  TablePro
//

import AppKit

// The stock "TablePro Help" item is left out: `showHelp:` says "Help isn't available" with no Help Book registered.
// Website, GitHub and Acknowledgements live in the About panel's credits line.
@MainActor
enum HelpMenuBuilder {
    static func build() -> NSMenuItem {
        MenuItemFactory.menu(String(localized: "Help"), items: [
            MenuItemFactory.item(
                String(localized: "Getting Started"),
                action: #selector(AppDelegate.openGettingStarted(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Documentation"),
                action: #selector(AppDelegate.openDocumentation(_:))
            ),
            MenuItemFactory.item(
                String(localized: "What's New"),
                action: #selector(AppDelegate.openChangelog(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Set Up TablePro…"),
                action: #selector(AppDelegate.showSetupGuide(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Open Sample Database"),
                action: #selector(AppDelegate.openSampleDatabase(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Keyboard Shortcuts"),
                action: #selector(AppDelegate.showKeyboardShortcuts(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                String(localized: "Report an Issue"),
                action: #selector(AppDelegate.reportAnIssue(_:))
            ),
            // Validation retitles it for someone who has paid, whose window offers no license.
            MenuItemFactory.item(
                String(localized: "Buy a License…"),
                action: #selector(AppDelegate.showSupport(_:))
            )
        ])
    }

    static func supportTitle(for audience: SupportAudience) -> String {
        switch audience {
        case .prospect: String(localized: "Buy a License…")
        case .supporter: String(localized: "Support TablePro")
        }
    }
}
