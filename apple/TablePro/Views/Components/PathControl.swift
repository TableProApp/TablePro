//
//  PathControl.swift
//  TablePro
//

import AppKit
import SwiftUI

// AppKit's path control, which HIG Path controls puts in a window body: the file's place as volume and folders, a
// file dropped on it to change it, and a click on a folder to show it in Finder.
struct PathControl: NSViewRepresentable {
    // What a drop may bring in place of the path shown.
    enum Accepted {
        case files
        case folders
        case filesAndFolders

        func takes(isDirectory: Bool) -> Bool {
            switch self {
            case .files: return !isDirectory
            case .folders: return isDirectory
            case .filesAndFolders: return true
            }
        }
    }

    let path: String
    let accessibilityLabel: String
    var accepts = Accepted.files
    let onDrop: (String) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(accepts: accepts, onDrop: onDrop)
    }

    func makeNSView(context: Context) -> NSPathControl {
        let control = NSPathControl()
        control.pathStyle = .standard
        control.isEditable = true
        control.allowedTypes = nil
        control.focusRingType = .none
        control.target = context.coordinator
        control.action = #selector(Coordinator.clicked(_:))
        control.delegate = context.coordinator
        control.setAccessibilityLabel(accessibilityLabel)
        control.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        control.setContentHuggingPriority(.defaultLow, for: .horizontal)
        return control
    }

    func updateNSView(_ control: NSPathControl, context: Context) {
        context.coordinator.accepts = accepts
        context.coordinator.onDrop = onDrop
        let url = Self.url(for: path)
        guard control.url != url else { return }
        control.url = url
    }

    // Only a path on this Mac has a place to show; a URL or an in-memory name stays in the field.
    static func url(for path: String) -> URL? {
        let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let expanded = (trimmed as NSString).expandingTildeInPath
        guard expanded.hasPrefix("/") else { return nil }
        return URL(fileURLWithPath: expanded)
    }

    @MainActor
    final class Coordinator: NSObject, NSPathControlDelegate {
        var accepts: Accepted
        var onDrop: (String) -> Void

        init(accepts: Accepted, onDrop: @escaping (String) -> Void) {
            self.accepts = accepts
            self.onDrop = onDrop
        }

        @objc func clicked(_ sender: NSPathControl) {
            guard let item = sender.clickedPathItem?.url else { return }
            RecoveryActionPerformer.reveal(item)
        }

        func pathControl(_ pathControl: NSPathControl, validateDrop info: any NSDraggingInfo) -> NSDragOperation {
            dropped(info) == nil ? [] : .copy
        }

        func pathControl(_ pathControl: NSPathControl, acceptDrop info: any NSDraggingInfo) -> Bool {
            guard let url = dropped(info) else { return false }
            onDrop(url.path(percentEncoded: false))
            return true
        }

        private func dropped(_ info: any NSDraggingInfo) -> URL? {
            let options: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
            let urls = info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: options) as? [URL]
            guard let url = urls?.first, accepts.takes(isDirectory: url.hasDirectoryPath) else { return nil }
            return url
        }
    }
}
