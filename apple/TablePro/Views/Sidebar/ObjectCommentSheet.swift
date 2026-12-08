//
//  ObjectCommentSheet.swift
//  TablePro
//

import os
import SwiftUI

// An explicit Done, not a field that commits on blur; the comment then waits for the window's Save (SC-8).
struct ObjectCommentSheet: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    private static let logger = Logger(subsystem: "com.TablePro", category: "ObjectCommentSheet")

    private enum Phase: Equatable {
        case loading
        case editing
        case loadFailed(String)
    }

    @Environment(\.dismiss) private var dismiss

    let target: DatabaseObjectTarget
    let connection: DatabaseConnection
    var stagedComment: String?? = .none
    let onStage: (ObjectCommentDraft) -> Void

    @State private var draft = ObjectCommentDraft(original: nil)
    @State private var phase: Phase = .loading
    @FocusState private var isEditorFocused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            Divider()
            content
                .padding(20)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            Divider()
            buttonBar
        }
        .frame(width: 480, height: 320)
        .task { await load() }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("Edit Comment")
                .font(.headline)
            Text(target.qualifiedName)
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 14)
    }

    @ViewBuilder
    private var content: some View {
        switch phase {
        case .loading:
            ProgressView()
                .controlSize(.small)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .loadFailed(let message):
            UnavailableStateView {
                Label("Comment Unavailable", systemImage: "exclamationmark.triangle")
            } description: {
                Text(message)
            } actions: {
                Button("Try Again") {
                    Task { await load() }
                }
            }
        case .editing:
            editor
        }
    }

    private var editor: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextEditor(text: $draft.text)
                .font(themeEngine.valueFontSwiftUI)
                .focused($isEditorFocused)
                .overlay(
                    RoundedRectangle(cornerRadius: 4)
                        .stroke(Color(nsColor: .separatorColor))
                )
                .accessibilityLabel(String(localized: "Comment"))
                .accessibilityIdentifier("object-comment-editor")
            Text("Leave the comment empty to remove it. The change is written when you save.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private var buttonBar: some View {
        HStack {
            Spacer()
            Button(String(localized: "Cancel")) {
                dismiss()
            }
            .keyboardShortcut(.cancelAction)
            Button(draft.removesComment ? String(localized: "Remove Comment") : String(localized: "Done")) {
                onStage(draft)
                dismiss()
            }
            .keyboardShortcut(.defaultAction)
            .disabled(phase != .editing || !draft.hasChanges)
            .accessibilityIdentifier("object-comment-save")
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 14)
    }

    private func load() async {
        phase = .loading
        do {
            let comment = try await ObjectCommentEditing.currentComment(of: target)
            draft = ObjectCommentDraft(original: comment, staged: stagedComment)
            phase = .editing
            isEditorFocused = true
        } catch {
            Self.logger.error("Failed to read comment: \(error.publicLogShape, privacy: .public)")
            phase = .loadFailed(error.localizedDescription)
        }
    }
}
