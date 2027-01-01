using TablePro.DataGrid.Model;

namespace TablePro.App.Model.Tests;

public sealed class CellValueTests
{
    [Fact]
    public void JsonIsLaidOutOneMemberPerLineKeepingEscapesAndNumbersAsStored()
    {
        const string stored = """{"name":"Zoë","n":1.50,"e":1E+2,"list":[1,{"a":null}],"empty":{},"arr":[],"t":true}""";

        Assert.Equal(
            """
            {
              "name": "Zoë",
              "n": 1.50,
              "e": 1E+2,
              "list": [
                1,
                {
                  "a": null
                }
              ],
              "empty": {},
              "arr": [],
              "t": true
            }
            """.ReplaceLineEndings("\n"),
            JsonText.Indent(stored)?.Text);
        Assert.Equal(("[\n  \"Zoë 👋\"\n]", false), JsonText.Indent("  [\"Zoë 👋\"]"));
    }

    [Fact]
    public void ALayoutPastItsLimitStopsThereButStillChecksTheRest()
    {
        var nested = string.Concat(Enumerable.Repeat("[", 40)) + string.Join(',', Enumerable.Repeat("1", 2_000))
            + string.Concat(Enumerable.Repeat("]", 40));

        var (laid, cut) = JsonText.Indent(nested, 10_000)!.Value;

        Assert.True(cut);
        Assert.Equal(10_000, laid.Length);
        Assert.Null(JsonText.Indent(nested + ",", 10_000));
        Assert.False(JsonText.Indent(nested)!.Value.Cut);
    }

    [Theory]
    [InlineData("{\"a\":")]
    [InlineData("42")]
    [InlineData("\"text\"")]
    [InlineData("{} x")]
    [InlineData("// note\n{}")]
    [InlineData("plain text")]
    public void TextThatIsNotOneObjectOrArrayHasNoJsonView(string text) => Assert.Null(JsonText.Indent(text));

    [Fact]
    public void BinaryShowsAndCopiesItsHexUpToItsLimitAndOnlyAWholeValueIsAPicture()
    {
        var small = new CellValue("body", null, false, new byte[] { 0xde, 0xad }, 2, IsDefault: false);
        var large = new CellValue("body", null, false, new byte[CellValue.MaximumHexBytes + 1], 40_000_000, IsDefault: false);

        Assert.Equal(("0xdead", false), small.Hex());
        Assert.Equal("0xdead", small.CopyText());
        Assert.True(small.IsWholeBinary);
        var (hex, cut) = large.Hex();
        Assert.True(cut);
        Assert.Equal(2 + (CellValue.MaximumHexBytes * 2), hex.Length);
        Assert.Equal(hex, large.CopyText());
        Assert.False(large.IsWholeBinary);
        Assert.False(small.IsNull);
        Assert.Null(small.Json());
    }

    [Fact]
    public void ABinaryValueDumpsAsOffsetHexAndText()
    {
        byte[] sample = [.. "Hello, TablePro!"u8, 0x00, 0x01, 0xff, 0x20, 0x7f, 0x7e];
        var value = new CellValue("body", null, false, sample, sample.Length, IsDefault: false);

        var (dump, cut) = value.Dump();

        Assert.False(cut);
        Assert.Equal(
            "00000000  48 65 6c 6c 6f 2c 20 54  61 62 6c 65 50 72 6f 21  |Hello, TablePro!|\n" +
            "00000010  00 01 ff 20 7f 7e                                 |... .~|",
            dump);
        Assert.Equal((string.Empty, false), new CellValue("body", null, false, Array.Empty<byte>(), 0, IsDefault: false).Dump());
    }

    [Fact]
    public void CopyTakesTheBytesTheDumpShowsAndBothStayWithinTheirLimit()
    {
        var value = new CellValue("body", null, false, new byte[1024 * 1024], 1024 * 1024, IsDefault: false);

        var (dump, cut) = value.Dump();

        Assert.True(cut);
        Assert.InRange(dump.Length, 1, CellValue.MaximumShownCharacters);
        Assert.Equal(dump.Split('\n').Length * 16, (value.CopyText()!.Length - 2) / 2);
    }

    [Fact]
    public void LongTextKeepsItsStartWithoutSplittingACharacterAndHasNoJsonLayout()
    {
        var text = "[" + new string('1', CellValue.MaximumShownCharacters - 2) + "👋" + "]";

        var value = CellValue.Of("note", text);

        Assert.True(value.TextCut);
        Assert.Equal(CellValue.MaximumShownCharacters - 1, value.Text!.Length);
        Assert.Equal(value.Text, value.CopyText());
        Assert.Null(value.Json());
        Assert.False(CellValue.Of("note", "[1]").TextCut);
        Assert.True(CellValue.Of("note", null).IsNull);
        Assert.False(new CellValue("note", null, false, null, 0, IsDefault: true).IsNull);
        Assert.False(new CellValue("note", null, false, null, 0, IsDefault: true).CanCopy);
    }

    [Fact]
    public void ACellTheAppHoldsReadsThroughTheGridsData()
    {
        var data = new TextGridData(["doc", "note"], [["{\"a\":1}", null]]);

        var doc = CellValue.Read(data, null, 0, 0)!;

        Assert.Equal(CellValue.Of("doc", "{\"a\":1}"), doc);
        Assert.Equal(("{\n  \"a\": 1\n}", false), doc.Json());
        Assert.True(CellValue.Read(data, null, 0, 1)!.IsNull);
        Assert.Null(CellValue.Read(data, null, 1, 0));
        Assert.Null(CellValue.Read(data, null, 0, 2));
    }

    [Fact]
    public void BinaryFileReadsWritesAndRefusesOversizedFiles()
    {
        var directory = Directory.CreateTempSubdirectory("tablepro-bin-").FullName;
        try
        {
            var path = Path.Combine(directory, "sample.bin");
            byte[] payload = [0xde, 0xad, 0xbe, 0xef];
            CellBinaryFile.Write(path, payload);

            var ok = Assert.IsType<BinaryFileRead.Ok>(CellBinaryFile.Read(path, maxBytes: 4));
            var tooLarge = Assert.IsType<BinaryFileRead.TooLarge>(CellBinaryFile.Read(path, maxBytes: 3));
            var missing = Assert.IsType<BinaryFileRead.Failed>(CellBinaryFile.Read(Path.Combine(directory, "missing.bin")));

            Assert.Equal(payload, ok.Bytes.ToArray());
            Assert.Equal(3, tooLarge.LimitBytes);
            Assert.NotEmpty(missing.Message);

            var emptyPath = Path.Combine(directory, "empty.bin");
            CellBinaryFile.Write(emptyPath, []);
            var empty = Assert.IsType<BinaryFileRead.Ok>(CellBinaryFile.Read(emptyPath, maxBytes: 4));
            Assert.Empty(empty.Bytes.ToArray());
        }
        finally
        {
            Directory.Delete(directory, recursive: true);
        }
    }

    [Fact]
    public void SavedCellRoundTripsBinaryEditsIncludingEmptyBytes()
    {
        var saved = SavedCell.From(new TablePro.Interop.CellEdit.Bytes(new byte[] { 0x0a, 0xff }));
        var empty = SavedCell.From(new TablePro.Interop.CellEdit.Bytes(Array.Empty<byte>()));

        var restored = Assert.IsType<TablePro.Interop.CellEdit.Bytes>(saved.ToEdit());
        var restoredEmpty = Assert.IsType<TablePro.Interop.CellEdit.Bytes>(empty.ToEdit());

        Assert.Equal("Bytes", saved.Kind);
        Assert.Equal("Cv8=", saved.Text);
        Assert.Equal(new byte[] { 0x0a, 0xff }, restored.Value.ToArray());
        Assert.Equal(string.Empty, empty.Text);
        Assert.Empty(restoredEmpty.Value.ToArray());
        Assert.Null(new SavedCell { Kind = "Bytes", Text = "not base64" }.ToEdit());
    }

    [Fact]
    public void AFileIsReplacedWholeAndAFailedSaveLeavesNothingBehind()
    {
        var directory = Directory.CreateTempSubdirectory("tablepro-bin-").FullName;
        try
        {
            var path = Path.Combine(directory, "photo.png");
            File.WriteAllBytes(path, [1, 2, 3, 4, 5]);

            CellBinaryFile.Write(path, [9]);

            Assert.Equal([9], File.ReadAllBytes(path));
            Assert.Equal([path], Directory.GetFileSystemEntries(directory));

            // A folder at the name takes the move no more than a file another program holds does.
            var taken = Path.Combine(directory, "taken.bin");
            Directory.CreateDirectory(taken);
            Assert.ThrowsAny<Exception>(() => CellBinaryFile.Write(taken, [9]));
            Assert.Equal([path, taken], Directory.GetFileSystemEntries(directory).Order(StringComparer.Ordinal));
        }
        finally
        {
            Directory.Delete(directory, recursive: true);
        }
    }

    [Theory]
    [InlineData("89504e470d0a1a0a0000000d", ".png")]
    [InlineData("ffd8ffe000104a464946", ".jpg")]
    [InlineData("474946383961", ".gif")]
    [InlineData("424d36000000000000003600", ".bmp")]
    [InlineData("49492a0008000000", ".tif")]
    [InlineData("4d4d002a00000008", ".tif")]
    [InlineData("00000100010010100000", ".ico")]
    [InlineData("524946462400000057454250", ".webp")]
    [InlineData("000000186674797068656963", ".heic")]
    [InlineData("0000001c6674797061766966", ".avif")]
    [InlineData("0000001c6674797069736f6d", ".bin")]
    [InlineData("424d2061207465787420", ".bin")]
    [InlineData("424d206120746578742061", ".bin")]
    [InlineData("424d2061207465787420616e64", ".bin")]
    [InlineData("0102", ".bin")]
    [InlineData("", ".bin")]
    public void ASavedFileIsNamedByTheFormatItHolds(string hex, string extension) =>
        Assert.Equal(extension, CellBinaryFile.Extension(Convert.FromHexString(hex)));
}
