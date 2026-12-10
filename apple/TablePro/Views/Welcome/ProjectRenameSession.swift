//
//  ProjectRenameSession.swift
//  TablePro
//

import Foundation

// The text typed into a project row, kept apart from the stored name so a refused name stays on screen beside the reason.
internal struct ProjectRenameSession: Equatable {
    let projectId: UUID
    let originalName: String
    var text: String

    init(project: ConnectionProject) {
        projectId = project.id
        originalName = project.name
        text = project.name
    }

    // True when the field can close: the name was saved or left as it was, or the project went away meanwhile.
    // An untouched field saves nothing, so a rename that arrived from elsewhere while it was open stands.
    @MainActor
    func commit(in model: ManageProjectsViewModel) -> Bool {
        guard let project = model.projects.first(where: { $0.id == projectId }) else { return true }
        return text == originalName || text == project.name || model.rename(projectId, to: text)
    }
}
