import AppKit

// The Dock hosts this plug-in even when TablePro isn't running. Bundle.main belongs to the host.
@MainActor
final class TableProDockTile: NSObject, @preconcurrency NSDockTilePlugIn {
    private var tile: NSDockTile?
    private let app = Bundle(url: Bundle(for: TableProDockTile.self).bundleURL
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent())

    func setDockTile(_ dockTile: NSDockTile?) {
        let center = DistributedNotificationCenter.default()
        center.removeObserver(self)
        tile = dockTile
        guard dockTile != nil, let identifier = app?.bundleIdentifier else { return }

        center.addObserver(self, selector: #selector(iconChanged), name: DockIcon.didChange, object: identifier)
        // The host has its own defaults domain. Read the enclosing app's choice on login or pinning.
        let defaults = UserDefaults(suiteName: identifier)
        let saved = defaults?.string(forKey: DockIcon.preferenceKey)
        display(saved.flatMap(DockIcon.init(rawValue:)) ?? .system)
    }

    @objc private func iconChanged(_ notification: Notification) {
        // Only accept built-in choices from other processes, never an arbitrary image path.
        guard let raw = notification.userInfo?[DockIcon.preferenceKey] as? String,
              let icon = DockIcon(rawValue: raw) else { return }
        display(icon)
    }

    private func display(_ icon: DockIcon) {
        guard let tile, let app else { return }
        if let image = icon.overrideImage(in: app) {
            let view = NSImageView(image: image)
            view.frame = NSRect(origin: .zero, size: tile.size)
            view.imageScaling = .scaleProportionallyUpOrDown
            view.autoresizingMask = [.width, .height]
            tile.contentView = view
        } else {
            // Give rendering back to macOS so the default follows the system icon appearance.
            tile.contentView = nil
        }
        tile.display()
    }
}
