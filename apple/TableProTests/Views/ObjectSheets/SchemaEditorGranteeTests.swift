//
//  SchemaEditorGranteeTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct SchemaEditorGranteeTests {
    private func model() -> SchemaEditorViewModel {
        SchemaEditorViewModel(
            mode: .create,
            connectionId: UUID(),
            databaseType: .postgresql,
            database: "shop",
            services: .live
        )
    }

    @Test("A role added with + comes off again with −, and nothing is left to grant")
    func addThenRemove() {
        let model = model()
        model.addGrantee(.role("analyst"))
        model.addGrantee(.publicGroup)
        #expect(model.granteeRows.count == 2)
        #expect(model.canRemoveGrantee(.role("analyst")))

        model.removeGrantee(.role("analyst"))
        #expect(model.granteeRows.map(\.grantee) == [.publicGroup])
        #expect(!model.canRemoveGrantee(.role("analyst")))
    }
}
