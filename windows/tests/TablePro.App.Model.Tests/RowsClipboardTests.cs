using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class RowsClipboardTests
{
    private readonly FakeSession _session = new() { TableRows = 3, Script = _ => FakeRun.Rows(3) };
    private readonly FakeTableView _view = new();
    private readonly FakeResults _results = new();
    private readonly TableTab _tab;

    public RowsClipboardTests()
    {
        _tab = new TableTab(
            _session,
            _view,
            _results,
            new TableName(null, "Artist"),
            ObjectKind.Table,
            () => new AppSettings());
        _view.Tab = _tab;
    }

    private FakeTableEditor Editor => _session.TableEditor;

    private static Func<Task<(PasteSource? Source, PasteOutcome? Ended)>> Clipboard(PasteSource source) =>
        () => Task.FromResult<(PasteSource?, PasteOutcome?)>((source, null));

    [Fact]
    public async Task CopyAsGoesThroughTheEditorWithTheRowsAndColumnsGiven()
    {
        await _tab.RunAsync();

        var csv = _tab.CopyAs(CopyAs.CsvWithHeaders, [0, 1], [1], 1)!.Render();
        var insert = _tab.CopyAs(CopyAs.Insert, [2], [0, 1], 1)!.Render();
        var inClause = _tab.CopyAs(CopyAs.InClause, [0, 2], [0, 1], 1)!.Render();

        Assert.Equal("CsvWithHeaders", csv.Text);
        Assert.Equal("INSERT", insert.Text);
        Assert.Equal("IN", inClause.Text);
        Assert.Equal((GridCopyFormat?)GridCopyFormat.CsvWithHeaders, Editor.CopiesAsked[0].Format);
        Assert.Equal([0L, 1L], Editor.CopiesAsked[0].Places);
        Assert.Equal([1], Editor.CopiesAsked[0].Columns);
        Assert.Equal([0L, 2L], Editor.CopiesAsked[2].Places);
        Assert.Equal([1], Editor.CopiesAsked[2].Columns);
    }

    [Fact]
    public async Task InsertNeedsATableAndAnInListAnEngineThatReadsSql()
    {
        await _tab.RunAsync();
        Editor.CopiesInserts = false;
        _session.SpeaksSql = false;

        Assert.False(_tab.CanCopyAs(CopyAs.Insert));
        Assert.False(_tab.CanCopyAs(CopyAs.InClause));
        Assert.True(_tab.CanCopyAs(CopyAs.Json));
        Assert.Null(_tab.CopyAs(CopyAs.Insert, [0], [0, 1], 1));
        Assert.Null(_tab.CopyAs(CopyAs.InClause, [0], [0, 1], 1));
        Assert.Null(_tab.CopyAs(CopyAs.Json, [], [0, 1], 1));
    }

    [Fact]
    public async Task ACopyMadeBeforeAnEditNoLongerNamesTheRowsShown()
    {
        await _tab.RunAsync();
        var pending = _tab.CopyAs(CopyAs.Json, [0], [1], 1)!;
        pending.Render();

        Assert.True(pending.IsCurrent());
        Assert.Null(_tab.CommitEdit(0, 1, "Accept II"));
        Assert.False(pending.IsCurrent());
    }

    [Fact]
    public async Task AValueReadWhileTheRowsChangedIsNotPutInACell()
    {
        await _tab.RunAsync();
        using var reading = new ManualResetEventSlim();
        Editor.Pastes = (_, _, _) =>
        {
            reading.Wait(TestContext.Current.CancellationToken);
            return new PasteRead.Value("Accept II");
        };

        var paste = _tab.PasteAsync(Clipboard(new PasteSource.Text("Accept II")), new PasteTarget(1, 1, [1]));
        Assert.Null(_tab.AddRow(out _));
        reading.Set();

        Assert.Equal(PasteOutcome.Changed.Instance, await paste);
        Assert.Null(_tab.Edits!.GetCell(1, 1));
    }

    [Fact]
    public async Task AnEditWhileTheClipboardIsReadKeepsTheValueOutOfTheCellAskedFor()
    {
        await _tab.RunAsync();
        Editor.Pastes = (_, _, _) => new PasteRead.Value("Accept II");

        var outcome = await _tab.PasteAsync(
            () =>
            {
                Assert.Null(_tab.AddRow(out _));
                return Task.FromResult<(PasteSource?, PasteOutcome?)>((new PasteSource.Text("Accept II"), null));
            },
            new PasteTarget(1, 1, [1]));

        Assert.Equal(PasteOutcome.Changed.Instance, outcome);
        Assert.Null(_tab.Edits!.GetCell(1, 1));
    }

    [Fact]
    public async Task AClipboardThatDoesNotAnswerEndsThePasteBeforeTheCoreReadsIt()
    {
        await _tab.RunAsync();

        var outcome = await _tab.PasteAsync(
            () => Task.FromResult<(PasteSource?, PasteOutcome?)>((null, PasteOutcome.Failed.Instance)),
            new PasteTarget(0, 1, [1]));

        Assert.Equal(PasteOutcome.Failed.Instance, outcome);
        Assert.Empty(Editor.PasteReads);
    }

    [Fact]
    public async Task APlainCopysCellsNameTheColumnsWhenTheCopyHasHeaders()
    {
        await _tab.RunAsync();

        var cells = _tab.CopyCells([0], [0, 1], withHeaders: true)!();
        _tab.CopyCells([1], [1], withHeaders: false)!();

        Assert.NotNull(cells);
        Assert.Equal((GridCopyFormat?)GridCopyFormat.TsvWithHeaders, Editor.CopiesAsked[0].Format);
        Assert.Equal((GridCopyFormat?)GridCopyFormat.Tsv, Editor.CopiesAsked[1].Format);
    }

    [Fact]
    public async Task PastedRowsAreNewRowsAfterThePageInOneStep()
    {
        await _tab.RunAsync();
        var pasted = new FakePastedRows("Hopper", "Turing") { Skipped = 1 };
        Editor.Pastes = (_, _, _) => new PasteRead.Rows(pasted);

        var outcome = await _tab.PasteAsync(Clipboard(new PasteSource.Text("Hopper\nTuring")), new PasteTarget(0, 1, [1]));

        Assert.Equal(new PasteOutcome.Pasted(3, 2, 1), outcome);
        Assert.Equal(2, _tab.Edits!.AddedRows);
        Assert.True(_tab.HasUnsavedChanges);
        var read = Assert.Single(Editor.PasteReads);
        Assert.Equal([1], read.InOrder);
        Assert.True(read.AtCell);
        Assert.True(pasted.Disposed);
        Assert.Empty(_view.PastesAsked);
    }

    [Fact]
    public async Task ALargePasteAsksFirstAndNoLeavesTheTableAsItWas()
    {
        await _tab.RunAsync();
        var pasted = new FakePastedRows("Hopper", "Turing") { AsksFirst = true };
        Editor.Pastes = (_, _, _) => new PasteRead.Rows(pasted);
        _view.ConfirmsPaste = false;

        var outcome = await _tab.PasteAsync(Clipboard(new PasteSource.Text("rows")), new PasteTarget(-1, -1, [0, 1]));

        Assert.Equal(PasteOutcome.Cancelled.Instance, outcome);
        Assert.Equal([2L], _view.PastesAsked);
        Assert.Equal(0, _tab.Edits!.AddedRows);
        Assert.False(pasted.Inserted);
        Assert.True(pasted.Disposed);
    }

    [Fact]
    public async Task OneValueGoesIntoTheFocusedCellAsTypedAndANullAsSetValuePutsIt()
    {
        await _tab.RunAsync();
        Editor.Pastes = (_, _, _) => new PasteRead.Value("Accept II");

        var typed = await _tab.PasteAsync(Clipboard(new PasteSource.Text("Accept II")), new PasteTarget(1, 1, [1]));
        Assert.Null(_tab.StartEdit(1, 1, out var text));
        Editor.Pastes = (_, _, _) => new PasteRead.Value(null);
        var nulled = await _tab.PasteAsync(Clipboard(new PasteSource.Text("NULL")), new PasteTarget(2, 1, [1]));
        var key = await _tab.PasteAsync(Clipboard(new PasteSource.Text("NULL")), new PasteTarget(2, 0, [0, 1]));

        Assert.Equal(new PasteOutcome.ValueSet(1, 1), typed);
        Assert.Equal("Accept II", text);
        Assert.Equal(new PasteOutcome.ValueSet(2, 1), nulled);
        Assert.Equal(CellEdit.Null.Instance, _tab.Edits!.GetCell(2, 1));
        Assert.Equal(new PasteOutcome.Rejected(EditRefusal.CellLocked.Instance), key);
    }

    [Fact]
    public async Task APasteIntoALockedTableIsRefusedBeforeTheClipboardIsRead()
    {
        await _tab.RunAsync();
        Editor.Lock = EditLock.ReadOnlyConnection;

        var outcome = await _tab.PasteAsync(Clipboard(new PasteSource.Text("Hopper")), new PasteTarget(0, 1, [1]));

        Assert.Equal(new PasteOutcome.Rejected(new EditRefusal.TableLocked(EditLock.ReadOnlyConnection)), outcome);
        Assert.False(_tab.CanPaste);
        Assert.Empty(Editor.PasteReads);
    }

    [Fact]
    public async Task WhatTheCoreCouldNotReadComesBackForTheViewToWord()
    {
        await _tab.RunAsync();
        var fault = new CsvRowFault(2, "Name", "forty", "edit.invalid_integer");
        var reads = new Queue<PasteRead>(
        [
            new PasteRead.Refused(fault),
            new PasteRead.TooWide(1, 4096),
            PasteRead.TooLarge.Instance,
            PasteRead.Empty.Instance,
            PasteRead.Unreadable.Instance,
        ]);
        Editor.Pastes = (_, _, _) => reads.Dequeue();
        var target = new PasteTarget(0, 1, [1]);

        Assert.Equal(new PasteOutcome.Refused(fault), await _tab.PasteAsync(Clipboard(new PasteSource.Text("a")), target));
        Assert.Equal(new PasteOutcome.TooWide(1, 4096), await _tab.PasteAsync(Clipboard(new PasteSource.Text("a")), target));
        Assert.Equal(PasteOutcome.TooLarge.Instance, await _tab.PasteAsync(Clipboard(new PasteSource.Text("a")), target));
        Assert.Equal(PasteOutcome.NoRows.Instance, await _tab.PasteAsync(Clipboard(new PasteSource.Text("a")), target));
        Assert.Equal(PasteOutcome.Unreadable.Instance, await _tab.PasteAsync(Clipboard(new PasteSource.Text("a")), target));
        Assert.False(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task AQueryResultThatEditsTakesPastedRowsThroughItsEditor()
    {
        var edits = new FakeResultEditView();
        var tab = new QueryTab(
            "Query 1",
            _session,
            new FakeQueryView(),
            _results,
            DataModel.Relational,
            () => new AppSettings(),
            new FakeHistoryRecorder(),
            null,
            resultEdits: edits);
        await tab.RunAsync();
        var pasted = new FakePastedRows("Hopper") { AsksFirst = true };
        _session.ResultEditor.Pastes = (_, _, _) => new PasteRead.Rows(pasted);

        var outcome = await tab.PasteAsync(Clipboard(new PasteSource.Text("Hopper")), new PasteTarget(-1, -1, [0, 1]));

        Assert.True(tab.CanPaste);
        Assert.True(tab.CanCopyAs(CopyAs.Markdown));
        Assert.Equal(new PasteOutcome.Pasted(3, 1, 0), outcome);
        Assert.Equal([1L], edits.PastesAsked);
        Assert.Equal(1, tab.ResultEdits!.AddedRows);
    }
}
