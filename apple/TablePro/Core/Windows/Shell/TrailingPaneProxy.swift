//
//  TrailingPaneProxy.swift
//  TablePro
//
//  Protocol for coordinator → split view controller trailing-pane control.
//

import Foundation

@MainActor
internal protocol TrailingPaneProxy: AnyObject {
    var isInspectorVisible: Bool { get }
    var isAssistantVisible: Bool { get }
    func showInspector()
    func showAssistant()
    func hideTrailingPane()
    func toggleInspector()
    func toggleAssistant()

    func revealInspectorForSelection()
}
