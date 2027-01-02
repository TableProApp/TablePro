using System.IO.Compression;
using System.Text;

namespace TablePro.Interop.Tests;

public sealed class XlsxImportTests
{
    private static readonly TableName People = new(null, "people");

    [Fact]
    public async Task AWorksheetLandsInTheTableBySuggestedMapping()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var file = WriteSampleWorkbook(Path.GetDirectoryName(database.Path)!, "people.xlsx");
        using var import = await database.Session.OpenXlsxImportAsync(People, cancellationToken);

        var sheets = await import.ListSheetsAsync(file, cancellationToken);
        var preview = await import.PreviewAsync(file, XlsxOptions.Default, cancellationToken);
        var mapping = import.SuggestMapping(preview.Headers);
        var ready = Assert.IsType<CsvImportCheck.Ready>(
            await import.PlanAsync(file, XlsxOptions.Default, mapping, cancellationToken));
        var outcome = await import.RunAsync(ready, confirmed: false, cancellationToken);

        Assert.Equal(["People", "Notes"], sheets.Select(sheet => sheet.Name));
        Assert.Equal(["Name", "NOTE"], preview.Headers);
        Assert.Equal(["Linus", "kernel"], preview.Rows[0]);
        Assert.Equal([null, 0, 1], mapping);
        Assert.Equal(new CsvImportOutcome.Imported(2), outcome);

        using var run = database.Editor.Run("SELECT name FROM people ORDER BY id", cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        using var set = run.GetResultSet(0) ?? throw new InvalidOperationException("The read held no set.");
        Assert.Equal(
            ["Ada", "Grace", "Zoë 👋", "Linus", "Barbara"],
            Enumerable.Range(0, (int)set.RowCount).Select(row => set.GetCellText(row, 0)).ToArray());
    }

    [Fact]
    public async Task InvalidArchiveAndMissingSheetAreRefused()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var directory = Path.GetDirectoryName(database.Path)!;
        var invalid = Path.Combine(directory, "bad.xlsx");
        await File.WriteAllTextAsync(invalid, "not a workbook", cancellationToken);
        var valid = WriteSampleWorkbook(directory, "valid.xlsx");
        using var import = await database.Session.OpenXlsxImportAsync(People, cancellationToken);

        var bad = await Assert.ThrowsAsync<TableProException>(() => import.ListSheetsAsync(invalid, cancellationToken));
        var outOfRange = await Assert.ThrowsAsync<TableProException>(
            () => import.PreviewAsync(valid, new XlsxOptions(9, HasHeader: true, NullText: string.Empty), cancellationToken));

        Assert.Equal("import.xlsx_invalid", bad.Error.Code);
        Assert.Equal("import.xlsx_sheet_out_of_range", outOfRange.Error.Code);
    }

    private static string WriteSampleWorkbook(string directory, string name)
    {
        var path = Path.Combine(directory, name);
        using var stream = File.Create(path);
        using var archive = new ZipArchive(stream, ZipArchiveMode.Create);
        AddEntry(archive, "xl/workbook.xml",
            """<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="People" sheetId="1" r:id="rId1"/><sheet name="Notes" sheetId="2" r:id="rId2"/></sheets></workbook>""");
        AddEntry(archive, "xl/_rels/workbook.xml.rels",
            """<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="worksheets/sheet2.xml"/></Relationships>""");
        AddEntry(archive, "xl/sharedStrings.xml",
            """<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>Name</t></si><si><t>NOTE</t></si><si><t>Linus</t></si><si><t>kernel</t></si><si><t>Barbara</t></si></sst>""");
        AddEntry(archive, "xl/worksheets/sheet1.xml",
            """<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row><row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2" t="s"><v>3</v></c></row><row r="3"><c r="A3" t="s"><v>4</v></c></row></sheetData></worksheet>""");
        AddEntry(archive, "xl/worksheets/sheet2.xml",
            """<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>""");
        return path;
    }

    private static void AddEntry(ZipArchive archive, string name, string content)
    {
        var entry = archive.CreateEntry(name);
        using var writer = new StreamWriter(entry.Open(), Encoding.UTF8);
        writer.Write(content);
    }
}
