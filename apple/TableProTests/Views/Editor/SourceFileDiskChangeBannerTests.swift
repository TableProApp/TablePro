//
//  SourceFileDiskChangeBannerTests.swift
//  TableProTests
//

@testable import TablePro
import Testing

@MainActor
struct SourceFileDiskChangeBannerTests {
    // The app follows a rename and a move on one volume. A file it lost may still exist, so nothing says it was deleted.
    @Test("A file that is no longer at its path can't be found, rather than was deleted")
    func missingFileIsNotCalledDeleted() {
        let banner = SourceFileDiskChangeBanner(
            fileName: "report.sql",
            change: .missing,
            onReload: {},
            onSaveAs: {},
            onDismiss: {}
        )
        #expect(banner.message == "“report.sql” Can't Be Found")
    }
}
