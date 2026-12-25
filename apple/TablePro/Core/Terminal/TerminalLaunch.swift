import AppKit
import Foundation
import TableProFFI

// What every terminal open shares: the first size, the theme, the Option key and the app's version.
@MainActor
enum TerminalLaunch {
    // Until the tab's view lays out and resizes the program to its bounds.
    static func size(fitting area: CGSize?, scale: CGFloat) -> TerminalSize {
        let metrics = TerminalMetrics(font: TerminalPreferences.font, scale: scale)
        var cols = 80
        var rows = 24
        if let area, area.width > metrics.cellWidth * 2, area.height > metrics.cellHeight * 2 {
            cols = Int((area.width - TerminalMetrics.padding * 2) / metrics.cellWidth)
            rows = Int((area.height - TerminalMetrics.padding * 2) / metrics.cellHeight)
        }
        return TerminalSize(
            cols: UInt16(clamping: max(2, cols)),
            rows: UInt16(clamping: max(2, rows)),
            cellWidthPx: metrics.cellWidthPixels,
            cellHeightPx: metrics.cellHeightPixels
        )
    }

    static func geometry(in window: NSWindow?) -> (TerminalSize, NSAppearance) {
        let size = size(fitting: window?.contentLayoutRect.size, scale: window?.backingScaleFactor ?? 2)
        return (size, window?.effectiveAppearance ?? NSApp.effectiveAppearance)
    }

    static func request(
        _ command: TerminalCommand,
        size: TerminalSize,
        appearance: NSAppearance,
        cwd: String? = nil
    ) -> TerminalRequest {
        TerminalRequest(
            command: command,
            size: size,
            scrollbackLines: TerminalPreferences.scrollbackLines,
            theme: TerminalPalette.current(for: appearance).theme,
            optionAsAlt: TerminalPreferences.optionAsAlt(),
            cwd: cwd,
            env: [],
            envRemove: [],
            appVersion: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        )
    }

    // `directory` nil starts in the home folder.
    static func openShell(
        size: TerminalSize,
        appearance: NSAppearance,
        directory: String? = nil,
        cancel: CancelToken? = nil
    ) async throws -> (TerminalSession, TerminalWake) {
        let wake = TerminalWake()
        let session = try await openTerminal(
            request: request(.loginShell, size: size, appearance: appearance, cwd: directory),
            listener: wake,
            cancel: cancel
        )
        return (session, wake)
    }
}
