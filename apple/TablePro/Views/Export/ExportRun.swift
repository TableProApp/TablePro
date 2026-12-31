import Foundation

// One export at a time. Reference-typed so the running-work entry and the sheet stop the same run.
@MainActor
internal final class ExportRun {
    var service: ExportService?
    var task: Task<Void, Never>?
    var job: SheetJob?
    private(set) var isStopRequested = false

    func reset() {
        service = nil
        isStopRequested = false
    }

    // Before a service exists the task is cancelled to end the lease wait. After, only the service
    // stops: a cancelled consumer can end a row stream normally and let a format save a cut file.
    func stop() {
        isStopRequested = true
        guard let service else {
            task?.cancel()
            return
        }
        service.cancelExport()
    }
}
