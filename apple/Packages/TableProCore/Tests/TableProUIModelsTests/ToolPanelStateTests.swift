import Testing

import TableProUIModels

struct ToolPanelStateTests {
    @Test("A panel nothing has been read for yet is loading")
    func loadingBeforeTheFirstRead() {
        #expect(ToolPanelState.resolve(hasLoaded: false, isEmpty: true, failure: nil) == .loading)
    }

    @Test("Rows already on hand show before the panel's first read is recorded")
    func rowsOnHandShow() {
        #expect(ToolPanelState.resolve(hasLoaded: false, isEmpty: false, failure: nil) == .loaded(staleFailure: nil))
        #expect(ToolPanelState.resolve(hasLoaded: false, isEmpty: false, failure: "timeout") == .loaded(staleFailure: "timeout"))
    }

    @Test("A read that returned no rows is empty, not loading")
    func emptyAfterARead() {
        #expect(ToolPanelState.resolve(hasLoaded: true, isEmpty: true, failure: nil) == .empty)
    }

    @Test("A failure with nothing to show replaces the panel and offers Retry")
    func failureWithNothingToShow() {
        let state = ToolPanelState.resolve(hasLoaded: false, isEmpty: true, failure: "permission denied")
        #expect(state == .failed(message: "permission denied"))
        #expect(state.offersRetry)
    }

    @Test("A failure after rows landed keeps the rows and offers Retry")
    func failureKeepsEarlierRows() {
        let state = ToolPanelState.resolve(hasLoaded: true, isEmpty: false, failure: "timeout")
        #expect(state == .loaded(staleFailure: "timeout"))
        #expect(state.offersRetry)
    }

    @Test("A failure after an empty read has nothing to keep")
    func failureAfterEmptyRead() {
        #expect(ToolPanelState.resolve(hasLoaded: true, isEmpty: true, failure: "timeout") == .failed(message: "timeout"))
    }

    @Test("An empty failure message reads as no failure")
    func blankFailureIsIgnored() {
        #expect(ToolPanelState.resolve(hasLoaded: true, isEmpty: false, failure: "") == .loaded(staleFailure: nil))
    }

    @Test("Loaded, empty and loading panels offer no Retry")
    func noRetryWithoutAFailure() {
        #expect(!ToolPanelState.loading.offersRetry)
        #expect(!ToolPanelState.empty.offersRetry)
        #expect(!ToolPanelState.loaded(staleFailure: nil).offersRetry)
    }
}
