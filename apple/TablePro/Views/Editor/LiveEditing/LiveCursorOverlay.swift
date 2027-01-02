//
//  LiveCursorOverlay.swift
//  TablePro
//

import AppKit
import Combine
import TableProFFI
import TableProTextEngine
import TableProTheme

// Everyone else's caret and selection over the text. No toolkit has a control for it. The bars don't blink, so nobody
// takes one for their own.
@MainActor
internal final class LiveCursorOverlay {
    static let barWidth: CGFloat = 2
    private static let nameGap: CGFloat = 10

    private weak var textView: TextView?
    private let nameOf: @MainActor (String) -> String
    private var people: [LivePersonInfo] = []
    private var layer: CALayer?
    private var observers: Set<AnyCancellable> = []

    init(textView: TextView, nameOf: @escaping @MainActor (String) -> String) {
        self.textView = textView
        self.nameOf = nameOf
        NotificationCenter.default.publisher(for: NSView.frameDidChangeNotification, object: textView)
            .sink { [weak self] _ in MainActor.assumeIsolated { self?.draw() } }
            .store(in: &observers)
        AppEvents.shared.themeChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.draw() }
            .store(in: &observers)
    }

    func show(_ people: [LivePersonInfo]) {
        guard people != self.people else { return }
        self.people = people
        draw()
    }

    func remove() {
        people = []
        layer?.removeFromSuperlayer()
        layer = nil
        observers.removeAll()
    }

    func draw() {
        CATransaction.begin()
        defer { CATransaction.commit() }
        CATransaction.setDisableActions(true)
        layer?.removeFromSuperlayer()
        layer = nil
        guard let textView, people.contains(where: { !$0.selections.isEmpty }) else { return }
        let all = CALayer()
        all.zPosition = 1
        let surface = ThemeEngine.shared.resolved.cgColor(.editorBackground, in: textView.effectiveAppearance)
        let background = NSColor(cgColor: surface) ?? .textBackgroundColor
        var nameEnds: [CGFloat: CGFloat] = [:]
        for person in people {
            let color = LivePeopleColors.color(person.color, on: background)
            for (index, selection) in person.selections.enumerated() {
                addSelection(selection, color, to: all, in: textView)
                guard let caret = textView.layoutManager.rectForOffset(Int(selection.head)) else { continue }
                let bar = CALayer()
                bar.frame = CGRect(x: caret.minX - 1, y: caret.minY, width: Self.barWidth, height: caret.height)
                bar.backgroundColor = color.cgColor
                all.addSublayer(bar)
                if index == 0 {
                    addName(nameOf(person.account), color, at: Int(selection.head), to: all, in: textView, ends: &nameEnds)
                }
            }
        }
        textView.layer?.addSublayer(all)
        layer = all
    }

    private func addSelection(_ selection: LiveSelectionInfo, _ color: NSColor, to all: CALayer, in textView: TextView) {
        let (start, end) = (Int(min(selection.anchor, selection.head)), Int(max(selection.anchor, selection.head)))
        guard start < end, let first = textView.layoutManager.rectForOffset(start),
              let last = textView.layoutManager.rectForOffset(end),
              let lastLine = textView.layoutManager.textLineForOffset(end),
              let left = textView.layoutManager.rectForOffset(lastLine.range.location)?.minX else { return }
        for rect in Self.selectionRects(from: first, to: last, left: left, right: textView.bounds.maxX) {
            let tint = CALayer()
            tint.frame = rect
            tint.backgroundColor = color.withAlphaComponent(0.16).cgColor
            let line = CALayer()
            line.frame = CGRect(x: 0, y: rect.height - 1, width: rect.width, height: 1)
            line.backgroundColor = color.cgColor
            tint.addSublayer(line)
            all.addSublayer(tint)
        }
    }

    static func selectionRects(from first: CGRect, to last: CGRect, left: CGFloat, right: CGFloat) -> [CGRect] {
        guard last.minY > first.minY else {
            return [CGRect(x: first.minX, y: first.minY, width: last.minX - first.minX, height: first.height)]
        }
        return [
            CGRect(x: first.minX, y: first.minY, width: right - first.minX, height: first.height),
            CGRect(x: left, y: first.maxY, width: right - left, height: last.minY - first.maxY),
            CGRect(x: left, y: last.minY, width: last.minX - left, height: last.height)
        ].filter { $0.width > 0 && $0.height > 0 }
    }

    // After the end of the line, and left out where the line has no room: the list of people still has it. It never
    // stands over SQL.
    private func addName(
        _ name: String,
        _ color: NSColor,
        at offset: Int,
        to all: CALayer,
        in textView: TextView,
        ends: inout [CGFloat: CGFloat]
    ) {
        guard let line = textView.layoutManager.textLineForOffset(offset) else { return }
        let text = textView.textStorage.mutableString.substring(with: line.range)
        let length = (text.trimmingCharacters(in: .newlines) as NSString).length
        guard let end = textView.layoutManager.rectForOffset(line.range.location + length) else { return }
        let font = NSFont.preferredFont(forTextStyle: .subheadline)
        let size = (name as NSString).size(withAttributes: [.font: font])
        let start = max(end.minX, ends[end.minY] ?? 0) + Self.nameGap
        guard start + size.width <= textView.visibleRect.maxX else { return }
        ends[end.minY] = start + size.width
        let label = CATextLayer()
        label.string = NSAttributedString(string: name, attributes: [.font: font, .foregroundColor: color])
        label.contentsScale = textView.window?.backingScaleFactor ?? 2
        label.frame = CGRect(
            x: start,
            y: end.midY - size.height / 2,
            width: ceil(size.width),
            height: ceil(size.height)
        )
        all.addSublayer(label)
    }
}
