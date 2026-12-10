//
//  RoutineDebugSheet.swift
//  TablePro
//

import SwiftUI

// A sheet the coordinator awaits from a task: the window's own SwiftUI sheet, answered once through a continuation.
@MainActor
final class AwaitedSheet: Identifiable {
    let id = UUID()
    let content: AnyView
    private var finish: (() -> Void)?

    init(content: AnyView, onDismiss: @escaping () -> Void) {
        self.content = content
        finish = onDismiss
    }

    // Closing the sheet any other way, or the window under it, answers it as Cancel would.
    func dismissed() {
        let pending = finish
        finish = nil
        pending?()
    }
}

@MainActor
internal enum RoutineDebugSheet {
    // A cancelled `setup` answers the sheet as dismissed, the way Cancel would.
    static func present<Value: Sendable, Content: View>(
        on coordinator: MainContentCoordinator,
        setup: RoutineDebugSetup,
        @ViewBuilder content: (@escaping @MainActor (Value?) -> Void) -> Content
    ) async -> Value? {
        guard !setup.isCancelled, coordinator.activeSheet == nil else { return nil }
        let answer = Answer<Value>()
        let sheet = AwaitedSheet(content: AnyView(content { answer.give($0) })) { answer.give(nil) }
        answer.onAnswer = { [weak coordinator] in
            if case .awaited(let shown) = coordinator?.activeSheet, shown === sheet {
                coordinator?.activeSheet = nil
            }
            sheet.dismissed()
        }
        setup.dismissPresentation = { answer.give(nil) }
        let value = await withCheckedContinuation { continuation in
            answer.continuation = continuation
            coordinator.activeSheet = .awaited(sheet)
        }
        setup.dismissPresentation = nil
        return value
    }

    @MainActor
    private final class Answer<Value: Sendable> {
        var continuation: CheckedContinuation<Value?, Never>?
        var onAnswer: (() -> Void)?

        func give(_ value: Value?) {
            guard let continuation else { return }
            self.continuation = nil
            let close = onAnswer
            onAnswer = nil
            close?()
            continuation.resume(returning: value)
        }
    }
}
