//
//  SidebarOutlineView.swift
//  TablePro
//

import AppKit

// The focus contract every sidebar list shares: take the keyboard on click, and fill a window nobody holds yet.
internal class SidebarOutlineView: NSOutlineView {
    // AppKit asks for each group row's show/hide control through `makeView`, so the list knows them without a subview walk.
    private let showHideControls = NSHashTable<NSView>.weakObjects()

    override internal func makeView(withIdentifier identifier: NSUserInterfaceItemIdentifier, owner: Any?) -> NSView? {
        let view = super.makeView(withIdentifier: identifier, owner: owner)
        if identifier == NSOutlineView.showHideButtonIdentifier, let view {
            showHideControls.add(view)
        }
        return view
    }

    // AppKit takes the control's room from a group row's cell only while the pointer is over the row, so a count at the
    // trailing edge jumped on every hover. The room stays taken; hovering only shows or hides the control.
    override internal func frameOfCell(atColumn column: Int, row: Int) -> NSRect {
        let frame = super.frameOfCell(atColumn: column, row: row)
        guard row >= 0, let rowView = rowView(atRow: row, makeIfNecessary: false),
              let control = showHideControl(in: rowView) else { return frame }
        return Self.cellFrame(frame, besideShowHideControl: convert(control.frame, from: rowView))
    }

    // AppKit adds the control after it framed the row's cells, so the first frame left no room for it.
    override internal func didAdd(_ rowView: NSTableRowView, forRow row: Int) {
        super.didAdd(rowView, forRow: row)
        guard let control = showHideControl(in: rowView) else { return }
        for column in 0..<rowView.numberOfColumns {
            guard let cell = rowView.view(atColumn: column) as? NSView else { continue }
            cell.frame = Self.cellFrame(cell.frame, besideShowHideControl: control.frame)
        }
    }

    // Never wider than AppKit's frame, as `frameOfCell(atColumn:row:)` requires; the control sits trailing, or leading
    // in a right-to-left layout.
    internal static func cellFrame(_ frame: NSRect, besideShowHideControl control: NSRect) -> NSRect {
        guard !frame.isEmpty, !control.isEmpty else { return frame }
        var result = frame
        if control.midX >= frame.midX {
            result.size.width = max(0, min(frame.maxX, control.minX) - frame.minX)
        } else {
            result.origin.x = min(max(frame.minX, control.maxX), frame.maxX)
            result.size.width = frame.maxX - result.origin.x
        }
        return result
    }

    internal func showHideControl(in rowView: NSTableRowView) -> NSView? {
        guard rowView.isGroupRowStyle else { return nil }
        return showHideControls.allObjects.first { $0.superview === rowView }
    }

    // Moves the keyboard here from the filter field. False when nothing matches, and the field keeps it.
    internal func selectFirstMatch() -> Bool {
        false
    }

    // NSTableView's own promotion on click intermittently left the filter field holding the keyboard.
    override internal func mouseDown(with event: NSEvent) {
        claimFirstResponder()
        super.mouseDown(with: event)
    }

    override internal func keyDown(with event: NSEvent) {
        guard !interpretCommandKey(event), !interpretPageKey(event) else { return }
        super.keyDown(with: event)
    }

    // NSResponder implements neither, so neither calls super.
    override internal func scrollPageUp(_ sender: Any?) {
        enclosingScrollView?.pageUp(sender)
    }

    override internal func scrollPageDown(_ sender: Any?) {
        enclosingScrollView?.pageDown(sender)
    }

    override internal func accessibilityPerformShowMenu() -> Bool {
        showContextMenuForSelectedRow() || super.accessibilityPerformShowMenu()
    }

    // NSTableView stops observing the window's first responder for the whole of its move into a window, so focus
    // taken in here leaves every row unemphasized (grey) until the window's key state next changes.
    override internal func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard let window else { return }
        DispatchQueue.main.async { [weak self, weak window] in
            guard let self, let window, self.window === window else { return }
            self.adoptFirstResponderIfVacant()
        }
    }

    private func claimFirstResponder() {
        guard let window, window.firstResponder !== self else { return }
        window.makeFirstResponder(self)
    }

    // AppKit fills a vacant window only when it is first placed on screen, before SwiftUI has built this list.
    // A hidden list never takes it: a collapsed sidebar would open tables the user cannot see.
    private func adoptFirstResponderIfVacant() {
        guard let window, window.firstResponder === window, !isHiddenOrHasHiddenAncestor else { return }
        window.makeFirstResponder(self)
    }
}
