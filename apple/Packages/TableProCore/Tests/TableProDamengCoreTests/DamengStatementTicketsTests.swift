import Foundation
import Testing

@testable import TableProDamengCore

struct DamengStatementTicketsTests {
    @Test("A Stop interrupts the statement on the wire and refuses the rest of its action")
    func stopEndsTheActionOnTheWire() {
        var tickets = DamengStatementTickets()
        let script = tickets.beginAction()
        let first = tickets.issue(action: script)
        let firstStarted = tickets.beginExecuting(first)
        let interrupts = tickets.stop()
        tickets.finishExecuting(first)
        let secondStarted = tickets.beginExecuting(tickets.issue(action: script))
        #expect(firstStarted && interrupts && !secondStarted)
        #expect(tickets.isStopped(script))
    }

    @Test("Another action's queued statement runs after a Stop and is not reported stopped")
    func stopLeavesAnotherActionsQueuedWorkAlone() {
        var tickets = DamengStatementTickets()
        let stream = tickets.beginAction()
        let write = tickets.beginAction()
        let streaming = tickets.issue(action: stream)
        let queued = tickets.issue(action: write)
        let streamStarted = tickets.beginExecuting(streaming)
        let interrupts = tickets.stop()
        tickets.finishExecuting(streaming)
        let writeStarted = tickets.beginExecuting(queued)
        #expect(streamStarted && interrupts && writeStarted)
        #expect(!tickets.isStopped(write))
    }

    @Test("A Stop between two statements of one action refuses the next without interrupting")
    func stopBetweenStatementsRefusesTheNextOne() {
        var tickets = DamengStatementTickets()
        let script = tickets.beginAction()
        let first = tickets.issue(action: script)
        let firstStarted = tickets.beginExecuting(first)
        tickets.finishExecuting(first)
        let interrupts = tickets.stop()
        let secondStarted = tickets.beginExecuting(tickets.issue(action: script))
        #expect(firstStarted && !interrupts && !secondStarted)
        #expect(tickets.isStopped(script))
    }

    @Test("A Stop after an action ended reaches nothing")
    func stopAfterTheActionEndedReachesNothing() {
        var tickets = DamengStatementTickets()
        let query = tickets.beginAction()
        let ticket = tickets.issue(action: query)
        let started = tickets.beginExecuting(ticket)
        tickets.finishExecuting(ticket)
        tickets.endAction(query)
        let interrupts = tickets.stop()
        let next = tickets.beginAction()
        let nextStarted = tickets.beginExecuting(tickets.issue(action: next))
        #expect(started && !interrupts && nextStarted)
        #expect(!tickets.isStopped(query))
    }

    @Test("A Stop does not interrupt a COMMIT")
    func stopLeavesATransactionEndAlone() {
        var tickets = DamengStatementTickets()
        let started = tickets.beginExecuting(tickets.issue(action: nil))
        let interrupts = tickets.stop()
        #expect(started && !interrupts)
    }

    @Test("A cancelled task interrupts only its executing statement, drops a queued one and ignores a finished one")
    func taskCancellationReachesOnlyItsOwnStatement() {
        var tickets = DamengStatementTickets()
        let executing = tickets.issue(action: nil)
        let queued = tickets.issue(action: nil)
        let started = tickets.beginExecuting(executing)
        let onTheWire = tickets.cancel(executing)
        let waiting = tickets.cancel(queued)
        let again = tickets.cancel(queued)
        tickets.finishExecuting(executing)
        let finished = tickets.cancel(executing)
        let queuedStarted = tickets.beginExecuting(queued)
        #expect(started && !queuedStarted)
        #expect(onTheWire == .interruptConnection)
        #expect(waiting == .dropQueued)
        #expect(again == .ignore)
        #expect(finished == .ignore)
    }

    @Test("A stopped action stays stopped across a rebuilt connection")
    func stoppedActionSurvivesAReset() {
        var tickets = DamengStatementTickets()
        let script = tickets.beginAction()
        let ticket = tickets.issue(action: script)
        let started = tickets.beginExecuting(ticket)
        let interrupts = tickets.stop()
        tickets.reset()
        let retiredStarted = tickets.beginExecuting(ticket)
        let retryStarted = tickets.beginExecuting(tickets.issue(action: script))
        #expect(started && interrupts && !retiredStarted && !retryStarted)
    }
}
