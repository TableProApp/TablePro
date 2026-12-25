//
//  OutlineExpansionCommandResponding.swift
//  TablePro
//

import AppKit

// View > Expand All and Collapse All, answered by the focused tree: a query plan, or a JSON or PHP value. Elsewhere they dim.
@MainActor
@objc protocol OutlineExpansionCommandResponding {
    func expandAllRows(_ sender: Any?)
    func collapseAllRows(_ sender: Any?)
}
