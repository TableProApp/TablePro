//
//  ConnectionEditorSheetController+Testing.swift
//  TableProTests
//

@testable import TablePro

// A test's editor is made from a store, so its form is up from the start.
extension ConnectionEditorSheetController {
    var formContent: ConnectionEditorViewController {
        guard let form else { preconditionFailure("The editor is still at its engine step") }
        return form
    }

    var formStore: ConnectionEditorStore { formContent.store }
}
