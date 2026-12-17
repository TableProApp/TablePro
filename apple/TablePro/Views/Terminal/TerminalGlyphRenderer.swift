import AppKit
import CoreText
import TableProFFI

// One viewport row, shaped once: every glyph at its column times the cell width plus its offset inside the cell, so
// a fallback font's advances cannot move the grid.
struct TerminalShapedRow {
    struct Run {
        let font: CTFont
        let color: CGColor
        var glyphs: [CGGlyph]
        var positions: [CGPoint]
    }

    struct Fill {
        let x0: Int
        let x1: Int
        let color: CGColor
    }

    enum Line {
        case underline(TerminalUnderline)
        case strikethrough
        case overline
    }

    struct Decoration {
        let x: Int
        let span: Int
        let line: Line
        let color: CGColor
    }

    struct Builtin {
        let x: Int
        let span: Int
        let scalar: UInt32
        let color: CGColor
    }

    let signature: UInt64
    let background: CGColor
    var fills: [Fill] = []
    var runs: [Run] = []
    var decorations: [Decoration] = []
    var builtins: [Builtin] = []
}

@MainActor
final class TerminalGlyphRenderer {
    private(set) var metrics: TerminalMetrics
    private(set) var palette: TerminalPalette
    private var colors: [UInt32: CGColor] = [:]
    private var units: [UInt16] = []
    private var unitColumns: [Int] = []

    init(metrics: TerminalMetrics, palette: TerminalPalette) {
        self.metrics = metrics
        self.palette = palette
    }

    func update(metrics: TerminalMetrics, palette: TerminalPalette) {
        if palette != self.palette {
            colors.removeAll()
        }
        self.metrics = metrics
        self.palette = palette
    }

    func color(_ rgba: UInt32) -> CGColor {
        if let cached = colors[rgba] {
            return cached
        }
        // True-color output can name a color per cell; the cache only spares rebuilding the ones reused.
        if colors.count >= 4_096 {
            colors.removeAll(keepingCapacity: true)
        }
        let channel = { (shift: UInt32) in CGFloat((rgba >> shift) & 0xFF) / 255 }
        let color = CGColor(srgbRed: channel(24), green: channel(16), blue: channel(8), alpha: channel(0))
        colors[rgba] = color
        return color
    }

    // FNV-1a over what the row draws, so an unchanged row keeps its shaping and its layer's contents.
    func signature(of frame: TerminalFrame, row y: Int) -> UInt64 {
        var hash: UInt64 = 0xCBF2_9CE4_8422_2325
        func mix(_ value: UInt64) {
            hash = (hash ^ value) &* 0x100_0000_01B3
        }
        let row = frame.row(y)
        if let selection = row.selection {
            mix(UInt64(selection.lowerBound) << 32 | UInt64(selection.upperBound))
        }
        mix(UInt64(frame.background) << 32 | UInt64(frame.cols))
        for x in 0..<frame.cols {
            let cell = frame.cell(x: x, y: y)
            mix(UInt64(cell.foreground) << 32 | UInt64(cell.background))
            mix(UInt64(cell.underlineColor) << 32 | UInt64(cell.flags.rawValue) << 8 | UInt64(cell.width))
            for byte in frame.text(x: x, y: y) {
                mix(UInt64(byte))
            }
        }
        return hash
    }

    func shape(_ frame: TerminalFrame, row y: Int, signature: UInt64) -> TerminalShapedRow {
        var shaped = TerminalShapedRow(signature: signature, background: color(frame.background))
        let cols = frame.cols
        let selection = frame.row(y).selection
        let selected = TerminalPalette.rgba(palette.selection)
        units.removeAll(keepingCapacity: true)
        unitColumns.removeAll(keepingCapacity: true)
        var foregrounds = [UInt32](repeating: frame.foreground, count: cols)
        var widths = [Int](repeating: 1, count: cols)
        var styleRanges: [(location: Int, length: Int, font: CTFont)] = []
        var hasGlyphs = false
        var fillColor: UInt32?
        var fillStart = 0

        func closeFill(at x: Int) {
            if let fill = fillColor, fill != frame.background {
                shaped.fills.append(.init(x0: fillStart, x1: x, color: color(fill)))
            }
        }

        for x in 0..<cols {
            let cell = frame.cell(x: x, y: y)
            let flags = cell.flags
            var background = cell.background
            if flags.contains(.searchCurrent) {
                background = TerminalPalette.rgba(palette.searchCurrent)
            } else if flags.contains(.searchMatch) {
                background = TerminalPalette.rgba(palette.searchMatch)
            } else if selection?.contains(x) == true {
                background = selected
            }
            if background != fillColor {
                closeFill(at: x)
                fillColor = background
                fillStart = x
            }
            foregrounds[x] = cell.foreground
            widths[x] = max(cell.width, 1)
            guard cell.width != 0 else { continue }
            let text = frame.text(x: x, y: y)
            let span = cell.width
            let invisible = flags.contains(.invisible)
            if cell.underline != .none, !invisible {
                let underline = cell.underlineColor & 0xFF == 0 ? cell.foreground : cell.underlineColor
                shaped.decorations.append(.init(x: x, span: span, line: .underline(cell.underline), color: color(underline)))
            }
            if flags.contains(.strikethrough), !invisible {
                shaped.decorations.append(.init(x: x, span: span, line: .strikethrough, color: color(cell.foreground)))
            }
            if flags.contains(.overline), !invisible {
                shaped.decorations.append(.init(x: x, span: span, line: .overline, color: color(cell.foreground)))
            }
            let scalars = (String(bytes: text, encoding: .utf8) ?? "").unicodeScalars
            if scalars.isEmpty || invisible {
                units.append(0x20)
                unitColumns.append(x)
                continue
            }
            if scalars.count == 1, let scalar = scalars.first, TerminalBuiltinGlyphs.handles(scalar.value) {
                shaped.builtins.append(.init(x: x, span: span, scalar: scalar.value, color: color(cell.foreground)))
                units.append(0x20)
                unitColumns.append(x)
                continue
            }
            let start = units.count
            for scalar in scalars {
                for unit in String(scalar).utf16 {
                    units.append(unit)
                    unitColumns.append(x)
                }
            }
            hasGlyphs = hasGlyphs || scalars.contains { $0.value > 0x20 }
            let bold = flags.contains(.bold)
            let italic = flags.contains(.italic)
            if bold || italic {
                styleRanges.append((start, units.count - start, metrics.font(bold: bold, italic: italic)))
            }
        }
        closeFill(at: cols)
        guard hasGlyphs, !units.isEmpty else { return shaped }
        shaped.runs = runs(styles: styleRanges, foregrounds: foregrounds, widths: widths)
        return shaped
    }

    private func runs(
        styles: [(location: Int, length: Int, font: CTFont)],
        foregrounds: [UInt32],
        widths: [Int]
    ) -> [TerminalShapedRow.Run] {
        let string = NSMutableAttributedString(
            string: String(decoding: units, as: UTF16.self),
            attributes: [.font: metrics.regular]
        )
        for style in styles {
            string.addAttribute(.font, value: style.font, range: NSRange(location: style.location, length: style.length))
        }
        let line = CTLineCreateWithAttributedString(string)
        guard let glyphRuns = CTLineGetGlyphRuns(line) as? [CTRun] else { return [] }
        var result: [TerminalShapedRow.Run] = []
        let regularFamily = CTFontCopyFamilyName(metrics.regular)
        for glyphRun in glyphRuns {
            let count = CTRunGetGlyphCount(glyphRun)
            guard count > 0 else { continue }
            let attributes = CTRunGetAttributes(glyphRun) as NSDictionary
            guard let runFont = attributes[kCTFontAttributeName as String] else { continue }
            // swiftlint:disable:next force_cast
            let shapedFont = runFont as! CTFont
            var glyphs = [CGGlyph](repeating: 0, count: count)
            var positions = [CGPoint](repeating: .zero, count: count)
            var indices = [CFIndex](repeating: 0, count: count)
            var advances = [CGSize](repeating: .zero, count: count)
            CTRunGetGlyphs(glyphRun, CFRange(location: 0, length: 0), &glyphs)
            CTRunGetPositions(glyphRun, CFRange(location: 0, length: 0), &positions)
            CTRunGetStringIndices(glyphRun, CFRange(location: 0, length: 0), &indices)
            CTRunGetAdvances(glyphRun, CFRange(location: 0, length: 0), &advances)
            var font = shapedFont
            var shrink: CGFloat = 1
            if !CFEqual(CTFontCopyFamilyName(shapedFont), regularFamily) {
                var widest: CGFloat = 1
                for index in 0..<count where indices[index] < unitColumns.count {
                    let column = unitColumns[indices[index]]
                    widest = max(widest, advances[index].width / (CGFloat(widths[column]) * metrics.cellWidth))
                }
                if widest > 1.02 {
                    shrink = 1 / widest
                    font = CTFontCreateCopyWithAttributes(shapedFont, CTFontGetSize(shapedFont) * shrink, nil, nil)
                }
            }
            var current: TerminalShapedRow.Run?
            var lastColumn = -1
            var anchor: CGFloat = 0
            for index in 0..<count where indices[index] < unitColumns.count {
                let column = unitColumns[indices[index]]
                guard glyphs[index] != 0 || advances[index].width != 0, units[indices[index]] != 0x20 else { continue }
                if column != lastColumn {
                    lastColumn = column
                    anchor = positions[index].x
                }
                let point = CGPoint(
                    x: CGFloat(column) * metrics.cellWidth + (positions[index].x - anchor) * shrink,
                    y: metrics.baseline + positions[index].y
                )
                let runColor = color(foregrounds[column])
                if current.map({ $0.color != runColor }) ?? true {
                    if let done = current {
                        result.append(done)
                    }
                    current = TerminalShapedRow.Run(font: font, color: runColor, glyphs: [], positions: [])
                }
                current?.glyphs.append(glyphs[index])
                current?.positions.append(point)
            }
            if let done = current {
                result.append(done)
            }
        }
        return result
    }

    // In a row's own coordinates: y up from its bottom, x from its first column.
    nonisolated static func draw(_ row: TerminalShapedRow, metrics: TerminalMetrics, in context: CGContext, bounds: CGRect) {
        context.setFillColor(row.background)
        context.fill(bounds)
        let cellWidth = metrics.cellWidth
        let height = metrics.cellHeight
        for fill in row.fills {
            context.setFillColor(fill.color)
            context.fill(CGRect(x: CGFloat(fill.x0) * cellWidth, y: 0, width: CGFloat(fill.x1 - fill.x0) * cellWidth, height: height))
        }
        context.textMatrix = .identity
        for run in row.runs {
            context.setFillColor(run.color)
            run.glyphs.withUnsafeBufferPointer { glyphs in
                run.positions.withUnsafeBufferPointer { positions in
                    guard let glyphs = glyphs.baseAddress, let positions = positions.baseAddress else { return }
                    CTFontDrawGlyphs(run.font, glyphs, positions, run.glyphs.count, context)
                }
            }
        }
        let thickness = metrics.lineThickness
        for decoration in row.decorations {
            let x = CGFloat(decoration.x) * cellWidth
            let width = CGFloat(decoration.span) * cellWidth
            context.setFillColor(decoration.color)
            context.setStrokeColor(decoration.color)
            let underlineY = max(0, metrics.baseline - 2 * thickness)
            switch decoration.line {
            case .strikethrough:
                context.fill(CGRect(x: x, y: (height / 2).rounded(), width: width, height: thickness))
            case .overline:
                context.fill(CGRect(x: x, y: height - thickness, width: width, height: thickness))
            case .underline(.double):
                context.fill(CGRect(x: x, y: underlineY, width: width, height: thickness))
                context.fill(CGRect(x: x, y: max(0, underlineY - 2 * thickness), width: width, height: thickness))
            case .underline(.curly):
                context.setLineWidth(thickness)
                context.beginPath()
                context.move(to: CGPoint(x: x, y: underlineY))
                let step = cellWidth / 2
                var cursor = x
                var up = true
                while cursor < x + width {
                    let next = min(cursor + step, x + width)
                    context.addQuadCurve(
                        to: CGPoint(x: next, y: underlineY),
                        control: CGPoint(x: (cursor + next) / 2, y: underlineY + (up ? 2 : -2) * thickness)
                    )
                    cursor = next
                    up.toggle()
                }
                context.strokePath()
            case .underline(.dotted), .underline(.dashed):
                let isDotted = decoration.line.isDotted
                let segment = isDotted ? thickness * 2 : cellWidth / 2
                var cursor = x
                while cursor < x + width {
                    context.fill(CGRect(x: cursor, y: underlineY, width: min(segment / 2, x + width - cursor), height: thickness))
                    cursor += segment
                }
            case .underline:
                context.fill(CGRect(x: x, y: underlineY, width: width, height: thickness))
            }
        }
        for builtin in row.builtins {
            let cell = CGRect(x: CGFloat(builtin.x) * cellWidth, y: 0, width: CGFloat(builtin.span) * cellWidth, height: height)
            TerminalBuiltinGlyphs.draw(builtin.scalar, in: cell, metrics: metrics, color: builtin.color, context: context)
        }
    }
}

private extension TerminalShapedRow.Line {
    var isDotted: Bool {
        if case .underline(.dotted) = self { return true }
        return false
    }
}
