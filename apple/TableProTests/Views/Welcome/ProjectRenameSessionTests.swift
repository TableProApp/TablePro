import Foundation
@testable import TablePro
import Testing

@MainActor
struct ProjectRenameSessionTests {
    private let fixture: ProjectLibraryFixture
    private let model: ManageProjectsViewModel

    init() throws {
        let fixture = try ProjectLibraryFixture()
        self.fixture = fixture
        model = ManageProjectsViewModel(storage: fixture.projects, appEvents: fixture.appEvents)
    }

    private func session(for project: ConnectionProject, typing text: String) -> ProjectRenameSession {
        var session = ProjectRenameSession(project: project)
        session.text = text
        return session
    }

    @Test("A session starts from the stored name")
    func startsFromStoredName() throws {
        let acme = try fixture.projects.createProject(name: "Acme")

        let session = ProjectRenameSession(project: acme)

        #expect(session.projectId == acme.id)
        #expect(session.text == "Acme")
    }

    @Test("A name left as it was closes the field and writes nothing")
    func unchangedNameCloses() throws {
        let acme = try fixture.projects.createProject(name: "Acme")
        model.reload()
        let journalled = fixture.journal.changes.count

        #expect(session(for: acme, typing: "Acme").commit(in: model))

        #expect(fixture.journal.changes.count == journalled)
        #expect(model.errorMessage == nil)
    }

    @Test("An untouched field keeps a name another device gave the project meanwhile")
    func untouchedFieldKeepsRemoteRename() throws {
        let acme = try fixture.projects.createProject(name: "Acme")
        model.reload()
        let session = ProjectRenameSession(project: acme)
        try fixture.projects.renameProject(id: acme.id, to: "Globex")
        model.reload()
        let journalled = fixture.journal.changes.count

        #expect(session.commit(in: model))

        #expect(fixture.projects.loadProjects().map(\.name) == ["Globex"])
        #expect(fixture.journal.changes.count == journalled)
    }

    @Test("A new name is saved trimmed and closes the field")
    func newNameIsSaved() throws {
        let acme = try fixture.projects.createProject(name: "Acme")
        model.reload()

        #expect(session(for: acme, typing: "  Globex  ").commit(in: model))

        #expect(fixture.projects.loadProjects().map(\.name) == ["Globex"])
        #expect(model.projects.map(\.name) == ["Globex"])
        #expect(model.errorMessage == nil)
    }

    @Test("A name another project holds keeps the field open with the reason")
    func takenNameKeepsFieldOpen() throws {
        let acme = try fixture.projects.createProject(name: "Acme")
        try fixture.projects.createProject(name: "Globex")
        model.reload()

        #expect(!session(for: acme, typing: "globex").commit(in: model))

        #expect(model.errorMessage == ProjectStorageError.duplicateName("globex").localizedDescription)
        #expect(fixture.projects.loadProjects().map(\.name) == ["Acme", "Globex"])
    }

    @Test("An empty name keeps the field open with the reason")
    func emptyNameKeepsFieldOpen() throws {
        let acme = try fixture.projects.createProject(name: "Acme")
        model.reload()

        #expect(!session(for: acme, typing: "   ").commit(in: model))

        #expect(model.errorMessage == ProjectStorageError.emptyName.localizedDescription)
        #expect(fixture.projects.loadProjects().map(\.name) == ["Acme"])
    }

    @Test("A project deleted elsewhere closes the field without a write")
    func deletedProjectCloses() throws {
        let acme = try fixture.projects.createProject(name: "Acme")
        model.reload()
        try fixture.projects.deleteProject(id: acme.id)
        model.reload()

        #expect(session(for: acme, typing: "Globex").commit(in: model))

        #expect(fixture.projects.loadProjects().isEmpty)
        #expect(model.errorMessage == nil)
    }
}
