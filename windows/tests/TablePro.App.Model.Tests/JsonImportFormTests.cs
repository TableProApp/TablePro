using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class JsonImportFormTests
{
    private static readonly ImportColumn[] Columns =
    [
        new("id", "INTEGER", Nullable: false, HasDefault: false, ServerFilled: true, TakesEmpty: false),
        new("name", "TEXT", Nullable: false, HasDefault: false, ServerFilled: false, TakesEmpty: true),
        new("note", "TEXT", Nullable: true, HasDefault: true, ServerFilled: false, TakesEmpty: true),
    ];

    [Theory]
    [InlineData("rows.json", JsonImportFormat.Array)]
    [InlineData("rows.JSON", JsonImportFormat.Array)]
    [InlineData("rows.jsonl", JsonImportFormat.Lines)]
    [InlineData("rows.ndjson", JsonImportFormat.Lines)]
    [InlineData("rows.NDJSON", JsonImportFormat.Lines)]
    public void FormatIsDetectedFromExtension(string path, JsonImportFormat expected) =>
        Assert.Equal(expected, JsonImportForm.FormatFor(path));

    [Fact]
    public void ShowMapsSuggestedFieldsNeverMapsServerFilledAndDropsStaleReads()
    {
        var form = new JsonImportForm(Columns, "people.json");
        var first = form.Read(JsonImportFormat.Array);
        var second = form.Read(JsonImportFormat.Lines);
        var preview = new JsonPreview(
            ["id", "name", "note"],
            [
                [new JsonCellPreview.Text("1"), new JsonCellPreview.Text("Ada"), JsonCellPreview.Null.Instance],
                [new JsonCellPreview.Text("2"), new JsonCellPreview.Text(""), JsonCellPreview.Missing.Instance],
            ],
            Truncated: false);

        Assert.False(form.Show(first, preview, [0, 1, 2]));
        Assert.True(form.Show(second, preview, [0, 1, 2]));
        Assert.Equal([null, 1, 2], form.Mapping);
        Assert.Equal(CsvImportState.Ready, form.State);
        Assert.True(form.CanImport);
        Assert.Equal(new JsonPreviewSummary(3, 2, false), form.Summary);
        Assert.Equal(CsvColumnNote.ServerFilled, form.Line(0).Note);
        Assert.Equal(
            [new CsvSample(CsvSampleKind.Text, "Ada"), new CsvSample(CsvSampleKind.Empty, string.Empty)],
            form.Line(1).Samples);
        Assert.Equal(
            [new CsvSample(CsvSampleKind.Null, string.Empty), new CsvSample(CsvSampleKind.Default, string.Empty)],
            form.Line(2).Samples);
    }

    [Fact]
    public void FailClearsMappingAndSurfacesReadError()
    {
        var form = new JsonImportForm(Columns, "bad.jsonl");
        var read = form.Read(JsonImportFormat.Lines);
        var error = new CoreError("import.json_malformed", ["import.json_malformed"], "bad json", null, null);

        Assert.True(form.Fail(read, error));
        Assert.Equal(CsvImportState.Failed, form.State);
        Assert.False(form.CanImport);
        Assert.Equal(error, form.ReadError);
        Assert.Empty(form.Fields);
        Assert.All(form.Mapping, mapped => Assert.Null(mapped));
    }
}
