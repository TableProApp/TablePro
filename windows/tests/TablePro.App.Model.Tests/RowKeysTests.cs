using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class RowKeysTests
{
    private static readonly string[] s_shown = ["a", "b", "c", "d"];

    [Fact]
    public void EveryPartOfAKeyTellsTwoRowsApart()
    {
        (string Tenant, string Id)[] rows = [("a", "1"), ("a", "2"), ("a1", "2")];

        var keys = RowKeys.Read(
            [Column("tenant", key: true), Column("name", key: false), Column("id", key: true)],
            rows.Length,
            (column, first, count) =>
            [
                .. rows[first..(first + count)].Select(row =>
                    new StoredValue(ValueKind.Text, column == 0 ? row.Tenant : row.Id)),
            ]);

        Assert.NotNull(keys);
        Assert.Equal(3, keys.Distinct().Count());
    }

    [Fact]
    public void ATableWithoutAKeyOrWithOneThatCannotBeReadHasNone()
    {
        Assert.Null(RowKeys.Read([Column("name", key: false)], 1, (_, _, _) => [new StoredValue(ValueKind.Text, "a")]));
        Assert.Null(RowKeys.Read(
            [Column("id", key: true)], 1, (_, _, _) => throw new TableProException(Errors.Of("ffi.row_out_of_range"))));
    }

    [Fact]
    public void ARangeThatStaysTogetherKeepsBothItsEnds()
    {
        var place = new GridPlace(null, AnchorRow: 1, FocusRow: 2, SelectionKind.Rows);

        Assert.Equal(
            place with { AnchorRow = 2, FocusRow = 3 }, RowKeys.Follow(place, s_shown, ["new", "a", "b", "c", "d"]));
        Assert.Equal(
            place with { AnchorRow = 1, FocusRow = 0 }, RowKeys.Follow(place, s_shown, ["c", "b", "a"]));
        Assert.Equal(
            place with { AnchorRow = 1, FocusRow = 1 }, RowKeys.Follow(place, s_shown, ["a", "c", "d"]));
    }

    // One range over them would take in rows nobody selected, which Delete would then delete.
    [Fact]
    public void RowsThatScatterLeaveOnlyTheFocusedOne()
    {
        var place = new GridPlace(null, AnchorRow: 0, FocusRow: 1, SelectionKind.Rows);

        Assert.Equal(place.FocusOnly(2), RowKeys.Follow(place, s_shown, ["a", "new", "b"]));
    }

    [Fact]
    public void ARowThatIsGoneLeavesTheSelectionAndTheViewWhereItWas()
    {
        var place = new GridPlace(FirstRow: 1, AnchorRow: 1, FocusRow: 1, SelectionKind.Cells);

        Assert.Equal(place.FocusOnly(1), RowKeys.Follow(place, s_shown, ["a", "c", "d"]));
    }

    [Fact]
    public void AViewAtTheTopStaysThereAndOneBelowItFollowsItsFirstRow()
    {
        var top = new GridPlace(null, AnchorRow: 0, FocusRow: 0, SelectionKind.Cells);

        Assert.Null(RowKeys.Follow(top, s_shown, ["new", "a", "b"]).FirstRow);
        Assert.Equal(3, RowKeys.Follow(top with { FirstRow = 2 }, s_shown, ["new", "a", "b", "c"]).FirstRow);
    }

    [Fact]
    public void EverySelectedRowStaysEveryRow()
    {
        var place = new GridPlace(null, AnchorRow: 0, FocusRow: 1, SelectionKind.All);

        Assert.Equal(place with { FocusRow = 2 }, RowKeys.Follow(place, s_shown, ["new", "a", "b"]));
    }

    private static EditColumn Column(string name, bool key) => new(
        name,
        Editable: true,
        EditableInNewRow: true,
        CellEdit.Null.Instance,
        Nullable: false,
        PrimaryKey: key,
        TakesEmpty: true,
        TakesDefault: false);
}
