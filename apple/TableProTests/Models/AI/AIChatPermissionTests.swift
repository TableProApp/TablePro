//
//  AIChatPermissionTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct AIChatPermissionTests {
    @Test("Each level is named for what it allows, and none is called Edit")
    func levelNames() {
        #expect(AIChatMode.ask.displayName == "Schema Only")
        #expect(AIChatMode.edit.displayName == "Read & Write")
        #expect(AIChatMode.agent.displayName == "Full Access")
        #expect(!AIChatMode.allCases.map(\.displayName).contains("Edit"))
    }

    @Test("The stored values keep the names earlier builds wrote")
    func storedValuesUnchanged() {
        #expect(AIChatMode.allCases.map(\.rawValue) == ["ask", "edit", "agent"])
    }

    @Test("Only Schema Only runs no queries")
    func runsQueries() {
        #expect(!AIChatMode.ask.runsQueries)
        #expect(AIChatMode.edit.runsQueries)
        #expect(AIChatMode.agent.runsQueries)
    }

    @Test("Each level keeps the tools it had before the rename")
    @MainActor
    func toolsPerLevelUnchanged() {
        let registry = ChatToolRegistry()
        for tool in ChatToolBootstrap.makeTools() {
            registry.registerBuiltIn(tool)
        }
        let names = { (mode: AIChatMode) in Set(registry.allTools(for: mode).map(\.name)) }

        #expect(!names(.ask).contains("execute_query"))
        #expect(names(.edit).contains("execute_query"))
        #expect(!names(.edit).contains("confirm_destructive_operation"))
        #expect(names(.agent).contains("confirm_destructive_operation"))
    }

    @Test("A reopened conversation never runs above the level chosen now")
    func reopenedNeverWidens() {
        #expect(AIChatMode.reopened(stored: .agent, current: .ask) == .ask)
        #expect(AIChatMode.reopened(stored: .agent, current: .edit) == .edit)
        #expect(AIChatMode.reopened(stored: .ask, current: .agent) == .ask)
        #expect(AIChatMode.reopened(stored: .edit, current: .agent) == .edit)
        #expect(AIChatMode.reopened(stored: nil, current: .edit) == .edit)
    }

    @Test("Read-Only Safe Mode is named under every level that runs queries")
    func safeModeCapNote() {
        #expect(AIChatMode.ask.safeModeCap(.readOnly) == nil)
        #expect(AIChatMode.edit.safeModeCap(.readOnly) != nil)
        #expect(AIChatMode.agent.safeModeCap(.readOnly) != nil)
        for level in SafeModeLevel.allCases where !level.blocksAllWrites {
            #expect(AIChatMode.edit.safeModeCap(level) == nil, "\(level)")
        }
    }

    @Test("A conversation keeps its level on disk, and one written before levels decodes with none")
    func conversationCarriesItsLevel() throws {
        var conversation = AIConversation(title: "Orders")
        conversation.permission = .edit
        let data = try JSONEncoder().encode(conversation)
        #expect(try JSONDecoder().decode(AIConversation.self, from: data).permission == .edit)

        let legacy = #"{"id":"\#(UUID().uuidString)","title":"Old","messages":[],"createdAt":0,"updatedAt":0}"#
        #expect(try JSONDecoder().decode(AIConversation.self, from: Data(legacy.utf8)).permission == nil)

        let newer = #"{"id":"\#(UUID().uuidString)","title":"New","messages":[],"createdAt":0,"updatedAt":0,"permission":"admin"}"#
        let decoded = try JSONDecoder().decode(AIConversation.self, from: Data(newer.utf8))
        #expect(decoded.title == "New")
        #expect(decoded.permission == nil)
    }
}

extension GlobalStateSuites {
    @Suite(.appSettings {
        $0.ai.enabled = true
        $0.ai.chatMode = .edit
    })
    @MainActor
    struct AIChatConversationPermissionTests {
        @Test("A new conversation starts at the level chosen last")
        func newConversationStartsAtChosenLevel() {
            let viewModel = AIChatViewModel()

            #expect(viewModel.permission == .edit)

            viewModel.setPermission(.agent)
            #expect(viewModel.permission == .agent)
            #expect(AppSettingsManager.shared.ai.chatMode == .agent)

            viewModel.startNewConversation()
            #expect(viewModel.permission == .agent)
            viewModel.setPermission(.edit)
        }

        // A turn keeps the level it started at, so a reply left running would act above the level now shown.
        @Test("Stepping down while a reply runs ends the reply")
        func steppingDownEndsTheRunningReply() {
            let viewModel = AIChatViewModel()
            viewModel.setPermission(.agent)
            defer { viewModel.setPermission(.edit) }
            let reply = Task<Void, Never> { try? await Task.sleep(for: .seconds(60)) }
            viewModel.streamingTask = reply
            viewModel.streamingState = .streaming(assistantID: UUID())

            viewModel.setPermission(.ask)

            #expect(viewModel.permission == .ask)
            #expect(reply.isCancelled)
            #expect(Self.isIdle(viewModel))
        }

        @Test("Stepping up while a reply runs leaves the reply alone")
        func steppingUpKeepsTheRunningReply() {
            let viewModel = AIChatViewModel()
            viewModel.setPermission(.ask)
            defer { viewModel.setPermission(.edit) }
            let reply = Task<Void, Never> { try? await Task.sleep(for: .seconds(60)) }
            viewModel.streamingTask = reply
            viewModel.streamingState = .streaming(assistantID: UUID())

            viewModel.setPermission(.edit)

            #expect(!reply.isCancelled)
            #expect(!Self.isIdle(viewModel))
            reply.cancel()
            viewModel.streamingTask = nil
            viewModel.streamingState = .idle
        }

        @Test("A conversation picked from history is capped at the level chosen now")
        func historyPickIsCapped() {
            let viewModel = AIChatViewModel()
            viewModel.setPermission(.agent)
            AppSettingsManager.shared.ai.chatMode = .edit
            defer { viewModel.setPermission(.edit) }

            viewModel.capPermissionForReopen()

            #expect(viewModel.permission == .edit)
        }

        private static func isIdle(_ viewModel: AIChatViewModel) -> Bool {
            if case .idle = viewModel.streamingState { return true }
            return false
        }

        @Test("Changing one conversation's level leaves another open conversation alone")
        func levelIsPerConversation() {
            let first = AIChatViewModel()
            let second = AIChatViewModel()

            first.setPermission(.ask)

            #expect(first.permission == .ask)
            #expect(second.permission == .edit)
            first.setPermission(.edit)
        }
    }
}
