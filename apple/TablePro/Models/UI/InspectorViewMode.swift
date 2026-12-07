//
//  InspectorViewMode.swift
//  TablePro
//

import Foundation

// Two views of one row, so one exclusive choice: the switcher on top of the inspector draws it.
internal enum InspectorViewMode: String, CaseIterable, Hashable {
    case fields
    case json

    internal var localizedTitle: String {
        switch self {
        case .fields: String(localized: "Fields")
        case .json: String(localized: "JSON")
        }
    }
}
