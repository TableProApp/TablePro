//
//  WelcomeListState.swift
//  TablePro
//

import Foundation

internal enum WelcomeListState: Equatable {
    case unreadable
    case firstRun
    case emptyProject(String)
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

        internal init(
            libraryUnreadable: Bool = false,
            hasAnyConnection: Bool,
            hasVisibleContent: Bool,
            searchText: String,
            isTagFiltered: Bool,
            activeProjectName: String? = nil
        ) {
            self.libraryUnreadable = libraryUnreadable
            self.hasAnyConnection = hasAnyConnection
            self.hasVisibleContent = hasVisibleContent
            self.searchText = searchText
            self.isTagFiltered = isTagFiltered
            self.activeProjectName = activeProjectName
        }
    }

    internal static func resolve(_ input: Input) -> WelcomeListState {
        // Linked and team rows would hide that the person's own connections did not load.
        if input.libraryUnreadable { return .unreadable }
        if input.hasVisibleContent { return .content }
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

// The first-run pane's buttons: New Connection leads as it does on an empty project, then the sample, which needs nothing
// set up, then another app's connections when the probe found some.
internal enum WelcomeFirstRunAction: Equatable {
    case newConnection
    case openSample
    case importFromApp

    internal static let primary: WelcomeFirstRunAction = .newConnection

    internal static func secondary(hasImportableApp: Bool) -> [WelcomeFirstRunAction] {
        hasImportableApp ? [.openSample, .importFromApp] : [.openSample]
    }

    internal var identifier: String {
        switch self {
        case .newConnection: "welcome-empty-new-connection"
        case .openSample: "welcome-empty-open-sample"
        case .importFromApp: "welcome-empty-import-app"
        }
    }
}
