import AppKit

// One export at a time. Reference-typed so the running-work entry and the sheet stop the same run.
@MainActor
internal final class ExportRun {
    var service: ExportService?
    var task: Task<Void, Never>?
    var job: SheetJob?
    private(set) var isStopRequested = false
    private var question: NSAlert?

    func reset() {
        service = nil
        isStopRequested = false
    }

    // Before a service exists the task is cancelled to end the lease wait. After, only the service
    // stops: a cancelled consumer can end a row stream normally and let a format save a cut file.
    func stop() {
        isStopRequested = true
        if let question { AlertHelper.withdraw(question) }
        guard let service else {
            task?.cancel()
            return
        }
        service.cancelExport()
    }

    // A stop answers the question that is up as Cancel.
    func confirms(_ content: AlertContent, in window: NSWindow?) async -> Bool {
        guard !isStopRequested else { return false }
        let alert = AlertHelper.makeAlert(content)
        question = alert
        defer { question = nil }
        let response = await AlertHelper.response(to: alert, in: window)
        return AlertHelper.result(of: alert, kind: content.kind, response: response).answer == 0 && !isStopRequested
    }
}
