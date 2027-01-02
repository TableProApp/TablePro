using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class CsvNewTableFormTests
{
    [Fact]
    public void DerivesTableNameAndPreservesColumnEditsAcrossReads()
    {
        var form = new CsvNewTableForm("C:/data/sales_2027.tsv", "public");
        Assert.Equal("sales_2027", form.TableName);
        Assert.Equal(CsvDelimiter.Tab, form.Options.Delimiter);

        var first = form.Read(CsvDelimiter.Tab, hasHeader: true);
        var preview = new NewTablePreview(
            ["id", "amount"],
            [["1", "12.50"]],
            Truncated: false,
            [
                new NewTableColumnSpec(0, "id", "INTEGER", Nullable: false, PrimaryKey: false),
                new NewTableColumnSpec(1, "amount", "REAL", Nullable: false, PrimaryKey: false),
            ],
            ["INTEGER", "REAL", "TEXT"]);
        Assert.True(form.Show(first, preview));
        form.Columns[0].Name = "order_id";
        form.Columns[0].NameEdited = true;
        form.Columns[0].PrimaryKey = true;
        form.Columns[0].PrimaryKeyEdited = true;

        var reparsed = new NewTablePreview(
            ["raw_id", "total"],
            [["1", "12.50"]],
            Truncated: false,
            [
                new NewTableColumnSpec(0, "raw_id", "INTEGER", Nullable: false, PrimaryKey: false),
                new NewTableColumnSpec(1, "total", "TEXT", Nullable: true, PrimaryKey: false),
            ],
            ["INTEGER", "REAL", "TEXT"]);
        var second = form.Read(CsvDelimiter.Comma, hasHeader: true);
        Assert.False(form.Show(first, reparsed));
        Assert.True(form.Show(second, reparsed));
        Assert.Equal("order_id", form.Columns[0].Name);
        Assert.True(form.Columns[0].PrimaryKey);
        Assert.Equal("total", form.Columns[1].Name);
        Assert.Equal("TEXT", form.Columns[1].TypeName);
        Assert.True(form.Columns[1].Nullable);
        Assert.True(form.CanImport);
        Assert.Equal(2, form.IncludedSpecs().Count);
    }

    [Fact]
    public void RejectsDuplicateOrBlankNamesAndEmptyTableName()
    {
        var form = new CsvNewTableForm("items.csv", schema: null);
        var read = form.Read(CsvDelimiter.Comma, hasHeader: true);
        var preview = new NewTablePreview(
            ["a", "b"],
            [["1", "2"]],
            Truncated: false,
            [
                new NewTableColumnSpec(0, "a", "INTEGER", Nullable: false, PrimaryKey: false),
                new NewTableColumnSpec(1, "b", "INTEGER", Nullable: false, PrimaryKey: false),
            ],
            ["INTEGER", "TEXT"]);
        form.Show(read, preview);

        form.Columns[1].Name = "A";
        Assert.True(form.HasDuplicateColumnNames);
        Assert.False(form.CanImport);

        form.Columns[1].Name = "  ";
        Assert.True(form.HasBlankIncludedColumnName);
        Assert.False(form.CanImport);

        form.Columns[1].Name = "b";
        form.TableName = "";
        Assert.False(form.CanImport);

        form.TableName = "items";
        Assert.True(form.CanImport);
    }
}
