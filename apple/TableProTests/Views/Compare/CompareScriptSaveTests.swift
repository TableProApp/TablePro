//
//  CompareScriptSaveTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProUIModels
import Testing

@MainActor
struct CompareScriptSaveTests {
    @Test("A script that could not be saved says so with the reason")
    func failureIsReported() throws {
        let error = CocoaError(.fileWriteNoPermission)
        let presentation = try #require(CompareScriptPane.saveFailure(error))
        #expect(presentation.title == "Couldn't Save the Script")
        #expect(presentation.message == error.localizedDescription)
    }

    @Test("Closing the save panel is not a failure")
    func cancelIsQuiet() {
        #expect(CompareScriptPane.saveFailure(CocoaError(.userCancelled)) == nil)
    }
}
