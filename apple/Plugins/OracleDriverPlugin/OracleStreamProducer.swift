//
//  OracleStreamProducer.swift
//  OracleDriverPlugin
//

import Foundation
import os

// The task that feeds a bounded read's stream, so the read can wait for it to end: its last step reads back the
// schema the statement's code may have moved, and the read must not return before that.
nonisolated final class OracleStreamProducer: Sendable {
    private let task = OSAllocatedUnfairLock<Task<Void, Never>?>(initialState: nil)

    func hold(_ producer: Task<Void, Never>) {
        task.withLock { $0 = producer }
    }

    func finished() async {
        await task.withLock { $0 }?.value
    }
}
