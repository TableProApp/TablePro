//
//  ResizableFieldMetrics.swift
//  TablePro
//

import AppKit

// An inspector editor is as tall as its value, between a floor and a cap; Expand gives it the expanded height.
internal enum ResizableFieldMetrics {
    // One line of the value font plus the well's insets, so a one-line value gets a one-line field.
    static let textHeightRange: ClosedRange<Double> = 28...220
    static let jsonHeightRange: ClosedRange<Double> = 60...260

    // The Tree and Raw switch and the filter bar take about 70 pt, so the floor keeps four tree rows under them.
    static let phpHeightRange: ClosedRange<Double> = 160...600
    static let defaultPhpHeight: Double = 240

    // MapKit hides its logo and legal link on a map under 100pt tall, and the HIG asks for both.
    static let geometryHeightRange: ClosedRange<Double> = 100...600
    static let defaultGeometryHeight: Double = 160

    // Short enough that the fields around an expanded one stay on screen, unlike a full-pane takeover.
    static let expandedHeight: Double = 320

    // The text container inset and line fragment padding of the inspector's text editors, both sides.
    static let horizontalChrome: CGFloat = 18
    static let verticalChrome: CGFloat = 14

    // Past this many characters the cap is reached whatever the width, so the rest is never laid out.
    private static let measuredPrefix = 4_096

    static func fittedHeight(for text: String, font: NSFont, width: CGFloat, range: ClosedRange<Double>) -> Double {
        let sample = (text as NSString).length > measuredPrefix
            ? (text as NSString).substring(to: measuredPrefix)
            : text
        let lineHeight = NSLayoutManager().defaultLineHeight(for: font)
        let used: CGFloat
        if width > horizontalChrome {
            let bounds = (sample.isEmpty ? " " : sample).boundingRect(
                with: NSSize(width: width - horizontalChrome, height: .greatestFiniteMagnitude),
                options: [.usesLineFragmentOrigin, .usesFontLeading],
                attributes: [.font: font]
            )
            used = max(lineHeight, ceil(bounds.height))
        } else {
            let lines = sample.reduce(1) { $1.isNewline ? $0 + 1 : $0 }
            used = CGFloat(lines) * lineHeight
        }
        return clamp(Double(used + verticalChrome), to: range)
    }

    static func clamp(_ value: Double, to range: ClosedRange<Double>) -> Double {
        min(max(value, range.lowerBound), range.upperBound)
    }
}
