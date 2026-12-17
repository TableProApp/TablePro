import AppKit
import CoreText

// The cell grid in whole pixels at the backing scale, so every row lines up at any scale and fallback fonts cannot drift
// a glyph off its column.
struct TerminalMetrics: Equatable {
    static let padding: CGFloat = 6

    let regular: CTFont
    let bold: CTFont
    let italic: CTFont
    let boldItalic: CTFont
    let scale: CGFloat
    let cellWidth: CGFloat
    let cellHeight: CGFloat
    // From the cell's bottom, in points.
    let baseline: CGFloat
    let lineThickness: CGFloat

    init(font: NSFont, scale: CGFloat) {
        let scale = max(scale, 1)
        let size = font.pointSize
        regular = font as CTFont
        bold = CTFontCreateCopyWithSymbolicTraits(regular, size, nil, .traitBold, .traitBold) ?? regular
        italic = CTFontCreateCopyWithSymbolicTraits(regular, size, nil, .traitItalic, .traitItalic) ?? regular
        boldItalic = CTFontCreateCopyWithSymbolicTraits(bold, size, nil, .traitItalic, .traitItalic) ?? bold
        self.scale = scale

        var characters: [UniChar] = [0x4D]
        var glyph: CGGlyph = 0
        CTFontGetGlyphsForCharacters(regular, &characters, &glyph, 1)
        var advance = CGSize.zero
        CTFontGetAdvancesForGlyphs(regular, .horizontal, &glyph, &advance, 1)
        let ascent = CTFontGetAscent(regular)
        let descent = CTFontGetDescent(regular)
        let leading = CTFontGetLeading(regular)
        let widthPixels = max(1, (advance.width * scale).rounded())
        let heightPixels = max(1, ((ascent + descent + leading) * scale).rounded(.up))
        let descentPixels = (descent * scale).rounded()
        let extraPixels = heightPixels - ((ascent + descent) * scale).rounded()
        cellWidth = widthPixels / scale
        cellHeight = heightPixels / scale
        baseline = (descentPixels + (extraPixels / 2).rounded(.down)) / scale
        lineThickness = max(1, (scale * size / 13).rounded()) / scale
    }

    var cellWidthPixels: UInt32 {
        UInt32((cellWidth * scale).rounded())
    }

    var cellHeightPixels: UInt32 {
        UInt32((cellHeight * scale).rounded())
    }

    func font(bold isBold: Bool, italic isItalic: Bool) -> CTFont {
        switch (isBold, isItalic) {
        case (false, false): regular
        case (true, false): bold
        case (false, true): italic
        case (true, true): boldItalic
        }
    }

    static func == (lhs: TerminalMetrics, rhs: TerminalMetrics) -> Bool {
        lhs.scale == rhs.scale && lhs.cellWidth == rhs.cellWidth && lhs.cellHeight == rhs.cellHeight
            && CFEqual(lhs.regular, rhs.regular)
    }
}
