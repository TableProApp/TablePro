import AppKit
@testable import TablePro
import Testing

@MainActor
struct DesignSystemAppKitHelperTests {
    @Test("A capsule glass bezel takes the asked size on macOS 26, the fallback bezel before")
    func capsuleGlassBezel() {
        let button = NSButton()
        button.controlSize = .regular
        button.applyGlassBezel(.capsule, glassControlSize: .large, fallback: .toolbar)
        if #available(macOS 26.0, *) {
            #expect(button.bezelStyle == .glass)
            #expect(button.borderShape == .capsule)
            #expect(button.controlSize == .large)
        } else {
            #expect(button.bezelStyle == .toolbar)
            #expect(button.controlSize == .regular)
        }
    }

    @Test("A circle glass bezel without a size keeps the size the button had")
    func circleGlassBezelKeepsSize() {
        let button = NSButton()
        button.controlSize = .small
        button.applyGlassBezel(.circle, fallback: .circular)
        #expect(button.controlSize == .small)
        if #available(macOS 26.0, *) {
            #expect(button.bezelStyle == .glass)
            #expect(button.borderShape == .circle)
        } else {
            #expect(button.bezelStyle == .circular)
        }
    }

    @Test("A toolbar item turns prominent on macOS 26")
    func prominentToolbarItem() {
        let item = NSToolbarItem(itemIdentifier: NSToolbarItem.Identifier("design-system-test"))
        item.applyProminentStyle()
        if #available(macOS 26.0, *) {
            #expect(item.style == .prominent)
        }
    }

    @Test("A segmented control takes the tabs role only on macOS 27")
    func tabsRole() {
        let control = NSSegmentedControl()
        let adopted = control.adoptTabsRole()
        #if SDK_MACOS_27
        if #available(macOS 27.0, *) {
            #expect(adopted)
            #expect(control.role == .tabs)
            #expect(control.selectedSegmentBezelColor == nil)
            return
        }
        #endif
        #expect(adopted == false)
        if #available(macOS 26.0, *) {
            #expect(control.selectedSegmentBezelColor == .unemphasizedSelectedContentBackgroundColor)
        }
    }

    @Test("A toolbar segmented control keeps the system bezel color")
    func toolbarTabsRoleKeepsBezelColor() {
        let control = NSSegmentedControl()
        let adopted = control.adoptTabsRole(inToolbar: true)
        #if SDK_MACOS_27
        if #available(macOS 27.0, *) {
            #expect(adopted)
            #expect(control.role == .tabs)
            #expect(control.selectedSegmentBezelColor == nil)
            return
        }
        #endif
        #expect(adopted == false)
        #expect(control.selectedSegmentBezelColor == nil)
    }

    @Test("The sidebar search field is large on macOS 26 and regular before")
    func sidebarSearchFieldSize() {
        if #available(macOS 26.0, *) {
            #expect(NSControl.ControlSize.sidebarSearchField == .large)
        } else {
            #expect(NSControl.ControlSize.sidebarSearchField == .regular)
        }
    }
}
