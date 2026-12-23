//
//  CompareNotice.swift
//  TablePro
//

import Foundation

// One notice over the results: a short title, and the whole message under it.
internal struct CompareNotice: Equatable {
    internal var severity: NoticeSeverity = .info
    internal let title: String
    internal var detail: String?
}

// The work an error stopped. It names the error, and the step that gets past it.
internal enum CompareFailedWork: Equatable {
    case comparison
    case script
    // Refused because a side changed after the comparison, so building it again is refused again.
    case outdatedScript
    case run

    internal init(_ activity: CompareSyncActivity) {
        switch activity {
        case .idle, .connecting, .comparing: self = .comparison
        case .buildingScript: self = .script
        case .applying: self = .run
        }
    }

    internal var title: String {
        switch self {
        case .comparison: String(localized: "Couldn't Compare the Databases")
        case .script, .outdatedScript: String(localized: "Couldn't Generate the Script")
        case .run: String(localized: "Couldn't Apply Every Change")
        }
    }

    // A run is never repeated from here: the target may have changed, so the way on is to compare again.
    internal var nextStepTitle: String {
        switch self {
        case .comparison, .script: String(localized: "Try Again")
        case .outdatedScript, .run: String(localized: "Compare")
        }
    }
}
