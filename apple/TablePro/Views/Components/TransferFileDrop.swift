//
//  TransferFileDrop.swift
//  TablePro
//

import AppKit
import SwiftUI
import UniformTypeIdentifiers

// What one import or restore sheet takes from a drop, decided by the same format match its Choose button uses.
internal enum TransferDropRule: Equatable {
    // One file of a format that runs statements.
    case script
    // One file of a format that reads rows into a table.
    case rows
    // Every row file dropped, folders opened one level, the rest named as left out.
    case rowFiles
    // One dump file, or a folder where the engine restores from one.
    case dump(acceptsFolder: Bool)

    internal var takesSeveral: Bool {
        self == .rowFiles
    }
}

internal enum TransferFileDrop {
    // `readsRows` answers nil for a format no plugin reads.
    internal static func resolve(
        _ urls: [URL],
        rule: TransferDropRule,
        formats: [ImportFormatOption],
        readsRows: (String) -> Bool?
    ) -> ImportBatchFiles.Resolution {
        switch rule {
        case .script:
            return first(of: importable(urls, formats: formats) { readsRows($0) == false })
        case .rows:
            return first(of: importable(urls, formats: formats) { readsRows($0) == true })
        case .rowFiles:
            return ImportBatchFiles.resolve(urls, among: formats) { readsRows($0) == true }
        case .dump(let acceptsFolder):
            var resolution = ImportBatchFiles.Resolution()
            for url in urls {
                let accepted = ImportBatchFiles.isDirectory(url) ? acceptsFolder : true
                if accepted, resolution.files.isEmpty {
                    resolution.files.append(ImportBatchFiles.File(url: url, formatId: ""))
                } else {
                    resolution.leftOut.append(url)
                }
            }
            return resolution
        }
    }

    // A folder is a choice only for a run of several files, as the single-file panels do not open folders either.
    private static func importable(
        _ urls: [URL],
        formats: [ImportFormatOption],
        accepting: (String) -> Bool
    ) -> ImportBatchFiles.Resolution {
        var resolution = ImportBatchFiles.Resolution()
        for url in urls {
            guard !ImportBatchFiles.isDirectory(url),
                  case .format(let formatId) = ImportFileFormatResolver.match(url, among: formats),
                  accepting(formatId) else {
                resolution.leftOut.append(url)
                continue
            }
            resolution.files.append(ImportBatchFiles.File(url: url, formatId: formatId))
        }
        return resolution
    }

    private static func first(of resolution: ImportBatchFiles.Resolution) -> ImportBatchFiles.Resolution {
        guard let file = resolution.files.first else { return resolution }
        let rest = resolution.files.dropFirst().map(\.url)
        return ImportBatchFiles.Resolution(files: [file], leftOut: resolution.leftOut + rest)
    }
}

extension View {
    // Every import and restore sheet takes files the same way: file URLs only, the accent ring while a drop hovers,
    // nothing while the sheet is off its form, and a drop that replaces the file is thrown away when it lands after a
    // newer pick, which bumps `choice` too. A sheet that adds files passes no `choice`, so every drop lands.
    func transferFileDrop(
        isEnabled: Bool,
        choice: Binding<Int>?,
        perform: @escaping @MainActor ([URL]) -> Void
    ) -> some View {
        modifier(TransferFileDropModifier(isEnabled: isEnabled, choice: choice, perform: perform))
    }
}

private struct TransferFileDropModifier: ViewModifier {
    let isEnabled: Bool
    let choice: Binding<Int>?
    let perform: @MainActor ([URL]) -> Void

    @State private var isTargeted = false

    func body(content: Content) -> some View {
        content
            .onDrop(of: [.fileURL], isTargeted: $isTargeted) { providers in
                accept(providers)
            }
            .overlay {
                if isTargeted, isEnabled {
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .strokeBorder(Color.accentColor, lineWidth: 2)
                        .allowsHitTesting(false)
                }
            }
    }

    private func accept(_ providers: [NSItemProvider]) -> Bool {
        let fileProviders = providers.filter { $0.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) }
        guard isEnabled, !fileProviders.isEmpty else { return false }
        choice?.wrappedValue += 1
        let taken = choice?.wrappedValue
        let choiceBinding = choice
        let perform = perform
        Task { @MainActor in
            var urls: [URL] = []
            for provider in fileProviders {
                if let url = await Self.fileURL(from: provider) {
                    urls.append(url)
                }
            }
            guard !urls.isEmpty, choiceBinding?.wrappedValue == taken else { return }
            perform(urls)
        }
        return true
    }

    private static func fileURL(from provider: NSItemProvider) async -> URL? {
        await withCheckedContinuation { continuation in
            provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier) { data, _ in
                let url = (data as? Data).flatMap { URL(dataRepresentation: $0, relativeTo: nil) }
                continuation.resume(returning: url)
            }
        }
    }
}
