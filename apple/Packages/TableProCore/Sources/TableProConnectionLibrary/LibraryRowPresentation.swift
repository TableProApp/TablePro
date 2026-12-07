import Foundation

// One library row's words, the same on every platform: the views draw them, the platform supplies names it owns, such
// as the engine's display name and the environment's.
public struct LibraryRowPresentation: Equatable, Sendable {
    public static let visibleTagLimit = 2

    public let title: String
    public let engineName: String
    public let place: String
    public let environmentName: String?
    public let groupName: String?
    public let tagNames: [String]
    public let status: ConnectionDisplayStatus
    public let notes: [String]

    public init(
        title: String,
        engineName: String,
        place: String,
        environmentName: String? = nil,
        groupName: String? = nil,
        tagNames: [String] = [],
        status: ConnectionDisplayStatus = .notConnected,
        notes: [String] = []
    ) {
        self.title = title
        self.engineName = engineName
        self.place = place
        self.environmentName = environmentName.flatMap { $0.isEmpty ? nil : $0 }
        self.groupName = groupName.flatMap { $0.isEmpty ? nil : $0 }
        self.tagNames = tagNames.filter { !$0.isEmpty }
        self.status = status
        self.notes = notes.filter { !$0.isEmpty }
    }

    // The engine always shows, since a custom icon can stand in for the engine's tile.
    public var detailLine: String {
        place.isEmpty ? engineName : String(format: String(localized: "%1$@, %2$@"), engineName, place)
    }

    public var visibleTagNames: [String] {
        Array(tagNames.prefix(Self.visibleTagLimit))
    }

    public var hiddenTagCount: Int {
        max(0, tagNames.count - Self.visibleTagLimit)
    }

    // Plain secondary text: a tag's color stays in the tag editor.
    public var labelsText: String {
        var names = (groupName.map { [$0] } ?? []) + visibleTagNames
        if hiddenTagCount > 0 {
            names.append(String(format: String(localized: "+%lld"), Int64(hiddenTagCount)))
        }
        return names.joined(separator: ", ")
    }

    // A live session reads as text; a session on its way or gone carries the status symbol instead.
    public var statusText: String? {
        let presentation = ConnectionStatusPresentation(status)
        if let title = presentation.title { return title }
        return status == .connected ? String(localized: "Connected") : nil
    }

    // The tile is hidden from VoiceOver, so the label names the engine a custom icon may replace.
    public var accessibilityLabel: String {
        [title, engineName, environmentName].compactMap { $0 }.joined(separator: ", ")
    }

    public var accessibilityValue: String {
        let presentation = ConnectionStatusPresentation(status)
        var parts: [String] = []
        if status != .notConnected {
            parts.append(presentation.help ?? presentation.accessibilityStatus)
        }
        parts.append(place)
        if let groupName { parts.append(groupName) }
        parts.append(contentsOf: tagNames)
        parts.append(contentsOf: notes)
        return parts.filter { !$0.isEmpty }.joined(separator: ", ")
    }
}
