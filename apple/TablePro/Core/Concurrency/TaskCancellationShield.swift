//
//  TaskCancellationShield.swift
//  TablePro
//

import Foundation

// `Task.cancel()` reaches a driver's cancellation handler before the statement is sent, and an unstructured task is the
// boundary it stops at. The library's own `withTaskCancellationShield` needs macOS 27. One short statement per shield: a
// loop in here could not be stopped.
internal enum TaskCancellationShield {
    internal static func run<T: Sendable>(_ work: @escaping @Sendable () async throws -> T) async throws -> T {
        try await Task { try await work() }.value
    }
}
