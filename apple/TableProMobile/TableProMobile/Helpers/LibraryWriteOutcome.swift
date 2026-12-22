import Foundation

nonisolated enum LibraryWriteOutcome: Equatable, Sendable {
    case applied
    case unchanged
    case missing
    case refused
    case invalidPlacement
    // A file or switch edit for a file the connection no longer opens, which the core refuses the same way.
    case fileMoved
    // The library refused the write or the disk did, so the record stays as it was.
    case notWritten

    var isSaved: Bool {
        self == .applied || self == .unchanged
    }
}

nonisolated enum LibraryItemKind: Equatable, Sendable {
    case connection
    case group
    case tag
}

nonisolated enum LibraryWriteFailure: Equatable, Sendable {
    case removed(LibraryItemKind)
    case libraryUnavailable(LibraryItemKind)
    case invalidPlacement
    case fileMoved
    case notWritten(LibraryItemKind)

    init?(_ outcome: LibraryWriteOutcome, kind: LibraryItemKind) {
        switch outcome {
        case .applied, .unchanged:
            return nil
        case .missing:
            self = .removed(kind)
        case .refused:
            self = .libraryUnavailable(kind)
        case .invalidPlacement:
            self = .invalidPlacement
        case .fileMoved:
            self = .fileMoved
        case .notWritten:
            self = .notWritten(kind)
        }
    }

    var closesForm: Bool {
        guard case .removed = self else { return false }
        return true
    }

    var title: String {
        switch self {
        case .removed(.connection):
            String(localized: "Connection Deleted")
        case .removed(.group):
            String(localized: "Group Deleted")
        case .removed(.tag):
            String(localized: "Tag Deleted")
        case .libraryUnavailable(.connection), .notWritten(.connection), .fileMoved:
            String(localized: "Connection Not Saved")
        case .libraryUnavailable(.group), .notWritten(.group), .invalidPlacement:
            String(localized: "Group Not Saved")
        case .libraryUnavailable(.tag), .notWritten(.tag):
            String(localized: "Tag Not Saved")
        }
    }

    var message: String {
        switch self {
        case .removed(.connection):
            String(localized: "This connection no longer exists. It may have been removed from another device.")
        case .removed(.group):
            String(localized: "This group no longer exists. It may have been removed from another device.")
        case .removed(.tag):
            String(localized: "This tag no longer exists. It may have been removed from another device.")
        case .libraryUnavailable:
            String(localized: "Your connections could not be loaded, so this change was not saved.")
        case .notWritten:
            String(localized: "Your connections could not be saved, so this change was not made. Try again.")
        case .invalidPlacement:
            String(localized: "This group can't go inside the parent you chose. It may have changed on another device.")
        case .fileMoved:
            String(localized: "This connection no longer opens that file, so nothing was changed.")
        }
    }
}
