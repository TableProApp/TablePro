//
//  ChatComposerView.swift
//  TablePro
//

import SwiftUI
import UniformTypeIdentifiers

struct ChatComposerView: View {
    @Binding var text: String
    let placeholder: String
    let minLines: Int
    let maxLines: Int
    @ObservedObject var mentionState: MentionPopoverState
    let onTextChange: (String, Int) -> Void
    let onSubmit: () -> Void
    let onAttach: (ContextItem) -> Void
    let acceptsImages: Bool
    let onAttachImages: ([ChatImageInput]) -> Void
    let onImageAttachmentFailed: (String) -> Void

    @State private var isFocused: Bool = false
    @State private var isCommittingMention = false
    @State private var isDropTargeted: Bool = false

    init(
        text: Binding<String>,
        placeholder: String,
        minLines: Int,
        maxLines: Int,
        mentionState: MentionPopoverState,
        onTextChange: @escaping (String, Int) -> Void,
        onSubmit: @escaping () -> Void,
        onAttach: @escaping (ContextItem) -> Void,
        acceptsImages: Bool = false,
        onAttachImages: @escaping ([ChatImageInput]) -> Void = { _ in },
        onImageAttachmentFailed: @escaping (String) -> Void = { _ in }
    ) {
        self._text = text
        self.placeholder = placeholder
        self.minLines = minLines
        self.maxLines = maxLines
        self.mentionState = mentionState
        self.onTextChange = onTextChange
        self.onSubmit = onSubmit
        self.onAttach = onAttach
        self.acceptsImages = acceptsImages
        self.onAttachImages = onAttachImages
        self.onImageAttachmentFailed = onImageAttachmentFailed
    }

    var body: some View {
        let composerCore = ChatComposerTextView(
            text: $text,
            isFocused: $isFocused,
            placeholder: placeholder,
            minLines: minLines,
            maxLines: maxLines,
            isCommittingMention: isCommittingMention,
            acceptsImages: acceptsImages,
            onTextChange: { newText, caret in
                guard !isCommittingMention else { return }
                onTextChange(newText, caret)
            },
            onSubmit: { onSubmit() },
            onCommitMention: { commitMentionIfVisible() },
            onArrow: { delta in moveMention(by: delta) },
            onTab: { commitMentionIfVisible() },
            onEscape: { dismissMention() },
            onPasteImageData: handlePastedImageData,
            onPasteImageFailed: onImageAttachmentFailed
        )
        .fixedSize(horizontal: false, vertical: true)
        .background(composerBackground)
        .popover(
            isPresented: popoverBinding,
            attachmentAnchor: .point(.topLeading),
            arrowEdge: .bottom
        ) {
            MentionSuggestionListView(
                state: mentionState,
                onSelect: { commitMention(at: $0) }
            )
        }

        return Group {
            if acceptsImages {
                composerCore
                    .onDrop(
                        of: [UTType.image, UTType.fileURL],
                        isTargeted: $isDropTargeted,
                        perform: handleDrop(providers:)
                    )
                    .overlay {
                        if isDropTargeted {
                            RoundedRectangle(cornerRadius: ChatComposerMetrics.cornerRadius, style: .continuous)
                                .strokeBorder(Color.accentColor.opacity(0.6), lineWidth: 2)
                                .allowsHitTesting(false)
                        }
                    }
            } else {
                composerCore
            }
        }
    }

    private func handleDrop(providers: [NSItemProvider]) -> Bool {
        guard acceptsImages, !providers.isEmpty else { return false }
        Task { @MainActor in
            var collected: [ChatImageInput] = []
            var failures: [String] = []
            for provider in providers {
                do {
                    collected.append(try await ChatImageConverter.convert(itemProvider: provider))
                } catch {
                    failures.append(error.localizedDescription)
                }
            }
            if !collected.isEmpty {
                onAttachImages(collected)
            }
            if let message = ChatImageDropReport.message(attached: collected.count, failures: failures) {
                onImageAttachmentFailed(message)
            }
        }
        return true
    }

    private func handlePastedImageData(_ data: Data, _ uti: String) {
        Task { @MainActor in
            do {
                let input = try await ChatImageConverter.convert(data: data, sourceUTI: uti)
                onAttachImages([input])
            } catch {
                onImageAttachmentFailed(error.localizedDescription)
            }
        }
    }

    // The system focus ring, masked to this shape, is the composer's only focus indication.
    private var composerBackground: some View {
        let shape = RoundedRectangle(cornerRadius: ChatComposerMetrics.cornerRadius, style: .continuous)
        return shape
            .fill(Color(nsColor: .textBackgroundColor))
            .overlay {
                shape.stroke(Color(nsColor: .separatorColor), lineWidth: 0.5)
                    .accessibilityHidden(true)
            }
    }

    private var popoverBinding: Binding<Bool> {
        Binding(
            get: { mentionState.isVisible && !mentionState.candidates.isEmpty },
            set: { newValue in
                if !newValue { mentionState.reset() }
            }
        )
    }

    private func commitMentionIfVisible() -> Bool {
        guard mentionState.isVisible, !mentionState.candidates.isEmpty else { return false }
        commitMention(at: mentionState.selectedIndex)
        return true
    }

    private func moveMention(by delta: Int) -> Bool {
        guard mentionState.isVisible, !mentionState.candidates.isEmpty else { return false }
        mentionState.moveSelection(by: delta)
        return true
    }

    private func dismissMention() -> Bool {
        guard mentionState.isVisible else { return false }
        mentionState.reset()
        return true
    }

    private func commitMention(at index: Int) {
        guard mentionState.candidates.indices.contains(index) else { return }
        let candidate = mentionState.candidates[index]
        let nsText = text as NSString
        let range = mentionState.anchorRange
        guard range.location >= 0, NSMaxRange(range) <= nsText.length else {
            mentionState.reset()
            return
        }
        isCommittingMention = true
        defer { isCommittingMention = false }
        let prefix = nsText.substring(to: range.location)
        let suffix = nsText.substring(from: NSMaxRange(range))
        text = prefix + suffix
        onAttach(candidate.item)
        mentionState.reset()
    }
}
