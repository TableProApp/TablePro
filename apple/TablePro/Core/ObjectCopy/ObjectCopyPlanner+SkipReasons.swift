//
//  ObjectCopyPlanner+SkipReasons.swift
//  TablePro
//

import Foundation

// The reasons a plan gives for an object it leaves out, or copies in part.
extension ObjectCopyPlanner {
    nonisolated static let partlyShownSource = String(
        localized: "The source's login may not see all of this table, so the copy can lack columns, defaults, checks, keys or indexes."
    )
    // Read from inside the scoped-driver closures, which run off the main actor.
    nonisolated static let missingInSource = String(localized: "Not found in the source.")
    nonisolated static let unreadable = String(localized: "Its structure could not be read.")
    nonisolated static let targetUnreadable = String(
        localized: "The target has it, but its structure could not be read."
    )
    nonisolated static let alreadyThere = String(localized: "Already in the target.")
    nonisolated static let targetUnlisted = String(
        localized: "The target's list of these objects could not be read, so it is unclear whether the target already has it."
    )
    nonisolated static let sharedDefinitionTarget = String(
        localized: "Another selected object lands on the same target object."
    )
    nonisolated static let onRefusedView = String(
        localized: "Its view is left out, as another selected object lands on the same target object."
    )
    nonisolated static let sharedTarget = String(
        localized: "Another selected table lands on the same target table."
    )
    nonisolated static let ambiguousInTarget = String(
        localized: "An object whose name differs from this one only in case or Unicode form makes it unclear which target object this is."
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
