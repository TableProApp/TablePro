import Foundation
import TableProModels

@MainActor
@Observable
final class StreamingResultBuffer {
    private(set) var columns: [ColumnInfo] = []
    // The one copy of the rows: a list derives each row's display text when it draws it.
    private(set) var window: RowWindow
    private(set) var rowsAffected: Int?
    private(set) var statusMessage: String?
    private(set) var truncation: TruncationReason?

    @ObservationIgnored private var pendingRows: [Row] = []
    // Set from `beginReplacing` until the first new rows take the place of the old ones.
    @ObservationIgnored private var isReplacing = false
    @ObservationIgnored private var pendingColumns: [ColumnInfo] = []
    @ObservationIgnored private var flushTask: Task<Void, Never>?

    private static let flushBatchSize = 200
    private static let flushInterval: Duration = .milliseconds(50)

    init(capacity: Int) {
        self.window = RowWindow(capacity: capacity)
    }

    var count: Int { window.count }
    var isEmpty: Bool { window.isEmpty }

    func apply(_ element: StreamElement) {
        switch element {
        case .columns(let cols):
            if isReplacing { pendingColumns = cols } else { columns = cols }
        case .row(let row):
            pendingRows.append(row)
            scheduleFlush()
        case .rowsAffected(let count):
            flush()
            rowsAffected = count
        case .statusMessage(let message):
            flush()
            statusMessage = message
        case .truncated(let reason):
            flush()
            truncation = reason
        }
    }

    func markTruncated(_ reason: TruncationReason) {
        truncation = reason
    }

    func flush() {
        flushTask?.cancel()
        flushTask = nil
        guard !pendingRows.isEmpty else { return }
        finishReplacing()
        window.append(contentsOf: pendingRows)
        pendingRows.removeAll(keepingCapacity: true)
    }

    func cancelFlush() {
        flushTask?.cancel()
        flushTask = nil
    }

    func shrink(to maxCount: Int) {
        window.shrink(to: maxCount)
    }

    func reset() {
        forgetRun()
        columns = []
        window.clear()
    }

    // Reads the same rows again: the ones on screen stay until the first new ones arrive.
    func beginReplacing() {
        forgetRun()
        isReplacing = true
    }

    // A read that ended without a row leaves none on screen.
    func finishReplacing() {
        guard isReplacing else { return }
        isReplacing = false
        columns = pendingColumns
        window.clear()
    }

    private func forgetRun() {
        flushTask?.cancel()
        flushTask = nil
        rowsAffected = nil
        statusMessage = nil
        truncation = nil
        pendingRows.removeAll(keepingCapacity: true)
        isReplacing = false
        pendingColumns = []
    }

    private func scheduleFlush() {
        if pendingRows.count >= Self.flushBatchSize {
            flush()
            return
        }
        if flushTask == nil {
            flushTask = Task { [weak self] in
                try? await Task.sleep(for: Self.flushInterval)
                guard !Task.isCancelled else { return }
                self?.flush()
            }
        }
    }
}
