using System.Text;
using System.Text.Json;
using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model;

// One cell as the value viewer shows it, read only as far as the viewer goes, since a cell can hold far more than
// the app should copy: the text's start, or a binary value's first bytes and its length. Neither is set for NULL.
public sealed record CellValue(string Column, string? Text, bool TextCut, ReadOnlyMemory<byte>? Bytes, long ByteLength,
    bool IsDefault)
{
    // A TextBox lays out all it holds, so the viewer shows a long value's start.
    public const int MaximumShownCharacters = 1_000_000;

    // A dump writes 79 characters for 16 bytes, so this many stay under MaximumShownCharacters.
    public const int MaximumHexBytes = 192 * 1024;

    // A picture is decoded only when read whole, so this bounds what a binary cell copies into the app.
    public const int MaximumPictureBytes = 16 * 1024 * 1024;

    public bool IsNull => Text is null && Bytes is null && !IsDefault;

    // A binary value read whole, which a picture needs.
    public bool IsWholeBinary => Bytes is { } bytes && bytes.Length == ByteLength;

    // The grid's text with its pending edit, and the server's value otherwise. A deleted row still shows what it
    // holds; a new row and a changed cell show the text typed. A caller that only asks what kind of value it is reads
    // less of it.
    public static CellValue? Read(
        IGridData data,
        ResultSet? rows,
        int row,
        int column,
        int maxCharacters = MaximumShownCharacters,
        long maxBytes = MaximumPictureBytes,
        CellEdit? pendingEdit = null)
    {
        ArgumentNullException.ThrowIfNull(data);
        if (row < 0 || row >= data.RowCount || column < 0 || column >= data.ColumnCount)
        {
            return null;
        }

        using var reader = data.OpenReader();
        var block = new CellBlock();
        reader.Read(row, 1, column, 1, 1, block);
        var state = block.Get(row, column).State;
        if ((state & CellState.Missing) != 0)
        {
            return null;
        }

        var name = data.GetColumnName(column);
        if ((state & CellState.Default) != 0)
        {
            return new CellValue(name, null, false, null, 0, IsDefault: true);
        }

        var pending = (state & (CellState.Modified | CellState.Inserted)) != 0;
        if (pending && pendingEdit is CellEdit.Bytes pendingBytes)
        {
            return new CellValue(name, null, false, pendingBytes.Value, pendingBytes.Value.Length, IsDefault: false);
        }

        if (pending || rows is null || row >= rows.RowCount)
        {
            // Text the user typed, or text the app holds itself, is in memory already.
            return Of(name, reader.ReadWhole(row, column));
        }

        // The grid's column is a display position where a table tab's layout moved or hid columns; the set's is not.
        var source = data is EditedGridData edited ? edited.DataColumn(column) : column;
        if (rows.GetCellBytes(row, source, maxBytes) is { } binary)
        {
            return new CellValue(name, null, false, binary.Bytes, binary.Length, IsDefault: false);
        }

        return rows.GetCellTextHead(row, source, maxCharacters) is { } head
            ? new CellValue(name, head.Text, head.Cut, null, 0, IsDefault: false)
            : new CellValue(name, null, false, null, 0, IsDefault: false);
    }

    public static CellValue Of(string column, string? text)
    {
        ArgumentNullException.ThrowIfNull(column);
        if (text is not { Length: > MaximumShownCharacters })
        {
            return new CellValue(column, text, false, null, 0, IsDefault: false);
        }

        var end = char.IsHighSurrogate(text[MaximumShownCharacters - 1]) ? MaximumShownCharacters - 1 : MaximumShownCharacters;
        return new CellValue(column, text[..end], true, null, 0, IsDefault: false);
    }

    public bool CanCopy => Text is not null || Bytes is not null;

    // The viewer shows only a start of a long value, so that start is what Copy takes, never more than was read. A
    // binary value copies as the 0x hex the grid shows, which other tools read and a dump's columns get in the way of.
    public string? CopyText() => Bytes is not null ? Hex().Text : Text;

    // The 0x form of the first MaximumHexBytes, the way the grid shows a binary value.
    public (string Text, bool Cut) Hex()
    {
        if (Bytes is not { } bytes)
        {
            return (string.Empty, false);
        }

        var shown = HexBytes(bytes);
        return ("0x" + Convert.ToHexStringLower(shown), shown.Length < ByteLength);
    }

    // The same bytes as Hex, in the core's columns.
    public (string Text, bool Cut) Dump()
    {
        if (Bytes is not { } bytes)
        {
            return (string.Empty, false);
        }

        var shown = HexBytes(bytes);
        return (HexDump.Format(shown), shown.Length < ByteLength);
    }

    private static ReadOnlySpan<byte> HexBytes(ReadOnlyMemory<byte> bytes) =>
        bytes.Span[..Math.Min(bytes.Length, MaximumHexBytes)];

    // A text cut short is not one JSON value, so only a whole text has a JSON layout.
    public (string Text, bool Cut)? Json() => Text is { } text && !TextCut ? JsonText.Indent(text, MaximumShownCharacters) : null;
}

// JSON laid out one member per line, token by token from the reader's raw spans, so each string keeps the escapes
// it was stored with and each number its digits; a serializer would escape non-ASCII text and could reformat numbers.
public static class JsonText
{
    public const int MaximumCharacters = 4_000_000;

    private const int IndentWidth = 2;

    // Only an object or an array, read whole as one JSON value; anything else is null. Nesting can make the layout
    // many times the text, so past maxCharacters the rest is only checked, not laid out.
    public static (string Text, bool Cut)? Indent(string text, int maxCharacters = int.MaxValue)
    {
        ArgumentNullException.ThrowIfNull(text);
        var trimmed = text.AsSpan().TrimStart();
        if (text.Length > MaximumCharacters || trimmed.IsEmpty || (trimmed[0] != '{' && trimmed[0] != '['))
        {
            return null;
        }

        var utf8 = Encoding.UTF8.GetBytes(text);
        var reader = new Utf8JsonReader(utf8, new JsonReaderOptions { MaxDepth = 512 });
        var output = new StringBuilder(Math.Min(maxCharacters, text.Length + (text.Length / 2)));
        var open = new Stack<bool>();
        var afterName = false;
        var cut = false;
        try
        {
            while (reader.Read())
            {
                if (cut || output.Length > maxCharacters)
                {
                    cut = true;
                    continue;
                }

                switch (reader.TokenType)
                {
                    case JsonTokenType.StartObject or JsonTokenType.StartArray:
                        BeginItem(output, open, ref afterName);
                        output.Append(reader.TokenType == JsonTokenType.StartObject ? '{' : '[');
                        open.Push(false);
                        break;
                    case JsonTokenType.EndObject or JsonTokenType.EndArray:
                        if (open.Pop())
                        {
                            NewLine(output, open.Count);
                        }

                        output.Append(reader.TokenType == JsonTokenType.EndObject ? '}' : ']');
                        break;
                    case JsonTokenType.PropertyName:
                        BeginItem(output, open, ref afterName);
                        output.Append('"').Append(Encoding.UTF8.GetString(reader.ValueSpan)).Append("\": ");
                        afterName = true;
                        break;
                    case JsonTokenType.String:
                        BeginItem(output, open, ref afterName);
                        output.Append('"').Append(Encoding.UTF8.GetString(reader.ValueSpan)).Append('"');
                        break;
                    default:
                        BeginItem(output, open, ref afterName);
                        output.Append(Encoding.UTF8.GetString(reader.ValueSpan));
                        break;
                }
            }
        }
        catch (JsonException)
        {
            return null;
        }

        return cut ? (output.ToString(0, Math.Min(output.Length, maxCharacters)), true) : (output.ToString(), false);
    }

    private static void BeginItem(StringBuilder output, Stack<bool> open, ref bool afterName)
    {
        if (afterName)
        {
            afterName = false;
            return;
        }

        if (open.Count == 0)
        {
            return;
        }

        if (open.Pop())
        {
            output.Append(',');
        }

        open.Push(true);
        NewLine(output, open.Count);
    }

    private static void NewLine(StringBuilder output, int depth) => output.Append('\n').Append(' ', depth * IndentWidth);
}

public abstract record BinaryFileRead
{
    private BinaryFileRead()
    {
    }

    public sealed record Ok(ReadOnlyMemory<byte> Bytes) : BinaryFileRead;

    public sealed record TooLarge(long LimitBytes) : BinaryFileRead;

    public sealed record Failed(string Message) : BinaryFileRead;
}

// Bounded read and whole-byte write for binary cell files chosen in the value viewer.
public static class CellBinaryFile
{
    public static BinaryFileRead Read(string path, int maxBytes = CellValue.MaximumPictureBytes)
    {
        ArgumentNullException.ThrowIfNull(path);
        ArgumentOutOfRangeException.ThrowIfNegative(maxBytes);
        try
        {
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            if (stream.Length > maxBytes)
            {
                return new BinaryFileRead.TooLarge(maxBytes);
            }

            using var buffer = new MemoryStream(capacity: (int)stream.Length);
            var chunkSize = maxBytes == int.MaxValue ? 81920 : Math.Min(81920, maxBytes + 1);
            var chunk = new byte[chunkSize];
            long total = 0;
            int count;
            while ((count = stream.Read(chunk, 0, chunk.Length)) > 0)
            {
                total += count;
                if (total > maxBytes)
                {
                    return new BinaryFileRead.TooLarge(maxBytes);
                }

                buffer.Write(chunk, 0, count);
            }

            return new BinaryFileRead.Ok(buffer.ToArray());
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or NotSupportedException)
        {
            return new BinaryFileRead.Failed(error.Message);
        }
    }

    public static void Write(string path, ReadOnlySpan<byte> bytes)
    {
        ArgumentNullException.ThrowIfNull(path);
        using var stream = new FileStream(path, FileMode.Create, FileAccess.Write, FileShare.None);
        stream.Write(bytes);
    }
}
