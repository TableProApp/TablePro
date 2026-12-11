//
//  MenuValidationCoverageTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
private func flatten(_ menu: NSMenu) -> [NSMenuItem] {
    menu.items.flatMap { item -> [NSMenuItem] in
        guard let submenu = item.submenu else { return [item] }
        return [item] + flatten(submenu)
    }
}

@MainActor
private let liveValidatedSelectors: Set<Selector> = [
    #selector(NSSplitViewController.toggleSidebar(_:)),
    #selector(MainSplitViewController.toggleInspector(_:)),
    #selector(MainSplitViewController.toggleAssistant(_:)),
    #selector(MainSplitViewController.setResultView(_:)),
    #selector(MainSplitViewController.setChangesLayout(_:)),
    #selector(MainSplitViewController.toggleTableDDLAccess(_:)),
    #selector(MainSplitViewController.showPrivilegeGranteeInUsersAndRoles(_:)),
    #selector(MainSplitViewController.setSafeModeLevel(_:)),
    #selector(MainSplitViewController.requestDisconnect),
    #selector(MainSplitViewController.retryConnection),
    #selector(MainSplitViewController.editConnection(_:)),
    #selector(MainSplitViewController.zoomIn(_:)),
    #selector(MainSplitViewController.zoomOut(_:)),
]

@MainActor
struct MenuValidationCoverageTests {
    @Test("Every command the window owns is decided rather than left enabled by default")
    func everyOwnedSelectorIsDecided() {
        let context = MenuValidationContext()
        let undecided = flatten(MainMenuBuilder.build(keyboard: KeyboardSettings()).bar)
            .filter { !$0.isSeparatorItem && $0.submenu == nil }
            .compactMap(\.action)
            .filter { MainSplitViewController.instancesRespond(to: $0) }
            .filter { !liveValidatedSelectors.contains($0) }
            .filter { MainSplitViewController.resolvedEnablement($0, context: context) == nil }
            .map(NSStringFromSelector)

        #expect(
            undecided.isEmpty,
            "No arm in resolvedEnablement, so these stay enabled on a window that cannot run them: \(undecided)"
        )
    }

    // The Schema submenu is filled when it opens, so the walk above never sees New Schema.
    @Test("New Schema is decided rather than left enabled by default")
    func newSchemaIsDecided() {
        let selector = #selector(MainSplitViewController.createSchema(_:))
        #expect(MainSplitViewController.resolvedEnablement(selector, context: MenuValidationContext()) == false)

        var context = MenuValidationContext()
        context.isConnected = true
        context.canCreateSchema = true
        #expect(MainSplitViewController.resolvedEnablement(selector, context: context) == true)
    }

    @Test("Clear Selection needs a connection rather than merely a window")
    func clearSelectionNeedsAConnection() {
        let selector = #selector(MainSplitViewController.clearSelection(_:))
        #expect(MainSplitViewController.resolvedEnablement(selector, context: MenuValidationContext()) == false)

        var context = MenuValidationContext()
        context.isConnected = true
        #expect(MainSplitViewController.resolvedEnablement(selector, context: context) == true)
    }

    @Test("Each Focus command follows its own pane's readiness")
    func focusCommandsFollowTheirPane() {
        let commands: [(selector: Selector, keyPath: WritableKeyPath<MenuValidationContext, Bool>)] = [
            (#selector(MainSplitViewController.focusConnections(_:)), \.canFocusConnections),
            (#selector(MainSplitViewController.focusObjectList(_:)), \.canFocusObjectList),
            (#selector(MainSplitViewController.focusEditor(_:)), \.canFocusEditor),
            (#selector(MainSplitViewController.focusResults(_:)), \.canFocusResults),
            (#selector(MainSplitViewController.focusInspector(_:)), \.canFocusInspector),
            (#selector(MainSplitViewController.focusAssistant(_:)), \.canFocusAssistant),
        ]

        for command in commands {
            let name = NSStringFromSelector(command.selector)
            var context = MenuValidationContext()
            #expect(MainSplitViewController.resolvedEnablement(command.selector, context: context) == false, "\(name)")

            context[keyPath: command.keyPath] = true
            #expect(MainSplitViewController.resolvedEnablement(command.selector, context: context) == true, "\(name)")
        }
    }

    // The menu walk above never sees rows a delegate builds when its menu opens, Conversation History and the toolbar
    // activity area's database and schema menus among them. They carry no target, so each has to reach the window.
    @Test("Every delegate-filled row reaches the window and is decided there")
    func delegateFilledRowsAreAnsweredAndDecided() {
        let selectors: [Selector] = [
            ConversationHistoryMenuDelegate.action,
            ImportFormatMenuDelegate.action,
            ActivityDatabaseMenuDelegate.action,
            ActivityDatabaseMenuDelegate.otherAction,
            ActivitySchemaMenuDelegate.action,
            ActivitySchemaMenuDelegate.otherAction,
        ]
        for selector in selectors {
            let name = NSStringFromSelector(selector)
            #expect(MainSplitViewController.instancesRespond(to: selector), "\(name) reaches nothing")
            guard !liveValidatedSelectors.contains(selector) else { continue }
            #expect(
                MainSplitViewController.resolvedEnablement(selector, context: MenuValidationContext()) != nil,
                "\(name) has no arm, so it stays lit over a window that cannot run it"
            )
        }
    }

    @Test("The conversation commands follow the assistant")
    func conversationCommandsFollowTheAssistant() {
        let newConversation = #selector(MainSplitViewController.newAIConversation(_:))
        let switchConversation = #selector(MainSplitViewController.switchAIConversation(_:))
        let clearConversations = #selector(MainSplitViewController.clearAIConversations(_:))

        var context = MenuValidationContext()
        #expect(MainSplitViewController.resolvedEnablement(newConversation, context: context) == false)
        #expect(MainSplitViewController.resolvedEnablement(switchConversation, context: context) == false)
        #expect(MainSplitViewController.resolvedEnablement(clearConversations, context: context) == false)

        context.hasAssistantConversation = true
        #expect(MainSplitViewController.resolvedEnablement(newConversation, context: context) == true)
        #expect(
            MainSplitViewController.resolvedEnablement(clearConversations, context: context) == false,
            "Nothing stored is nothing to clear"
        )

        context.hasStoredConversations = true
        #expect(MainSplitViewController.resolvedEnablement(switchConversation, context: context) == true)
        #expect(MainSplitViewController.resolvedEnablement(clearConversations, context: context) == true)

    }

    // A delete with nothing open would ask about a conversation the user cannot see.
    @Test("Delete Conversation needs a conversation on screen")
    func deleteConversationNeedsAnOpenConversation() {
        let delete = #selector(MainSplitViewController.deleteAIConversation(_:))
        var context = MenuValidationContext()
        context.hasAssistantConversation = true
        context.hasStoredConversations = true
        #expect(MainSplitViewController.resolvedEnablement(delete, context: context) == false)

        context.hasActiveConversation = true
        #expect(MainSplitViewController.resolvedEnablement(delete, context: context) == true)

        context.hasAssistantConversation = false
        #expect(MainSplitViewController.resolvedEnablement(delete, context: context) == false)
    }

    @Test("Delete Conversation dims under a sheet, since it asks in one")
    func deleteConversationIsASheetCommand() {
        #expect(MainSplitViewController.sheetCommandSelectors.contains(
            #selector(MainSplitViewController.deleteAIConversation(_:))
        ))
    }

    @Test("A command the window does not own is left alone")
    func foreignSelectorsFallThrough() {
        let selector = #selector(NSWindow.performClose(_:))
        #expect(MainSplitViewController.resolvedEnablement(selector, context: MenuValidationContext()) == nil)
        #expect(MainSplitViewController.isEnabled(selector, context: MenuValidationContext()))
    }
}
