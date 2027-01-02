namespace TablePro.Interop.Tests;

public sealed class JsonImportTests
{
    private static readonly TableName People = new(null, "people");

    [Fact]
    public async Task JsonArrayLandsInTableAndPreservesEmptyStringNullAndMissingKeys()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var json = """
            [
              {"Name": "Linus", "NOTE": "kernel"},
              {"Name": "Barbara", "NOTE": ""},
              {"Name": "Ken", "NOTE": null},
              {"Name": "Dennis"}
            ]
            """;
        var file = await WriteAsync(database, "people.json", json, cancellationToken);
        using var import = await database.Session.OpenJsonImportAsync(People, cancellationToken);

        var preview = await import.PreviewAsync(file, JsonImportFormat.Array, cancellationToken);
        var mapping = import.SuggestMapping(preview.Headers);
        var check = await import.PlanAsync(file, JsonImportFormat.Array, mapping, cancellationToken);
        var ready = Assert.IsType<CsvImportCheck.Ready>(check);
        var outcome = await import.RunAsync(ready, confirmed: false, cancellationToken);
        var again = await Assert.ThrowsAsync<TableProException>(() => import.RunAsync(ready, confirmed: false, cancellationToken));

        Assert.Equal(["Name", "NOTE"], preview.Headers);
        Assert.Equal(new JsonCellPreview.Text("Linus"), preview.Rows[0][0]);
        Assert.Equal(new JsonCellPreview.Text(""), preview.Rows[1][1]);
        Assert.Same(JsonCellPreview.Null.Instance, preview.Rows[2][1]);
        Assert.Same(JsonCellPreview.Missing.Instance, preview.Rows[3][1]);
        Assert.False(preview.Truncated);
        Assert.Equal([null, 0, 1], mapping);
        Assert.Equal(4, ready.Rows);
        Assert.Equal(new CsvImportOutcome.Imported(4), outcome);
        Assert.Equal("import.not_planned", again.Error.Code);
        Assert.Equal(
            "",
            (await ReadAsync(database, "SELECT note FROM people WHERE name = 'Barbara'", cancellationToken))[0]);
        Assert.Null((await ReadAsync(database, "SELECT note FROM people WHERE name = 'Ken'", cancellationToken))[0]);
        Assert.Null((await ReadAsync(database, "SELECT note FROM people WHERE name = 'Dennis'", cancellationToken))[0]);
    }

    [Fact]
    public async Task JsonLinesSkipsBlankLinesAndReportsExactLineNumbersOnFailure()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var jsonl = "\n{\"id\": 10, \"name\": \"Linus\"}\n\n{\"id\": 1, \"name\": \"Taken\"}\n";
        var file = await WriteAsync(database, "clash.jsonl", jsonl, cancellationToken);
        using var import = await database.Session.OpenJsonImportAsync(People, cancellationToken);

        var preview = await import.PreviewAsync(file, JsonImportFormat.Lines, cancellationToken);
        var ready = Assert.IsType<CsvImportCheck.Ready>(
            await import.PlanAsync(file, JsonImportFormat.Lines, [0, 1, null], cancellationToken));
        var outcome = await import.RunAsync(ready, confirmed: false, cancellationToken);

        Assert.Equal(["id", "name"], preview.Headers);
        var rolledBack = Assert.IsType<CsvImportOutcome.RolledBack>(outcome);
        Assert.Equal(new LineSpan(2, 4), rolledBack.Lines);
        Assert.Equal(SqliteDatabase.PeopleRows, (await ReadAsync(database, "SELECT id FROM people", cancellationToken)).Count);
    }

    [Fact]
    public async Task InvalidFieldTypeNamesItsJsonLinesNumber()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var jsonl = "{\"id\": 7, \"name\": \"Ada\"}\n\n{\"id\": \"seven\", \"name\": \"Grace\"}\n";
        var file = await WriteAsync(database, "bad.jsonl", jsonl, cancellationToken);
        using var import = await database.Session.OpenJsonImportAsync(People, cancellationToken);

        var check = await import.PlanAsync(file, JsonImportFormat.Lines, [0, 1, null], cancellationToken);
        var fault = Assert.IsType<CsvImportCheck.RowRefused>(check).Fault;
        Assert.Equal((3L, "id", "seven"), (fault.Line, fault.Column, fault.Text));
        Assert.StartsWith("edit.", fault.Reason, StringComparison.Ordinal);
    }

    [Fact]
    public async Task WrongShapeAndEmptyArrayAreReportedClearly()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var notArray = await WriteAsync(database, "object.json", "{\"id\": 1}", cancellationToken);
        var emptyArray = await WriteAsync(database, "empty.json", "[]", cancellationToken);
        using var import = await database.Session.OpenJsonImportAsync(People, cancellationToken);

        var error = await Assert.ThrowsAsync<TableProException>(
            () => import.PreviewAsync(notArray, JsonImportFormat.Array, cancellationToken));
        var empty = await import.PlanAsync(emptyArray, JsonImportFormat.Array, [0, 1, null], cancellationToken);

        Assert.Equal("import.json_expected_array", error.Error.Code);
        Assert.Same(CsvImportCheck.Empty.Instance, empty);
    }

    private static async Task<string> WriteAsync(
        SqliteDatabase database,
        string name,
        string text,
        CancellationToken cancellationToken)
    {
        var path = Path.Combine(Path.GetDirectoryName(database.Path)!, name);
        await File.WriteAllTextAsync(path, text, cancellationToken);
        return path;
    }

    private static async Task<List<string?>> ReadAsync(SqliteDatabase database, string sql, CancellationToken cancellationToken)
    {
        using var run = database.Editor.Run(sql, cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        using var set = run.GetResultSet(0) ?? throw new InvalidOperationException("The read held no set.");
        return [.. Enumerable.Range(0, (int)set.RowCount).Select(row => set.GetCellText(row, 0))];
    }
}
