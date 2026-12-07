//
//  ProjectRenameSession.swift
//  TablePro
//

import Foundation

// The text typed into a project row, kept apart from the stored name so a refused name stays on screen beside the reason.
internal struct ProjectRenameSession: Equatable {
    let projectId: UUID
    var text: String

    init(project: ConnectionProject) {
        projectId = project.id
        text = project.name
    }

    // True when the field can close: the name was saved or left as it was, or the project went away meanwhile.
    @MainActor
    func commit(in model: ManageProjectsViewModel) -> Bool {
        guard let project = model.projects.first(where: { $0.id == projectId }) else { return true }
        return text == project.name || model.rename(projectId, to: text)
    }
}
