//
//  ObjectCopyPlanner+SkipReasons.swift
//  TablePro
//

import Foundation

// The reasons a plan gives for an object it leaves out.
extension ObjectCopyPlanner {
    // Read from inside the scoped-driver closures, which run off the main actor.
    nonisolated static let missingInSource = String(localized: "Not found in the source.")
    nonisolated static let unreadable = String(localized: "Its structure could not be read.")
    nonisolated static let targetUnreadable = String(
        localized: "The target has it, but its structure could not be read."
    )
    nonisolated static let alreadyThere = String(localized: "Already in the target.")
    nonisolated static let sharedTarget = String(
        localized: "A table from another source schema lands on the same target table."
    )
    nonisolated static let ambiguousInTarget = String(
        localized: "The target or the source has more than one object whose name differs from this one only in case or Unicode form."
    )
    nonisolated static let foldUnverified = String(
        localized: "The target has an object whose name differs from this one only in case, and the source's catalog could not be read to tell whether it is this one."
    )
    nonisolated static let creationSettingsUnreadable = String(
        localized: "The settings it was created with could not be read, so it gets the target's own."
    )
    nonisolated internal static let noDefinition = String(
        localized: "The source reports no definition for it."
    )
    nonisolated static let structureOnlyObject = String(
        localized: "Views, routines and triggers hold no rows, so a data-only copy leaves them out."
    )
    nonisolated static let noTargetDriver = String(
        localized: "The target driver cannot generate statements."
    )
    nonisolated static let noSourceDriver = String(localized: "The source driver cannot be read.")
}
