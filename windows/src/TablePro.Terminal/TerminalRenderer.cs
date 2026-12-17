using System.Text;
using TablePro.Graphics;
using TablePro.Interop;
using TablePro.Terminal.Model;
using TerraFX.Interop.DirectX;
using TerraFX.Interop.Windows;
using Windows.UI;
using static TerraFX.Interop.DirectX.D2D1_ANTIALIAS_MODE;
using static TerraFX.Interop.DirectX.D2D1_DRAW_TEXT_OPTIONS;
using static TerraFX.Interop.DirectX.DWRITE_FONT_STRETCH;
using static TerraFX.Interop.DirectX.DWRITE_FONT_STYLE;
using static TerraFX.Interop.DirectX.DWRITE_FONT_WEIGHT;
using static TerraFX.Interop.DirectX.DWRITE_LINE_SPACING_METHOD;
using static TerraFX.Interop.DirectX.DWRITE_WORD_WRAPPING;

namespace TablePro.Terminal;

// What the control asks the renderer to draw beside the frame.
internal readonly record struct DrawState(
    TerminalPalette Palette,
    bool Focused,
    string Composition,
    uint HoverLink,
    ReadOnlyMemory<uint> Links);

// Cells on a whole-pixel lattice (core render.md 4.2). A run of single-width ASCII cells in one style is one DirectWrite
// layout whose characters advance exactly one cell; every other character gets a layout of its own placed on its
// cells, centred, or squeezed into them when wider, and box and block glyphs stretched to fill them.
internal sealed unsafe class TerminalRenderer : IDisposable
{
    private const float Padding = 4;
    private const int CacheLimit = 4096;

    private readonly IDWriteFactory* _factory;
    private readonly Dictionary<(string Text, int Style), CachedLayout> _layouts = [];
    private readonly StringBuilder _run = new();
    private readonly IDWriteTextFormat*[] _formats = new IDWriteTextFormat*[4];
    private ID2D1SolidColorBrush* _brush;
    private long _frame;
    private float _baseline;

    public TerminalRenderer(IDWriteFactory* factory)
    {
        _factory = factory;
    }

    public CellGrid Grid { get; private set; } = new(8, 16, 4, 4);

    public float Scale { get; private set; } = 1;

    public string FamilyName { get; private set; } = string.Empty;

    // Cell sizes in DIPs, which the context draws in; each is a whole number of pixels.
    public float CellWidth => Grid.CellWidth / Scale;

    public float CellHeight => Grid.CellHeight / Scale;

    public float PaddingX => Grid.PaddingX / Scale;

    public float PaddingY => Grid.PaddingY / Scale;

    public void Configure(string? family, float sizeDips, float scale)
    {
        ClearLayouts();
        foreach (var index in Enumerable.Range(0, _formats.Length))
        {
            NativeCom.Release(ref _formats[index]);
        }

        Scale = Math.Max(0.5f, scale);
        FamilyName = FontFamilies.Pick(_factory, family, FontFamilies.EditorFallbacks);
        // The probe measures the new font with its own line height, not the spacing the old one was drawn with.
        _baseline = 0;
        var probe = CreateFormat(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, sizeDips);
        IDWriteTextLayout* layout;
        fixed (char* zero = "0")
        {
            NativeCom.Check(_factory->CreateTextLayout(zero, 1, probe, 1000, 1000, &layout));
        }

        DWRITE_TEXT_METRICS metrics;
        layout->GetMetrics(&metrics);
        DWRITE_LINE_METRICS line;
        uint lines;
        layout->GetLineMetrics(&line, 1, &lines);
        layout->Release();
        probe->Release();
        Grid = CellGrid.FromFont(metrics.widthIncludingTrailingWhitespace, line.height, Scale, Padding);
        _baseline = line.baseline + (CellHeight - line.height) / 2;
        _formats[0] = CreateFormat(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, sizeDips);
        _formats[1] = CreateFormat(DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL, sizeDips);
        _formats[2] = CreateFormat(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_ITALIC, sizeDips);
        _formats[3] = CreateFormat(DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_ITALIC, sizeDips);
    }

    // The brush belongs to the device's context, so a lost device takes it.
    public void ForgetDevice() => NativeCom.Release(ref _brush);

    public void Draw(ID2D1DeviceContext* context, in TerminalFrame frame, in DrawState state)
    {
        _frame++;
        if (_brush is null)
        {
            var black = new DXGI_RGBA { a = 1 };
            ID2D1SolidColorBrush* brush;
            NativeCom.Check(context->CreateSolidColorBrush(&black, null, &brush));
            _brush = brush;
        }

        var identity = new D2D_MATRIX_3X2_F { _11 = 1, _22 = 1 };
        context->SetTransform(&identity);
        var background = Packed(frame.Background);
        context->Clear(&background);
        var columns = frame.Columns;
        var rows = Math.Min(frame.RowCount, frame.Rows.Length);
        var cells = frame.Cells;
        for (var y = 0; y < rows && (y + 1) * columns <= cells.Length; y++)
        {
            DrawBackgrounds(context, frame, y, state);
        }

        for (var y = 0; y < rows && (y + 1) * columns <= cells.Length; y++)
        {
            DrawText(context, frame, y, state);
        }

        DrawCursor(context, frame, state);
        TrimLayouts();
    }

    public void Dispose()
    {
        ClearLayouts();
        foreach (var index in Enumerable.Range(0, _formats.Length))
        {
            NativeCom.Release(ref _formats[index]);
        }

        NativeCom.Release(ref _brush);
    }

    private void DrawBackgrounds(ID2D1DeviceContext* context, in TerminalFrame frame, int y, in DrawState state)
    {
        var columns = frame.Columns;
        var cells = frame.Cells.Slice(y * columns, columns);
        var top = PaddingY + y * CellHeight;
        var start = 0;
        while (start < columns)
        {
            var color = cells[start].Background;
            var end = start + 1;
            while (end < columns && cells[end].Background == color)
            {
                end++;
            }

            if (color != frame.Background && (color & 0xFF) != 0)
            {
                Fill(context, Cells(start, end, top), Packed(color));
            }

            start = end;
        }

        for (var x = 0; x < columns; x++)
        {
            var cell = cells[x];
            if (cell.IsCurrentSearchMatch || cell.IsSearchMatch)
            {
                Fill(context, Cells(x, x + 1, top), Color(cell.IsCurrentSearchMatch ? state.Palette.SearchCurrent : state.Palette.SearchMatch));
            }
        }

        var row = frame.Rows[y];
        if (row.IsSelected && row.SelectionEnd > row.SelectionStart)
        {
            Fill(context, Cells(row.SelectionStart, Math.Min(columns, row.SelectionEnd), top), Color(state.Palette.Selection));
        }
    }

    private void DrawText(ID2D1DeviceContext* context, in TerminalFrame frame, int y, in DrawState state)
    {
        var columns = frame.Columns;
        var first = y * columns;
        var top = PaddingY + y * CellHeight;
        var row = frame.Rows[y];
        var selectionText = state.Palette.SelectionText;
        _run.Clear();
        var runStart = 0;
        var runColor = 0u;
        var runStyle = -1;
        for (var x = 0; x < columns; x++)
        {
            var cell = frame.Cells[first + x];
            if (cell.Width == 0)
            {
                continue;
            }

            var bytes = frame.CellText(first + x);
            var marked = (row.IsSelected && x >= row.SelectionStart && x < row.SelectionEnd)
                || (state.Palette.HighContrast && (cell.IsSearchMatch || cell.IsCurrentSearchMatch));
            var color = selectionText is { } selected && marked ? Pack(selected) : cell.Foreground;
            var style = StyleOf(cell);
            var ascii = cell.Width == 1 && bytes.Length <= 1 && (bytes.Length == 0 || bytes[0] < 0x80);
            if (ascii && !cell.IsInvisible)
            {
                if (_run.Length == 0 || color != runColor || style != runStyle || runStart + _run.Length != x)
                {
                    FlushRun(context, runStart, top, runColor, runStyle);
                    runStart = x;
                    runColor = color;
                    runStyle = style;
                }

                _run.Append(bytes.Length == 0 ? ' ' : (char)bytes[0]);
            }
            else
            {
                FlushRun(context, runStart, top, runColor, runStyle);
                if (bytes.Length > 0 && !cell.IsInvisible)
                {
                    DrawCell(context, Encoding.UTF8.GetString(bytes), style, x, cell.Width, top, color);
                }
            }

            DrawLines(context, cell, x, top, state.HoverLink != 0 && LinkAt(state, first + x) == state.HoverLink);
        }

        FlushRun(context, runStart, top, runColor, runStyle);
    }

    private void FlushRun(ID2D1DeviceContext* context, int start, float top, uint color, int style)
    {
        if (_run.Length == 0)
        {
            return;
        }

        var text = _run.ToString();
        _run.Clear();
        if (string.IsNullOrWhiteSpace(text))
        {
            return;
        }

        var layout = Layout(text, style, grid: true);
        SetColor(Packed(color));
        context->DrawTextLayout(new D2D_POINT_2F(PaddingX + start * CellWidth, top), layout.Layout, (ID2D1Brush*)_brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
    }

    // A wide or fallback character sits in the middle of its cells, or is squeezed into them, so it never pushes the
    // next column; box and block glyphs fill their cell so lines join.
    private void DrawCell(ID2D1DeviceContext* context, string text, int style, int x, int width, float top, uint color)
    {
        var layout = Layout(text, style, grid: false);
        var room = CellWidth * Math.Max(1, width);
        var left = PaddingX + x * CellWidth;
        var stretch = IsBoxOrBlock(text) || layout.Width > room;
        var scale = stretch && layout.Width > 0 ? room / layout.Width : 1;
        var offset = stretch ? 0 : (room - layout.Width) / 2;
        var transform = new D2D_MATRIX_3X2_F { _11 = scale, _22 = 1, _31 = left + offset, _32 = top };
        context->SetTransform(&transform);
        SetColor(Packed(color));
        context->DrawTextLayout(new D2D_POINT_2F(0, 0), layout.Layout, (ID2D1Brush*)_brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        var identity = new D2D_MATRIX_3X2_F { _11 = 1, _22 = 1 };
        context->SetTransform(&identity);
    }

    private void DrawLines(ID2D1DeviceContext* context, in TerminalFrameCell cell, int x, float top, bool hovered)
    {
        if (cell.IsInvisible)
        {
            return;
        }

        var left = PaddingX + x * CellWidth;
        var right = left + CellWidth * Math.Max(1, cell.Width);
        var thickness = Math.Max(1, (int)Math.Round(Scale)) / Scale;
        var lineColor = (cell.UnderlineColor & 0xFF) == 0 ? cell.Foreground : cell.UnderlineColor;
        if (cell.Underline != TerminalUnderline.None || hovered)
        {
            var under = top + Math.Min(CellHeight - thickness, _baseline + 2 * thickness);
            Fill(context, new D2D_RECT_F(left, under, right, under + thickness), Packed(lineColor));
            if (cell.Underline == TerminalUnderline.Twice)
            {
                var second = Math.Max(top, under - 2 * thickness);
                Fill(context, new D2D_RECT_F(left, second, right, second + thickness), Packed(lineColor));
            }
        }

        if (cell.IsStruckThrough)
        {
            var middle = top + CellHeight / 2;
            Fill(context, new D2D_RECT_F(left, middle, right, middle + thickness), Packed(cell.Foreground));
        }

        if (cell.IsOverlined)
        {
            Fill(context, new D2D_RECT_F(left, top, right, top + thickness), Packed(cell.Foreground));
        }
    }

    private void DrawCursor(ID2D1DeviceContext* context, in TerminalFrame frame, in DrawState state)
    {
        var x = frame.CursorX;
        var y = frame.CursorY;
        if (y >= frame.RowCount || x >= frame.Columns)
        {
            return;
        }

        var left = PaddingX + x * CellWidth;
        var top = PaddingY + y * CellHeight;
        if (state.Composition.Length > 0 && frame.CursorInViewport)
        {
            DrawComposition(context, state, left, top, frame.Foreground, frame.Background);
            return;
        }

        if (!frame.CursorVisible || !frame.CursorInViewport)
        {
            return;
        }

        var index = y * frame.Columns + x;
        var cell = index < frame.Cells.Length ? frame.Cells[index] : default;
        var width = Math.Max(1, cell.Width);
        var color = state.Palette.Cursor is { } own && !state.Palette.HighContrast
            ? Color(own)
            : (frame.CursorColor & 0xFF) != 0 ? Packed(frame.CursorColor) : Packed(frame.Foreground);
        var box = Cells(x, x + width, top);
        var thickness = Math.Max(1, (int)Math.Round(Scale)) / Scale;
        if (!state.Focused || frame.CursorStyle == TerminalCursorStyle.HollowBlock)
        {
            SetColor(color);
            var inset = new D2D_RECT_F(box.left + thickness / 2, box.top + thickness / 2, box.right - thickness / 2, box.bottom - thickness / 2);
            context->DrawRectangle(&inset, (ID2D1Brush*)_brush, thickness, null);
            return;
        }

        switch (frame.CursorStyle)
        {
            case TerminalCursorStyle.Bar:
                Fill(context, new D2D_RECT_F(box.left, box.top, box.left + 2 * thickness, box.bottom), color);
                break;
            case TerminalCursorStyle.Underline:
                Fill(context, new D2D_RECT_F(box.left, box.bottom - 2 * thickness, box.right, box.bottom), color);
                break;
            default:
                Fill(context, box, color);
                var bytes = frame.CellText(index);
                if (bytes.Length > 0 && !cell.IsInvisible)
                {
                    // The character under a block cursor takes the cell's background, so it stays readable.
                    var text = Encoding.UTF8.GetString(bytes);
                    if (cell.Width == 1 && text.Length == 1 && text[0] < 0x80)
                    {
                        var layout = Layout(text, StyleOf(cell), grid: true);
                        SetColor(Packed(cell.Background));
                        context->DrawTextLayout(new D2D_POINT_2F(left, top), layout.Layout, (ID2D1Brush*)_brush,
                            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                    }
                    else
                    {
                        DrawCell(context, text, StyleOf(cell), x, cell.Width, top, cell.Background);
                    }
                }

                break;
        }
    }

    // An input method's text, not in the terminal yet, over the cells from the cursor on with its own background.
    private void DrawComposition(ID2D1DeviceContext* context, in DrawState state, float left, float top, uint foreground, uint background)
    {
        var layout = Layout(state.Composition, 0, grid: false);
        var width = Math.Max(CellWidth, layout.Width);
        Fill(context, new D2D_RECT_F(left, top, left + width, top + CellHeight), Packed(background));
        SetColor(Packed(foreground));
        context->DrawTextLayout(new D2D_POINT_2F(left, top), layout.Layout, (ID2D1Brush*)_brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        var thickness = Math.Max(1, (int)Math.Round(Scale)) / Scale;
        Fill(context, new D2D_RECT_F(left, top + CellHeight - thickness, left + width, top + CellHeight), Packed(foreground));
    }

    // The width an input method's text takes, for its candidate window.
    public float CompositionWidth(string text) => text.Length == 0 ? 0 : Math.Max(CellWidth, Layout(text, 0, grid: false).Width);

    private CachedLayout Layout(string text, int style, bool grid)
    {
        var key = (text, grid ? style : style | 4);
        if (_layouts.TryGetValue(key, out var cached))
        {
            cached.LastFrame = _frame;
            return cached;
        }

        IDWriteTextLayout* layout;
        fixed (char* chars = text)
        {
            NativeCom.Check(_factory->CreateTextLayout(chars, (uint)text.Length, _formats[style & 3], 100_000, CellHeight, &layout));
        }

        var range = new DWRITE_TEXT_RANGE { startPosition = 0, length = (uint)text.Length };
        if (grid)
        {
            IDWriteTextLayout1* spaced;
            if (layout->QueryInterface(NativeCom.Iid<IDWriteTextLayout1>(), (void**)&spaced).SUCCEEDED)
            {
                spaced->SetCharacterSpacing(0, 0, CellWidth, range);
                spaced->Release();
            }
        }

        DWRITE_TEXT_METRICS metrics;
        layout->GetMetrics(&metrics);
        var entry = new CachedLayout(layout, metrics.widthIncludingTrailingWhitespace) { LastFrame = _frame };
        _layouts[key] = entry;
        return entry;
    }

    private void TrimLayouts()
    {
        if (_layouts.Count < CacheLimit)
        {
            return;
        }

        foreach (var (key, layout) in _layouts.Where(pair => pair.Value.LastFrame < _frame - 2).ToList())
        {
            layout.Layout->Release();
            _layouts.Remove(key);
        }
    }

    private void ClearLayouts()
    {
        foreach (var layout in _layouts.Values)
        {
            layout.Layout->Release();
        }

        _layouts.Clear();
    }

    private IDWriteTextFormat* CreateFormat(DWRITE_FONT_WEIGHT weight, DWRITE_FONT_STYLE style, float size)
    {
        IDWriteTextFormat* format;
        fixed (char* family = FamilyName)
        fixed (char* locale = "en-us")
        {
            NativeCom.Check(_factory->CreateTextFormat(family, null, weight, style, DWRITE_FONT_STRETCH_NORMAL, size, locale, &format));
        }

        format->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        if (_baseline > 0)
        {
            format->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, CellHeight, _baseline);
        }

        return format;
    }

    private static int StyleOf(in TerminalFrameCell cell) => (cell.IsBold ? 1 : 0) | (cell.IsItalic ? 2 : 0);

    private static uint LinkAt(in DrawState state, int index) =>
        (uint)index < (uint)state.Links.Length ? state.Links.Span[index] : 0;

    // Box drawing, block elements and the powerline separators, which must meet their neighbours.
    private static bool IsBoxOrBlock(string text) =>
        text.Length == 1 && text[0] is >= '─' and <= '▟' or >= '' and <= '';

    private D2D_RECT_F Cells(int from, int to, float top) =>
        new(PaddingX + from * CellWidth, top, PaddingX + to * CellWidth, top + CellHeight);

    private void Fill(ID2D1DeviceContext* context, D2D_RECT_F rect, DXGI_RGBA color)
    {
        SetColor(color);
        context->FillRectangle(&rect, (ID2D1Brush*)_brush);
    }

    private void SetColor(DXGI_RGBA color) => _brush->SetColor(&color);

    // 0xRRGGBBAA as the frame carries it; the frame's colors are opaque.
    private static DXGI_RGBA Packed(uint rgba) => new()
    {
        r = (byte)(rgba >> 24) / 255f,
        g = (byte)(rgba >> 16) / 255f,
        b = (byte)(rgba >> 8) / 255f,
        a = 1,
    };

    private static uint Pack(Color color) => (uint)color.R << 24 | (uint)color.G << 16 | (uint)color.B << 8 | 0xFF;

    private static DXGI_RGBA Color(Color color) => ThemeColors.ToD2D(color);

    private sealed class CachedLayout(IDWriteTextLayout* layout, float width)
    {
        public IDWriteTextLayout* Layout { get; } = layout;

        public float Width { get; } = width;

        public long LastFrame { get; set; }
    }
}
