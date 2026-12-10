//
//  EditorTabTrack.swift
//  TablePro
//

import AppKit

// The track the tabs sit in: a system fill in a capsule, so the glass selection is raised inside it, as in the system
// window tab bar, Xcode's editor bar and the segmented control's tabs role. Over white content in light mode the glass
// alone has nothing to show against. It is the one shape the strip places; no stroke, no shadow.
@MainActor
internal final class EditorTabTrack: NSView {
    // The system window tab bar's track on macOS 27 samples as this fill over white (#ececec against #ebebeb).
    internal static var fill: NSColor {
        if #available(macOS 14.0, *) { return .secondarySystemFill }
        return .quaternaryLabelColor
    }

    override internal init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.cornerCurve = .continuous
    }

    @available(*, unavailable)
    internal required init?(coder: NSCoder) {
        fatalError("EditorTabTrack does not support NSCoder init")
    }

    override internal var wantsUpdateLayer: Bool { true }

    // The fill is translucent, so it resolves in the window's appearance, Increase Contrast included, every time.
    override internal func updateLayer() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = Self.fill.cgColor
        }
        applyCornerRadius()
    }

    override internal func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }

    override internal func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        applyCornerRadius()
    }

    #if SDK_MACOS_27
    @available(macOS 27.0, *)
    override internal var cornerConfiguration: NSViewCornerConfiguration? { .capsule }

    @available(macOS 27.0, *)
    override internal func viewDidChangeEffectiveCornerRadii() {
        super.viewDidChangeEffectiveCornerRadii()
        applyCornerRadius()
    }
    #endif

    private func applyCornerRadius() {
        #if SDK_MACOS_27
        if #available(macOS 27.0, *), let radii = effectiveCornerRadii {
            layer?.cornerRadius = radii.topLeft
            return
        }
        #endif
        layer?.cornerRadius = bounds.height / 2
    }
}
