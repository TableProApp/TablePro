import TableProFFIC

// A terminal session's one view, over the frame ABI in terminal_abi.h that Windows reads through csbindgen. It hands out
// frames that point into the core's buffers and copies nothing, so one reader owns it: not
// Sendable, never shared across threads. A later fetch, or the reader's release, ends every frame and text model it gave.
public final class TerminalFrameReader {
    private let handle: OpaquePointer
    private(set) var fetches = 0

    // Takes the address TerminalSession.openView() returns, nil for 0, and frees it once on deinit.
    public init?(address: UInt64) {
        guard let handle = OpaquePointer(bitPattern: UInt(address)) else { return nil }
        self.handle = handle
    }

    public convenience init?(_ session: TerminalSession) {
        self.init(address: session.openView())
    }

    deinit {
        tablepro_terminal_view_free(handle)
    }

    // Nil when the frame could not be read. The view keeps the last screen after the session closes.
    public func fetch() -> TerminalFrame? {
        fetches += 1
        guard let frame = tablepro_terminal_view_fetch(handle) else { return nil }
        return TerminalFrame(reader: self, frame: frame, fetch: fetches)
    }

    // The text that reached the screen since the last call, for a screen reader to speak.
    public func announcement() -> String? {
        var length: UInt64 = 0
        guard let text = tablepro_terminal_view_announcement(handle, &length), length > 0 else { return nil }
        return Self.string(text, length)
    }

    // The text model of the last fetched frame, in UTF-16 offsets, valid until the next fetch.
    public var textModel: TerminalTextModel {
        TerminalTextModel(reader: self, fetch: fetches)
    }

    // The URI of a link id the last fetched frame's cells carry.
    public func linkURI(_ id: UInt32) -> String? {
        guard id != 0 else { return nil }
        var length: UInt64 = 0
        guard let uri = tablepro_terminal_view_link_uri(handle, id, &length) else { return nil }
        return Self.string(uri, length)
    }

    func check(_ fetch: Int) {
        precondition(fetch == fetches, "a later fetch or the reader's release replaced this frame")
    }

    func withHandle<T>(_ fetch: Int, _ body: (OpaquePointer) -> T) -> T {
        check(fetch)
        return body(handle)
    }

    static func string(_ bytes: UnsafePointer<UInt8>, _ length: UInt64) -> String {
        String(bytes: UnsafeBufferPointer(start: bytes, count: Int(length)), encoding: .utf8) ?? ""
    }
}

public enum TerminalCursorStyle: Sendable, Equatable {
    case block, bar, underline, hollowBlock
}

public struct TerminalCursor: Sendable, Equatable {
    public let x: Int
    public let y: Int
    // 0xRRGGBBAA; alpha 0 draws the cursor in the foreground color.
    public let color: UInt32
    public let style: TerminalCursorStyle
    public let isVisible: Bool
    public let isBlinking: Bool
    // False when the viewport is scrolled away from the cursor; x and y are then 0.
    public let isInViewport: Bool
    public let isPasswordInput: Bool
    // The program filled the row's last cell, and the next character wraps to the next row first.
    public let isWrapPending: Bool
}

public struct TerminalScrollbar: Sendable, Equatable {
    public let total: UInt64
    public let offset: UInt64
    public let length: UInt64
}

public struct TerminalRow {
    let raw: TpTermRow

    // With the frame's screen, the row's identity across fetches, whatever its y.
    public var id: (UInt64, UInt64) { (raw.id.0, raw.id.1) }
    public var isDirty: Bool { raw.flags & UInt32(TP_TERM_ROW_DIRTY) != 0 }
    public var isWrapped: Bool { raw.flags & UInt32(TP_TERM_ROW_WRAPPED) != 0 }

    // Columns, end exclusive.
    public var selection: Range<Int>? {
        guard raw.flags & UInt32(TP_TERM_ROW_SELECTED) != 0, raw.selection_end > raw.selection_start else { return nil }
        return Int(raw.selection_start)..<Int(raw.selection_end)
    }
}

public enum TerminalUnderline: Sendable, Equatable {
    case none, single, double, curly, dotted, dashed
}

public struct TerminalCellFlags: OptionSet, Sendable {
    public let rawValue: UInt16
    public init(rawValue: UInt16) { self.rawValue = rawValue }

    public static let bold = Self(rawValue: UInt16(TP_TERM_CELL_BOLD))
    public static let italic = Self(rawValue: UInt16(TP_TERM_CELL_ITALIC))
    public static let faint = Self(rawValue: UInt16(TP_TERM_CELL_FAINT))
    public static let blink = Self(rawValue: UInt16(TP_TERM_CELL_BLINK))
    public static let inverse = Self(rawValue: UInt16(TP_TERM_CELL_INVERSE))
    public static let invisible = Self(rawValue: UInt16(TP_TERM_CELL_INVISIBLE))
    public static let strikethrough = Self(rawValue: UInt16(TP_TERM_CELL_STRIKETHROUGH))
    public static let overline = Self(rawValue: UInt16(TP_TERM_CELL_OVERLINE))
    public static let hyperlink = Self(rawValue: UInt16(TP_TERM_CELL_HYPERLINK))
    public static let searchMatch = Self(rawValue: UInt16(TP_TERM_CELL_SEARCH_MATCH))
    public static let searchCurrent = Self(rawValue: UInt16(TP_TERM_CELL_SEARCH_CURRENT))
}

// Colors are 0xRRGGBBAA, already resolved: defaults filled in, inverse swapped, faint blended, invisible hidden.
public struct TerminalCell {
    let raw: TpTermCell

    public var foreground: UInt32 { raw.fg }
    public var background: UInt32 { raw.bg }
    // Alpha 0 means the foreground.
    public var underlineColor: UInt32 { raw.underline_color }
    public var flags: TerminalCellFlags { TerminalCellFlags(rawValue: raw.flags) }
    // 0 for the spacer after a wide character, else 1 or 2.
    public var width: Int { Int(raw.width) }

    public var underline: TerminalUnderline {
        switch (raw.flags & UInt16(TP_TERM_CELL_UNDERLINE_MASK)) >> UInt16(TP_TERM_CELL_UNDERLINE_SHIFT) {
        case 0: .none
        case 1: .single
        case 2: .double
        case 3: .curly
        case 4: .dotted
        default: .dashed
        }
    }
}

// One fetched viewport. Each read checks that no later fetch replaced the memory it points into.
public struct TerminalFrame {
    private let reader: TerminalFrameReader
    private let frame: UnsafePointer<TpTermFrame>
    private let fetch: Int

    fileprivate init(reader: TerminalFrameReader, frame: UnsafePointer<TpTermFrame>, fetch: Int) {
        self.reader = reader
        self.frame = frame
        self.fetch = fetch
    }

    private var live: TpTermFrame {
        reader.check(fetch)
        return frame.pointee
    }

    public var generation: UInt64 { live.generation }
    public var cols: Int { Int(live.cols) }
    public var rows: Int { Int(live.rows) }
    // The full-screen programs' screen, which keeps no scrollback.
    public var isAlternateScreen: Bool { live.screen == 1 }
    public var foreground: UInt32 { live.foreground }
    public var background: UInt32 { live.background }
    // Every row must be drawn again, not only the dirty ones.
    public var isFullRedraw: Bool { live.full_redraw != 0 }
    public var linkIDCount: Int { Int(live.link_id_count) }

    public var scrollbar: TerminalScrollbar {
        let frame = live
        return TerminalScrollbar(total: frame.scrollbar_total, offset: frame.scrollbar_offset, length: frame.scrollbar_len)
    }

    public var cursor: TerminalCursor {
        let frame = live
        let flags = frame.cursor_flags
        let style: TerminalCursorStyle = switch frame.cursor_style {
        case 1: .bar
        case 2: .underline
        case 3: .hollowBlock
        default: .block
        }
        return TerminalCursor(
            x: Int(frame.cursor_x),
            y: Int(frame.cursor_y),
            color: frame.cursor_color,
            style: style,
            isVisible: flags & UInt32(TP_TERM_CURSOR_VISIBLE) != 0,
            isBlinking: flags & UInt32(TP_TERM_CURSOR_BLINKING) != 0,
            isInViewport: flags & UInt32(TP_TERM_CURSOR_IN_VIEWPORT) != 0,
            isPasswordInput: flags & UInt32(TP_TERM_CURSOR_PASSWORD_INPUT) != 0,
            isWrapPending: flags & UInt32(TP_TERM_CURSOR_PENDING_WRAP) != 0
        )
    }

    public func row(_ y: Int) -> TerminalRow {
        let frame = live
        precondition(y >= 0 && y < Int(frame.row_count), "row \(y) is outside the frame")
        return TerminalRow(raw: frame.row_data[y])
    }

    public func cell(x: Int, y: Int) -> TerminalCell {
        TerminalCell(raw: live.cells[index(x: x, y: y)])
    }

    // The cell's UTF-8; empty for a blank or a spacer.
    public func text(x: Int, y: Int) -> UnsafeBufferPointer<UInt8> {
        let frame = live
        let index = index(x: x, y: y)
        let start = Int(frame.cells[index].text_offset)
        let end = index + 1 < Int(frame.cell_count) ? Int(frame.cells[index + 1].text_offset) : Int(frame.text_len)
        guard let text = frame.text, end > start else { return UnsafeBufferPointer(start: nil, count: 0) }
        return UnsafeBufferPointer(start: text + start, count: end - start)
    }

    public func string(x: Int, y: Int) -> String {
        String(bytes: text(x: x, y: y), encoding: .utf8) ?? ""
    }

    // The OSC 8 link on the cell, 0 for none; linkURI names the rest.
    public func linkID(x: Int, y: Int) -> UInt32 {
        let frame = live
        guard let links = frame.links, frame.link_count > 0 else { return 0 }
        return links[index(x: x, y: y)]
    }

    public func linkURI(_ id: UInt32) -> String? {
        reader.check(fetch)
        return reader.linkURI(id)
    }

    private func index(x: Int, y: Int) -> Int {
        let frame = live
        precondition(x >= 0 && x < Int(frame.cols) && y >= 0 && y < Int(frame.rows), "cell (\(x), \(y)) is outside the frame")
        return y * Int(frame.cols) + x
    }
}
