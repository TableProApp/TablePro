//
//  RoutineDebugSheetTests.swift
//  TableProTests
//

import Foundation
import SwiftUI
@testable import TablePro
import TableProTestSupport
import Testing

// The window's own SwiftUI sheet, awaited from a task: every way it goes away answers it once.
@MainActor
struct RoutineDebugSheetTests {
    private static func present(on coordinator: MainContentCoordinator, setup: RoutineDebugSetup) -> Task<Int?, Never> {
        Task {
            await RoutineDebugSheet.present(on: coordinator, setup: setup) { (_: @escaping @MainActor (Int?) -> Void) in
                Text(verbatim: "Sheet")
            }
        }
    }

    private static func shownSheet(_ coordinator: MainContentCoordinator) -> AwaitedSheet? {
        if case .awaited(let sheet) = coordinator.activeSheet { return sheet }
        return nil
    }

    @Test("The sheet is the coordinator's own, and its answer takes it down")
    func answerClosesTheSheet() async throws {
        let fixture = CoordinatorFixture()
        let setup = RoutineDebugSetup()
        let answer = Task {
            await RoutineDebugSheet.present(on: fixture.coordinator, setup: setup) { (finish: @escaping @MainActor (Int?) -> Void) in
                Button("Answer") { finish(7) }
            }
        }
        try await waitUntil { Self.shownSheet(fixture.coordinator) != nil }
        #expect(setup.dismissPresentation != nil)

        setup.dismissPresentation?()

        #expect(await answer.value == nil)
        #expect(fixture.coordinator.activeSheet == nil)
    }

    @Test("A sheet that goes away another way, or its window, answers as Cancel")
    func dismissalAnswersTheSheet() async throws {
        let fixture = CoordinatorFixture()
        let setup = RoutineDebugSetup()
        let answer = Self.present(on: fixture.coordinator, setup: setup)
        try await waitUntil { Self.shownSheet(fixture.coordinator) != nil }

        Self.shownSheet(fixture.coordinator)?.dismissed()

        #expect(await answer.value == nil)
        #expect(setup.dismissPresentation == nil)
        #expect(fixture.coordinator.activeSheet == nil)
    }

    @Test("A cancelled setup answers once; a later dismissal resumes nothing")
    func cancelThenDismiss() async throws {
        let fixture = CoordinatorFixture()
        let setup = RoutineDebugSetup()
        let answer = Self.present(on: fixture.coordinator, setup: setup)
        try await waitUntil { Self.shownSheet(fixture.coordinator) != nil }
        let sheet = Self.shownSheet(fixture.coordinator)

        setup.cancel()
        #expect(await answer.value == nil)
        sheet?.dismissed()
    }

    @Test("No sheet opens over another")
    func refusesWhileASheetIsUp() async {
        let fixture = CoordinatorFixture()
        fixture.coordinator.activeSheet = .rewind

        let answer = await RoutineDebugSheet.present(on: fixture.coordinator, setup: RoutineDebugSetup()) {
            (_: @escaping @MainActor (Int?) -> Void) in Text(verbatim: "Sheet")
        }

        #expect(answer == nil)
    }
}
