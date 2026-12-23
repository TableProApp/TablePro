//
//  ChatComposerView.swift
//  TablePro
//

import SwiftUI
import UniformTypeIdentifiers

struct ChatComposerView: View {
    @Binding var text: String
    let placeholder: String
    let maxLines: Int
    let focusRequest: Int
    let mentionCandidates: (String) -> [MentionCandidate]
    let onSubmit: () -> Void
    var onCancel: () -> Void = {}
    let onAttach: (ContextItem) -> Void
    var acceptsImages = false
    var onAttachImages: ([ChatImageInput]) -> Void = { _ in }
    var onImageAttachmentFailed: (String) -> Void = { _ in }

    var body: some View {
        let field = ChatComposerField(
            text: $text,
            placeholder: placeholder,
            maxLines: maxLines,
            acceptsImages: acceptsImages,
            focusRequest: focusRequest,
            mentionCandidates: mentionCandidates,
            onSubmit: onSubmit,
            onCancel: onCancel,
            onAttach: onAttach,
            onPasteImageData: handlePastedImageData,
            onPasteImageFailed: onImageAttachmentFailed
        )
        .fixedSize(horizontal: false, vertical: true)

        if acceptsImages {
            field.onDrop(of: [UTType.image, UTType.fileURL], isTargeted: nil, perform: handleDrop(providers:))
        } else {
            field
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
}
