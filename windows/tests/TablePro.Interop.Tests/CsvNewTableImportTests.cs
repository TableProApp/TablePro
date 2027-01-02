namespace TablePro.Interop.Tests;

public sealed class CsvNewTableImportTests
{
    [Fact]
    public async Task CreatesTableWithInferredTypesAndImportsRows()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var file = await WriteAsync(
            database,
            "products.csv",
            "id,name,price,in_stock\n1,Widget,9.50,true\n2,Gadget,12,false\n",
            cancellationToken);
        using var import = database.Session.OpenCsvNewTableImport();

        var preview = await import.PreviewAsync(file, CsvOptions.Default, cancellationToken);
        var columns = preview.Columns
            .Select(col => col.Field == 0 ? col with { PrimaryKey = true, Nullable = false } : col)
            .ToList();
        var check = await import.PlanAsync(file, schema: null, "products", CsvOptions.Default, columns, cancellationToken);
        var ready = Assert.IsType<CsvNewTableCheck.Ready>(check);
        var outcome = await import.RunAsync(ready, confirmed: false, cancellationToken);
        var again = await Assert.ThrowsAsync<TableProException>(() => import.RunAsync(ready, confirmed: false, cancellationToken));

        Assert.Equal(["id", "name", "price", "in_stock"], preview.Columns.Select(col => col.Name));
        Assert.Equal(2, ready.Rows);
        Assert.Equal(new CsvNewTableOutcome.Imported(2, TableCreated: true), outcome);
        Assert.Equal("import.not_planned", again.Error.Code);
        Assert.Equal(
            ["Widget", "Gadget"],
            await ReadAsync(database, "SELECT name FROM products ORDER BY id", cancellationToken));
    }

    [Fact]
    public async Task ReportsTableCreatedWhenRowInsertFails()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var file = await WriteAsync(
            database,
            "dupes.csv",
            "id,name\n1,First\n1,Second\n",
            cancellationToken);
        using var import = database.Session.OpenCsvNewTableImport();

        var preview = await import.PreviewAsync(file, CsvOptions.Default, cancellationToken);
        var columns = preview.Columns
            .Select(col => col.Field == 0 ? col with { PrimaryKey = true, Nullable = false } : col)
            .ToList();
        var ready = Assert.IsType<CsvNewTableCheck.Ready>(
            await import.PlanAsync(file, schema: null, "dupes", CsvOptions.Default, columns, cancellationToken));
        var outcome = await import.RunAsync(ready, confirmed: false, cancellationToken);

        var rolledBack = Assert.IsType<CsvNewTableOutcome.RolledBack>(outcome);
        Assert.True(rolledBack.TableCreated);
        Assert.Equal(new LineSpan(2, 3), rolledBack.Lines);
        Assert.Empty(await ReadAsync(database, "SELECT id FROM dupes", cancellationToken));
    }

    [Fact]
    public async Task RejectsBadCellAndDuplicateColumns()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        await using var database = await SqliteDatabase.CreateAsync();
        var file = await WriteAsync(database, "bad.csv", "id,name\n1,Ada\nnope,Grace\n", cancellationToken);
        using var import = database.Session.OpenCsvNewTableImport();

        var preview = await import.PreviewAsync(file, CsvOptions.Default, cancellationToken);
        var typedColumns = preview.Columns
            .Select(col => col.Field == 0 ? col with { TypeName = "INTEGER" } : col)
            .ToList();
        var duplicate = await Assert.ThrowsAsync<TableProException>(() => import.PlanAsync(
            file,
            schema: null,
            "bad_table",
            CsvOptions.Default,
            [preview.Columns[0], preview.Columns[0]],
            cancellationToken));
        var bad = await import.PlanAsync(file, schema: null, "bad_table", CsvOptions.Default, typedColumns, cancellationToken);

        Assert.Equal("TEXT", preview.Columns[0].TypeName);
        Assert.Equal("import.duplicate_column", duplicate.Error.Code);
        var fault = Assert.IsType<CsvNewTableCheck.RowRefused>(bad).Fault;
        Assert.Equal((3L, "id", "nope"), (fault.Line, fault.Column, fault.Text));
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
