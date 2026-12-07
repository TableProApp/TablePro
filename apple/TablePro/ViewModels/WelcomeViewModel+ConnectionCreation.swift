//
//  WelcomeViewModel+ConnectionCreation.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProImport

extension WelcomeViewModel {
    func handle(_ request: WelcomeRequest) {
        switch request {
        case .exportConnections:
            let listed = scopedLibrary.connections
            guard !listed.isEmpty else { return }
            exportConnections(listed)
        case .importConnections:
            importConnectionsFromFile()
        case .importFromApp:
            importConnectionsFromApp()
        case .importFromAWS:
            importConnectionsFromAWS()
        case .importFromURL:
            WindowOpener.shared.openConnectionFormForURL()
        case .openProjectFolder:
            openProjectFolder()
        case .importHandoff(let handoff):
            handOff(handoff)
        case .newProject:
            activeSheet = .newProject
        case .manageProjects:
            activeSheet = .manageProjects
        case .resolveTeamLibraryConflicts:
            presentTeamLibraryConflicts()
        }
    }
}
