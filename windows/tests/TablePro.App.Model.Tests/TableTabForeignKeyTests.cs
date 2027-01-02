using System.Globalization;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TableTabForeignKeyTests : IDisposable
{
    private static readonly TableName Country = new(null, "Country");

    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-labels-").FullName;
    private readonly FakeSession _session = new()
    {
        TableRows = 3,
        KeyTarget = new ForeignKeyTarget("fk_country", Country, "name", "Code"),
    };
    private readonly FakeTableView _view = new();
    private readonly ReferenceLabelMemory _labels;
    private readonly TableTab _tab;

    public TableTabForeignKeyTests()
    {
        _labels = new ReferenceLabelMemory(Path.Combine(_directory, "reference-labels.json"));
        _tab = new TableTab(
            _session,
            _view,
            new FakeResults(),
            new TableName(null, "Artist"),
            ObjectKind.Table,
            () => new AppSettings(),
            referenceLabels: _labels.For(() => "id:a", "shop"));
        _view.Tab = _tab;
    }

    private FakeTableEditor Editor => _session.TableEditor;

    public void Dispose() => Directory.Delete(_directory, recursive: true);

    private PickedCell Cell(int row) => Assert.IsType<PickedCell>(_tab.CellAt(row, 1));

    private string Shown(int row)
    {
        Assert.Null(_tab.StartEdit(row, 1, out var text));
        return text;
    }

    // The rows the next read brings, by their key.
    private void Keys(params int[] keys) => Editor.Values = (row, column) => column == 0
        ? new StoredValue(ValueKind.Integer, keys[(int)row].ToString(CultureInfo.InvariantCulture))
        : new StoredValue(ValueKind.Text, FakeTableEditor.Stored(row, column));

    [Fact]
    public async Task APickerOpensOnlyOnAColumnASingleKeyFills()
    {
        await _tab.RunAsync();

        Assert.Null(_tab.OpenForeignKeyPicker(0, 0, "1"));
        using var picker = Assert.IsType<ForeignKeyPicker>(_tab.OpenForeignKeyPicker(0, 1, "VN"));
        await picker.Start();
        Assert.Equal(("name", string.Empty, null), Assert.Single(_session.Lookups));

        _session.KeyTarget = null;
        Assert.Null(_tab.OpenForeignKeyPicker(0, 1, "VN"));
    }

    [Fact]
    public async Task TheColumnsChosenAreRememberedForTheTablePointedAt()
    {
        await _tab.RunAsync();
        using (var picker = _tab.OpenForeignKeyPicker(0, 1, "VN")!)
        {
            await picker.Start();
            await picker.ShowOnlyKeysAsync();
        }

        Assert.Equal([], _labels.Recall("id:a", "shop", Country)!);
        using var again = _tab.OpenForeignKeyPicker(1, 1, "VN")!;
        await again.Start();
        Assert.Equal([], _session.Lookups[^1].Labels!);
    }

    [Fact]
    public async Task APickIsWrittenToItsCellOnThePageItOpenedOn()
    {
        await _tab.RunAsync();

        Assert.Null(await _tab.CommitPickAsync(Cell(1), new CellEdit.Text("VN")));

        Assert.Equal("VN", Shown(1));
        Assert.Equal("r0c1", Shown(0));
    }

    [Fact]
    public async Task APickFollowsItsRowThroughARefresh()
    {
        Keys(10, 20, 30);
        await _tab.RunAsync();
        var cell = Cell(1);

        Keys(20, 30, 10);
        await _tab.RefreshAsync();

        Assert.Null(await _tab.CommitPickAsync(cell, new CellEdit.Text("VN")));
        Assert.Equal("VN", Shown(0));
        Assert.Equal("r1c1", Shown(1));
    }

    [Fact]
    public async Task APickWaitsForThePageOnItsWay()
    {
        Keys(10, 20, 30);
        await _tab.RunAsync();
        var cell = Cell(1);
        var gate = new Gate();
        _session.Querying = gate;
        Keys(30, 10, 20);
        var refresh = _tab.RefreshAsync();
        await gate.Reached;

        var commit = _tab.CommitPickAsync(cell, new CellEdit.Text("VN"));
        Assert.False(commit.IsCompleted);
        gate.Open();
        await refresh;

        Assert.Null(await commit);
        Assert.Equal("VN", Shown(2));
    }

    [Fact]
    public async Task APickWhoseRowLeftThePageWritesNothingAndSaysSo()
    {
        Keys(10, 20, 30);
        await _tab.RunAsync();
        var cell = Cell(1);

        Keys(40, 50, 60);
        await _tab.RefreshAsync();

        Assert.Equal(EditRefusal.RowGone.Instance, await _tab.CommitPickAsync(cell, new CellEdit.Text("VN")));
        Assert.False(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task APickWithTwoRowsUnderItsKeyWritesNeither()
    {
        Keys(10, 20, 30);
        await _tab.RunAsync();
        var cell = Cell(1);

        Keys(20, 20, 30);
        await _tab.RefreshAsync();

        Assert.Equal(EditRefusal.RowGone.Instance, await _tab.CommitPickAsync(cell, new CellEdit.Text("VN")));
        Assert.False(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task ANewRowTakesAPickUntilThePageIsReadAgain()
    {
        await _tab.RunAsync();
        Assert.Null(_tab.AddRow(out var added));
        var cell = Cell(added);

        Assert.Null(await _tab.CommitPickAsync(cell, CellEdit.Null.Instance));
        await _tab.DiscardAsync();
        await _tab.RefreshAsync();

        Assert.Equal(EditRefusal.RowGone.Instance, await _tab.CommitPickAsync(cell, new CellEdit.Text("VN")));
        Assert.False(_tab.HasUnsavedChanges);
    }
}
