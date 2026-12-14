import TableProFFIC

// A rect in cells: column x and viewport row y.
public struct TerminalCellRect: Sendable, Equatable {
    public let x: Int
    public let y: Int
    public let width: Int
    public let height: Int

    public init(x: Int, y: Int, width: Int, height: Int) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }

    init(_ raw: TpTermCellRect) {
        self.init(x: Int(raw.x), y: Int(raw.y), width: Int(raw.width), height: Int(raw.height))
    }
}

// What a screen reader reads from the frame the reader last fetched, never from the live terminal, in UTF-16 offsets as
// AppKit counts them. The core does every conversion: an offset inside a character counts as its start. Valid until the
// reader's next fetch.
public struct TerminalTextModel {
    private let reader: TerminalFrameReader
    private let fetch: Int

    init(reader: TerminalFrameReader, fetch: Int) {
        self.reader = reader
        self.fetch = fetch
    }

    // One line per row with "\n" between them.
    public var string: String {
        read { handle in
            var length: UInt64 = 0
            var units: UInt64 = 0
            guard let text = tablepro_terminal_view_text(handle, &length, &units) else { return "" }
            return TerminalFrameReader.string(text, length)
        }
    }

    public var utf16Count: Int {
        read { handle in
            var length: UInt64 = 0
            var units: UInt64 = 0
            _ = tablepro_terminal_view_text(handle, &length, &units)
            return Int(units)
        }
    }

    public var lineCount: Int {
        read { Int(tablepro_terminal_view_line_count($0)) }
    }

    // The line's start to its end before its "\n".
    public func lineRange(_ line: Int) -> Range<Int>? {
        guard line >= 0 else { return nil }
        return read { handle in
            var start: UInt64 = 0
            var end: UInt64 = 0
            guard tablepro_terminal_view_line_range(handle, UInt64(line), &start, &end) else { return nil }
            return Int(start)..<Int(end)
        }
    }

    // A "\n" belongs to its line, and the text's end to the last one.
    public func line(at offset: Int) -> Int? {
        guard offset >= 0 else { return nil }
        return read { handle in
            var line: UInt64 = 0
            guard tablepro_terminal_view_line_at(handle, UInt64(offset), &line) else { return nil }
            return Int(line)
        }
    }

    public func substring(_ range: Range<Int>) -> String? {
        guard range.lowerBound >= 0 else { return nil }
        return read { handle in
            var length: UInt64 = 0
            guard let text = tablepro_terminal_view_slice(handle, UInt64(range.lowerBound), UInt64(range.upperBound), &length)
            else { return nil }
            return TerminalFrameReader.string(text, length)
        }
    }

    // Both halves of a wide cell give its start, and a cell past a row's text gives the row's end.
    public func offset(ofCellX x: Int, y: Int) -> Int? {
        guard x >= 0, y >= 0, x <= Int(UInt32.max), y <= Int(UInt32.max) else { return nil }
        return read { handle in
            var offset: UInt64 = 0
            guard tablepro_terminal_view_cell_offset(handle, UInt32(x), UInt32(y), &offset) else { return nil }
            return Int(offset)
        }
    }

    // A line's end, where the caret sits after its text, is the cell after it.
    public func cellRect(at offset: Int) -> TerminalCellRect? {
        guard offset >= 0 else { return nil }
        return read { handle in
            var rect = TpTermCellRect()
            guard tablepro_terminal_view_offset_cell(handle, UInt64(offset), &rect) else { return nil }
            return TerminalCellRect(rect)
        }
    }

    // One rect per line the range covers; an empty range is the caret's cell.
    public func cellRects(_ range: Range<Int>) -> [TerminalCellRect] {
        guard range.lowerBound >= 0 else { return [] }
        return read { handle in
            let start = UInt64(range.lowerBound)
            let end = UInt64(range.upperBound)
            let count = Int(tablepro_terminal_view_range_rects(handle, start, end, nil, 0))
            guard count > 0 else { return [] }
            var rects = [TpTermCellRect](repeating: TpTermCellRect(), count: count)
            let written = rects.withUnsafeMutableBufferPointer { buffer in
                Int(tablepro_terminal_view_range_rects(handle, start, end, buffer.baseAddress, UInt64(count)))
            }
            return rects.prefix(min(count, written)).map(TerminalCellRect.init)
        }
    }

    // Nil when the viewport is scrolled away from the cursor.
    public var caret: Int? {
        read { handle in
            var offset: UInt64 = 0
            guard tablepro_terminal_view_caret(handle, &offset) else { return nil }
            return Int(offset)
        }
    }

    public var selection: Range<Int>? {
        read { handle in
            var start: UInt64 = 0
            var end: UInt64 = 0
            guard tablepro_terminal_view_selection(handle, &start, &end), end >= start else { return nil }
            return Int(start)..<Int(end)
        }
    }

    private func read<T>(_ body: (OpaquePointer) -> T) -> T {
        reader.withHandle(fetch, body)
    }
}
