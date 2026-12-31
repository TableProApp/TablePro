//
//  WelcomeListState.swift
//  TablePro
//

import Foundation

internal enum WelcomeListState: Equatable {
    case unreadable
    case firstRun
    case emptyProject(String)
    case emptyVault(String, canWrite: Bool)
    case noSearchMatch(String)
    case noProjectSearchMatch(String, project: String)
    case noFilterMatch
    case content

    internal struct Input {
        internal let libraryUnreadable: Bool
        internal let hasAnyConnection: Bool
        internal let hasVisibleContent: Bool
        internal let searchText: String
        internal let isTagFiltered: Bool
        // Nil in All Connections.
        internal let activeProjectName: String?
        internal let activeVault: TeamLibraryVault?

        internal init(
            libraryUnreadable: Bool = false,
            hasAnyConnection: Bool,
            hasVisibleContent: Bool,
            searchText: String,
            isTagFiltered: Bool,
            activeProjectName: String? = nil,
            activeVault: TeamLibraryVault? = nil
        ) {
            self.libraryUnreadable = libraryUnreadable
            self.hasAnyConnection = hasAnyConnection
            self.hasVisibleContent = hasVisibleContent
            self.searchText = searchText
            self.isTagFiltered = isTagFiltered
            self.activeProjectName = activeProjectName
            self.activeVault = activeVault
        }
    }

    internal static func resolve(_ input: Input) -> WelcomeListState {
        // Linked and team rows would hide that the person's own connections did not load.
        if input.libraryUnreadable { return .unreadable }
        if input.hasVisibleContent { return .content }
        if let vault = input.activeVault {
            if !input.searchText.isEmpty { return .noProjectSearchMatch(input.searchText, project: vault.title) }
            if input.isTagFiltered { return .noFilterMatch }
            return .emptyVault(vault.title, canWrite: vault.canWrite)
        }
        guard let project = input.activeProjectName else {
            if !input.hasAnyConnection { return .firstRun }
            if !input.searchText.isEmpty { return .noSearchMatch(input.searchText) }
            if input.isTagFiltered { return .noFilterMatch }
            return .content
        }
        // The first run offers the sample database, which lands in no project, so a project never shows it.
        if !input.searchText.isEmpty { return .noProjectSearchMatch(input.searchText, project: project) }
        if input.isTagFiltered { return .noFilterMatch }
        return .emptyProject(project)
    }
}

// The panel beside the list already has New Connection and the sample, so the empty list offers them only while a narrow
// window hides that panel. New Connection leads as on an empty project; the sample needs nothing set up.
internal enum WelcomeFirstRunAction: Equatable {
    case newConnection
    case openSample
    case importFromApp

    internal static func primary(isActionsPanelHidden: Bool) -> WelcomeFirstRunAction? {
        isActionsPanelHidden ? .newConnection : nil
    }

    internal static func secondary(isActionsPanelHidden: Bool, hasImportableApp: Bool) -> [WelcomeFirstRunAction] {
        (isActionsPanelHidden ? [.openSample] : []) + (hasImportableApp ? [.importFromApp] : [])
    }

    internal var identifier: String {
        switch self {
        case .newConnection: "welcome-empty-new-connection"
        case .openSample: "welcome-empty-open-sample"
        case .importFromApp: "welcome-empty-import-app"
        }
    }
}
