import CoreGraphics

enum TerminalArcCorner {
    case br, bl, tl, tr
}

enum TerminalDiagonal {
    case upperRightToLowerLeft, upperLeftToLowerRight, cross
}

// Arm weights: 0 none, 1 light, 2 heavy, 3 double.
enum TerminalBoxGlyph: Equatable {
    case lines(up: Int, right: Int, down: Int, left: Int)
    case dash(vertical: Bool, count: Int, weight: Int)
    case arc(TerminalArcCorner)
    case diagonal(TerminalDiagonal)
}

// Box drawing, block elements and the powerline arrows, drawn to fill their cells so they join across cells, which no
// font does at every size.
enum TerminalBuiltinGlyphs {
    static func handles(_ scalar: UInt32) -> Bool {
        (0x2500...0x259F).contains(scalar) || (0xE0B0...0xE0B3).contains(scalar)
    }

    // A cell rect in a row's coordinates, y up from the row's bottom.
    static func draw(_ scalar: UInt32, in cell: CGRect, metrics: TerminalMetrics, color: CGColor, context: CGContext) {
        context.setFillColor(color)
        context.setStrokeColor(color)
        if let box = terminalBoxGlyphs[scalar] {
            drawBox(box, in: cell, metrics: metrics, context: context)
            return
        }
        drawBlock(scalar, in: cell, metrics: metrics, color: color, context: context)
    }

    private static func drawBox(_ box: TerminalBoxGlyph, in cell: CGRect, metrics: TerminalMetrics, context: CGContext) {
        let pixel = 1 / metrics.scale
        let x0 = cell.minX
        let width = cell.width
        let height = cell.height
        let centerX = x0 + (width * metrics.scale / 2).rounded(.down) * pixel
        let centerY = (height * metrics.scale / 2).rounded(.down) * pixel
        let light = metrics.lineThickness
        switch box {
        case let .lines(up, right, down, left):
            let thickness = { (weight: Int) in weight == 2 ? light * 2 : light }
            func vertical(_ weight: Int, from y0: CGFloat, to y1: CGFloat) {
                guard weight > 0 else { return }
                let span = CGRect(x: 0, y: min(y0, y1), width: 0, height: abs(y1 - y0))
                if weight == 3 {
                    context.fill(CGRect(x: centerX - light * 1.5, y: span.minY, width: light, height: span.height))
                    context.fill(CGRect(x: centerX + light * 0.5, y: span.minY, width: light, height: span.height))
                } else {
                    let thick = thickness(weight)
                    context.fill(CGRect(x: centerX - thick / 2, y: span.minY, width: thick, height: span.height))
                }
            }
            func horizontal(_ weight: Int, from xa: CGFloat, to xb: CGFloat) {
                guard weight > 0 else { return }
                if weight == 3 {
                    context.fill(CGRect(x: min(xa, xb), y: centerY - light * 1.5, width: abs(xb - xa), height: light))
                    context.fill(CGRect(x: min(xa, xb), y: centerY + light * 0.5, width: abs(xb - xa), height: light))
                } else {
                    let thick = thickness(weight)
                    context.fill(CGRect(x: min(xa, xb), y: centerY - thick / 2, width: abs(xb - xa), height: thick))
                }
            }
            let reachHorizontal = max(thickness(left), thickness(right), light * 1.5)
            let reachVertical = max(thickness(up), thickness(down), light * 1.5)
            vertical(up, from: centerY - reachHorizontal / 2, to: height)
            vertical(down, from: 0, to: centerY + reachHorizontal / 2)
            horizontal(right, from: centerX - reachVertical / 2, to: x0 + width)
            horizontal(left, from: x0, to: centerX + reachVertical / 2)
        case let .dash(isVertical, count, weight):
            let thick = weight == 2 ? light * 2 : light
            let length = isVertical ? height : width
            let segment = length / CGFloat(count)
            let gap = max(pixel * 2, segment * 0.3)
            for index in 0..<count {
                let start = CGFloat(index) * segment + gap / 2
                if isVertical {
                    context.fill(CGRect(x: centerX - thick / 2, y: start, width: thick, height: segment - gap))
                } else {
                    context.fill(CGRect(x: x0 + start, y: centerY - thick / 2, width: segment - gap, height: thick))
                }
            }
        case let .arc(corner):
            let radius = min(width, height) / 2
            context.setLineWidth(light)
            context.beginPath()
            let center = CGPoint(x: centerX, y: centerY)
            switch corner {
            case .br:
                context.move(to: CGPoint(x: centerX, y: 0))
                context.addLine(to: CGPoint(x: centerX, y: centerY - radius))
                context.addQuadCurve(to: CGPoint(x: centerX + radius, y: centerY), control: center)
                context.addLine(to: CGPoint(x: x0 + width, y: centerY))
            case .bl:
                context.move(to: CGPoint(x: centerX, y: 0))
                context.addLine(to: CGPoint(x: centerX, y: centerY - radius))
                context.addQuadCurve(to: CGPoint(x: centerX - radius, y: centerY), control: center)
                context.addLine(to: CGPoint(x: x0, y: centerY))
            case .tl:
                context.move(to: CGPoint(x: centerX, y: height))
                context.addLine(to: CGPoint(x: centerX, y: centerY + radius))
                context.addQuadCurve(to: CGPoint(x: centerX - radius, y: centerY), control: center)
                context.addLine(to: CGPoint(x: x0, y: centerY))
            case .tr:
                context.move(to: CGPoint(x: centerX, y: height))
                context.addLine(to: CGPoint(x: centerX, y: centerY + radius))
                context.addQuadCurve(to: CGPoint(x: centerX + radius, y: centerY), control: center)
                context.addLine(to: CGPoint(x: x0 + width, y: centerY))
            }
            context.strokePath()
        case let .diagonal(kind):
            context.setLineWidth(light)
            context.beginPath()
            if kind != .upperLeftToLowerRight {
                context.move(to: CGPoint(x: x0 + width, y: height))
                context.addLine(to: CGPoint(x: x0, y: 0))
            }
            if kind != .upperRightToLowerLeft {
                context.move(to: CGPoint(x: x0, y: height))
                context.addLine(to: CGPoint(x: x0 + width, y: 0))
            }
            context.strokePath()
        }
    }

    private static let quadrants: [UInt32: (Bool, Bool, Bool, Bool)] = [
        0x2596: (false, false, true, false), 0x2597: (false, false, false, true),
        0x2598: (true, false, false, false), 0x2599: (true, false, true, true),
        0x259A: (true, false, false, true), 0x259B: (true, true, true, false),
        0x259C: (true, true, false, true), 0x259D: (false, true, false, false),
        0x259E: (false, true, true, false), 0x259F: (false, true, true, true),
    ]

    private static func drawBlock(
        _ scalar: UInt32,
        in cell: CGRect,
        metrics: TerminalMetrics,
        color: CGColor,
        context: CGContext
    ) {
        let x0 = cell.minX
        let width = cell.width
        let height = cell.height
        func fill(_ left: CGFloat, _ bottom: CGFloat, _ right: CGFloat, _ top: CGFloat) {
            context.fill(CGRect(x: x0 + left * width, y: bottom * height, width: (right - left) * width, height: (top - bottom) * height))
        }
        switch scalar {
        case 0x2580: fill(0, 0.5, 1, 1)
        case 0x2581...0x2588: fill(0, 0, 1, CGFloat(scalar - 0x2580) / 8)
        case 0x2589...0x258F: fill(0, 0, CGFloat(0x2590 - scalar) / 8, 1)
        case 0x2590: fill(0.5, 0, 1, 1)
        case 0x2591...0x2593:
            context.setFillColor(color.copy(alpha: color.alpha * CGFloat(scalar - 0x2590) * 0.25) ?? color)
            fill(0, 0, 1, 1)
        case 0x2594: fill(0, 7.0 / 8, 1, 1)
        case 0x2595: fill(7.0 / 8, 0, 1, 1)
        case 0x2596...0x259F:
            guard let (upperLeft, upperRight, lowerLeft, lowerRight) = quadrants[scalar] else { return }
            if upperLeft { fill(0, 0.5, 0.5, 1) }
            if upperRight { fill(0.5, 0.5, 1, 1) }
            if lowerLeft { fill(0, 0, 0.5, 0.5) }
            if lowerRight { fill(0.5, 0, 1, 0.5) }
        case 0xE0B0, 0xE0B2:
            context.beginPath()
            let pointsRight = scalar == 0xE0B0
            context.move(to: CGPoint(x: pointsRight ? x0 : x0 + width, y: 0))
            context.addLine(to: CGPoint(x: pointsRight ? x0 + width : x0, y: height / 2))
            context.addLine(to: CGPoint(x: pointsRight ? x0 : x0 + width, y: height))
            context.closePath()
            context.fillPath()
        case 0xE0B1, 0xE0B3:
            context.setLineWidth(metrics.lineThickness)
            context.beginPath()
            let pointsRight = scalar == 0xE0B1
            context.move(to: CGPoint(x: pointsRight ? x0 : x0 + width, y: 0))
            context.addLine(to: CGPoint(x: pointsRight ? x0 + width : x0, y: height / 2))
            context.addLine(to: CGPoint(x: pointsRight ? x0 : x0 + width, y: height))
            context.strokePath()
        default:
            return
        }
    }
}
