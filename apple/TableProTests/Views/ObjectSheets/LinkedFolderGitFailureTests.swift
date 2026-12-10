//
//  LinkedFolderGitFailureTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProUIModels
import Testing

@MainActor
struct LinkedFolderGitFailureTests {
    @Test("A git failure offers Try Again and carries git's own output as its details")
    func failureOffersRetryAndOutput() {
        let output = "There is no tracking information for the current branch.\nPlease specify which branch you want to merge with."
        let presentation = LinkedFolderGitActions.failurePresentation(
            .failed(output: output),
            title: "Couldn't Pull “sql-scripts”"
        )
        #expect(presentation.title == "Couldn't Pull “sql-scripts”")
        #expect(presentation.actions == [.retry])
        #expect(presentation.details == output)
        #expect(presentation.offersDetails)
    }

    @Test("A failure that would fail the same way again offers no Try Again")
    func unretryableFailures() {
        for failure in [LinkedFolderGitError.gitUnavailable, .notInRepository, .outputTooLarge] {
            let presentation = LinkedFolderGitActions.failurePresentation(failure, title: "Couldn't Push “sql-scripts”")
            #expect(presentation.actions.isEmpty)
            #expect(!presentation.offersDetails)
        }
        #expect(LinkedFolderGitError.timedOut.isRetryable)
        #expect(LinkedFolderGitError.busy.isRetryable)
    }
}
