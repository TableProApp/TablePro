using System.Text;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryTabFileTests : IDisposable
{
    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-sqlfile-").FullName;
    private readonly FakeSession _session = new();
    private readonly FakeQueryView _view = new();
    private readonly FakeResults _results = new();
    private readonly FakeFileView _files;

    public QueryTabFileTests()
    {
        _files = new FakeFileView(_view);
    }

    public void Dispose() => Directory.Delete(_directory, recursive: true);

    [Fact]
    public void AFileTabIsNamedForItsFileAndCleanUntilItsTextChanges()
    {
        var tab = Open("report.sql", "select 1;");
        var changes = 0;
        tab.StateChanged += (_, _) => changes++;

        Assert.Equal("report.sql", tab.Title);
        Assert.False(tab.IsDirty);
        Assert.False(tab.HasUnsavedChanges);

        _view.WholeText = "select 2;";
        tab.TextEdited();
        Assert.True(tab.IsDirty);
        Assert.True(tab.HasUnsavedChanges);
        Assert.Equal(1, changes);

        _view.WholeText = "select 1;";
        tab.TextEdited();
        Assert.False(tab.IsDirty);
        Assert.Equal(2, changes);
    }

    [Fact]
    public async Task SaveWritesTheTextBackInTheEncodingTheFileHad()
    {
        var path = Write("latin.sql", Encoding.Latin1.GetBytes("select 'caf\u00e9';"));
        var tab = Open(path);
        var saved = new List<string>();
        tab.FileSaved += (_, file) => saved.Add(file);
        _view.WholeText = "select 'na\u00efve caf\u00e9';";
        tab.TextEdited();

        Assert.True(await tab.SaveAsync());

        Assert.Equal(Encoding.Latin1.GetBytes("select 'na\u00efve caf\u00e9';"), File.ReadAllBytes(path));
        Assert.False(tab.IsDirty);
        Assert.Equal<string>([path], saved);
        Assert.Empty(_files.Picks);
    }

    [Fact]
    public async Task SavingATabWithNoFileAsksWhereAndWritesUtf8()
    {
        var path = Path.Combine(_directory, "new.sql");
        _files.Picked = path;
        var tab = Tab();
        _view.WholeText = "select '\u2713';";

        Assert.True(await tab.SaveAsync());

        Assert.Equal<(string, string?)>([("Query 1.sql", null)], _files.Picks);
        Assert.Equal(Encoding.UTF8.GetBytes("select '\u2713';"), File.ReadAllBytes(path));
        Assert.Equal(path, tab.FilePath);
        Assert.Equal("new.sql", tab.Title);
        Assert.Equal(path, tab.Snapshot().FilePath);
        Assert.False(tab.IsDirty);
    }

    [Fact]
    public async Task SaveAsWritesUtf8WithoutAMarkAndTheTabKeepsTheNewFile()
    {
        byte[] wide = [.. Encoding.Unicode.GetPreamble(), .. Encoding.Unicode.GetBytes("select 1;")];
        var original = Write("wide.sql", wide);
        var copy = Path.Combine(_directory, "copy.sql");
        _files.Picked = copy;
        var tab = Open(original);

        Assert.True(await tab.SaveAsAsync());
        _view.WholeText = "select 2;";
        Assert.True(await tab.SaveAsync());

        Assert.Equal<(string, string?)>([("wide.sql", _directory)], _files.Picks);
        Assert.Equal(Encoding.UTF8.GetBytes("select 2;"), File.ReadAllBytes(copy));
        Assert.Equal(wide, File.ReadAllBytes(original));
        Assert.Equal(copy, tab.FilePath);
    }

    [Fact]
    public async Task ADismissedPickerSavesNothing()
    {
        var tab = Tab();

        Assert.False(await tab.SaveAsync());

        Assert.Null(tab.FilePath);
        Assert.Single(_files.Picks);
        Assert.Empty(Directory.GetFiles(_directory));
    }

    [Fact]
    public async Task AScratchTabClosesWithoutAsking()
    {
        var tab = Tab();
        _view.WholeText = "select 2;";

        Assert.True(await tab.ConfirmCloseAsync(offerSave: true));

        Assert.False(tab.HasUnsavedChanges);
        Assert.Equal(0, _files.ClosesAsked);
    }

    [Fact]
    public async Task ClosingACleanFileTabAsksNothing()
    {
        var tab = Open("clean.sql", "select 1;");

        Assert.True(await tab.ConfirmCloseAsync(offerSave: true));

        Assert.Equal(0, _files.ClosesAsked);
    }

    [Fact]
    public async Task ClosingADirtyFileTabSavesWhenAskedTo()
    {
        var tab = Open("edit.sql", "select 1;");
        _view.WholeText = "select 2;";

        Assert.True(await tab.ConfirmCloseAsync(offerSave: true));

        Assert.Equal(1, _files.ClosesAsked);
        Assert.Equal("select 2;", File.ReadAllText(Path.Combine(_directory, "edit.sql")));
    }

    [Theory]
    [InlineData(SaveBeforeClose.DontSave, true)]
    [InlineData(SaveBeforeClose.Cancel, false)]
    public async Task ClosingADirtyFileTabWithoutSavingLeavesTheFile(SaveBeforeClose answer, bool closes)
    {
        _files.CloseAnswer = answer;
        var tab = Open("edit.sql", "select 1;");
        _view.WholeText = "select 2;";

        Assert.Equal(closes, await tab.ConfirmCloseAsync(offerSave: true));

        Assert.Equal("select 1;", File.ReadAllText(Path.Combine(_directory, "edit.sql")));
    }

    [Fact]
    public async Task ASaveThatFailsOnClosingKeepsTheTabAndTheFile()
    {
        var path = Write("latin.sql", Encoding.Latin1.GetBytes("select 'caf\u00e9';"));
        var tab = Open(path);
        _view.WholeText = "select '\U0001F600';";

        Assert.False(await tab.ConfirmCloseAsync(offerSave: true));

        var failure = Assert.IsType<SqlFileEncodingException>(Assert.Single(_files.Failures));
        Assert.Equal("\U0001F600", failure.Character);
        Assert.Equal(Encoding.Latin1.GetBytes("select 'caf\u00e9';"), File.ReadAllBytes(path));
        Assert.True(tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task ACancelledSaveAsOnClosingKeepsTheTab()
    {
        var tab = Open("moved.sql", "select 1;");
        File.Delete(Path.Combine(_directory, "moved.sql"));
        _view.WholeText = "select 2;";

        Assert.False(await tab.ConfirmCloseAsync(offerSave: true));

        Assert.Single(_files.Picks);
        Assert.True(tab.HasUnsavedChanges);
    }

    [Theory]
    [InlineData(SaveOverChange.Cancel, "select 'theirs';", "select 'mine';")]
    [InlineData(SaveOverChange.Overwrite, "select 'mine';", "select 'mine';")]
    [InlineData(SaveOverChange.Reload, "select 'theirs';", "select 'theirs';")]
    public async Task SavingOverAFileChangedOnDiskAsksFirst(SaveOverChange answer, string onDisk, string inTab)
    {
        var tab = Open("shared.sql", "select 1;");
        File.WriteAllText(Path.Combine(_directory, "shared.sql"), "select 'theirs';");
        _view.WholeText = "select 'mine';";
        _files.OverAnswer = answer;

        Assert.Equal(answer == SaveOverChange.Overwrite, await tab.SaveAsync());

        Assert.Equal(1, _files.OversAsked);
        Assert.Equal(onDisk, File.ReadAllText(Path.Combine(_directory, "shared.sql")));
        Assert.Equal(inTab, _view.WholeText);
    }

    [Fact]
    public async Task AFileRewrittenWithTheSameTextSavesWithoutAsking()
    {
        var path = Write("same.sql", Encoding.UTF8.GetBytes("select 1;"));
        var tab = Open(path);
        File.SetLastWriteTimeUtc(path, DateTime.UtcNow.AddMinutes(5));
        _view.WholeText = "select 2;";

        Assert.True(await tab.SaveAsync());

        Assert.Equal(0, _files.OversAsked);
        Assert.Equal("select 2;", File.ReadAllText(path));
    }

    [Fact]
    public async Task AChangeOnDiskShowsTheBarAndReloadTakesTheFilesText()
    {
        var tab = Open("live.sql", "select 1;");
        _view.WholeText = "select 'mine';";
        tab.TextEdited();
        File.WriteAllText(Path.Combine(_directory, "live.sql"), "select 'theirs';");

        await tab.CheckDiskAsync();
        Assert.Equal<DiskChange>([DiskChange.Changed], _files.Changes);

        Assert.True(await tab.ReloadAsync());

        Assert.Equal("select 'theirs';", _view.WholeText);
        Assert.False(tab.IsDirty);
        Assert.Equal(DiskChange.None, _files.Changes[^1]);
        await tab.CheckDiskAsync();
        Assert.Equal(DiskChange.None, _files.Changes[^1]);
    }

    [Fact]
    public async Task AnUnchangedFileShowsNoBar()
    {
        var tab = Open("still.sql", "select 1;");

        await tab.CheckDiskAsync();

        Assert.Equal<DiskChange>([DiskChange.None], _files.Changes);
    }

    [Fact]
    public async Task AClosedBarStaysClosedUntilTheFileChangesAgain()
    {
        var path = Path.Combine(_directory, "live.sql");
        var tab = Open("live.sql", "select 1;");
        File.WriteAllText(path, "select 22;");
        await tab.CheckDiskAsync();
        tab.DiskChangeDismissed();

        await tab.CheckDiskAsync();
        Assert.Equal<DiskChange>([DiskChange.Changed], _files.Changes);

        File.WriteAllText(path, "select 333;");
        await tab.CheckDiskAsync();
        Assert.Equal<DiskChange>([DiskChange.Changed, DiskChange.Changed], _files.Changes);
    }

    [Fact]
    public async Task ADeletedFileShowsTheBarAndSaveGoesToSaveAs()
    {
        var tab = Open("gone.sql", "select 1;");
        File.Delete(Path.Combine(_directory, "gone.sql"));
        var moved = Path.Combine(_directory, "found.sql");
        _files.Picked = moved;

        await tab.CheckDiskAsync();
        Assert.Equal<DiskChange>([DiskChange.Gone], _files.Changes);

        Assert.True(await tab.SaveAsync());

        Assert.Equal<(string, string?)>([("gone.sql", _directory)], _files.Picks);
        Assert.Equal("select 1;", File.ReadAllText(moved));
        Assert.Equal(DiskChange.None, _files.Changes[^1]);
    }

    [Fact]
    public void ATabRestoredWithTheFilesTextIsClean()
    {
        var path = Write("kept.sql", Encoding.UTF8.GetBytes("select 1;"));
        _view.WholeText = "select 1;";

        var tab = Tab(path, SqlFile.Read(path));

        Assert.False(tab.IsDirty);
        Assert.Equal(path, tab.Snapshot().FilePath);
    }

    [Fact]
    public void ATabRestoredWithOtherTextThanItsFileHasUnsavedChanges()
    {
        var path = Write("kept.sql", Encoding.UTF8.GetBytes("select 1;"));
        _view.WholeText = "select 'typed before the restart';";

        var tab = Tab(path, SqlFile.Read(path));

        Assert.True(tab.IsDirty);
        Assert.True(tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task ATabRestoredOverAFileThatIsGoneKeepsItsTextAndSaysSo()
    {
        var tab = Tab(Path.Combine(_directory, "missing.sql"), null);

        Assert.True(tab.HasUnsavedChanges);
        Assert.Equal("missing.sql", tab.Title);
        await tab.CheckDiskAsync();
        Assert.Equal<DiskChange>([DiskChange.Gone], _files.Changes);
        Assert.Equal("select * from Artist", tab.Snapshot().Sql);
    }

    [Fact]
    public void ARelaunchShowsACleanTabsFileAsItIsNowAndKeepsUnsavedText()
    {
        var path = Write("report.sql", Encoding.UTF8.GetBytes("select 'written while closed';"));
        var stamp = SqlFile.Read(path).Stamp;
        var older = stamp with { LastWriteUtc = stamp.LastWriteUtc.AddMinutes(-5) };

        var clean = SqlFileOpening.Restored("select 1;", older, unsaved: false, () => SqlFile.Read(path));
        var same = SqlFileOpening.Restored("select 'mine';", stamp, unsaved: true, () => SqlFile.Read(path));
        var changed = SqlFileOpening.Restored("select 'mine';", older, unsaved: true, () => SqlFile.Read(path));
        var gone = SqlFileOpening.Restored("select 'mine';", stamp, unsaved: true, () => null);

        Assert.Equal(("select 'written while closed';", false), (clean.Text, clean.BaselineUnknown));
        Assert.Equal(("select 'mine';", false, stamp), (same.Text, same.BaselineUnknown, same.Baseline?.Stamp));
        Assert.Equal(("select 'mine';", true, older), (changed.Text, changed.BaselineUnknown, changed.Baseline?.Stamp));
        Assert.Equal(("select 'mine';", null), (gone.Text, gone.Baseline));
        var unknown = SqlFileOpening.Restored("select 'mine';", null, unsaved: true, () => SqlFile.Read(path));
        Assert.True(unknown.BaselineUnknown, "a file that was gone at the last launch is not what was saved");
        Assert.NotEqual(stamp, unknown.Baseline?.Stamp);
    }

    [Fact]
    public async Task UnsavedTextOverAFileWrittenWhileTheAppWasClosedAsksBeforeASave()
    {
        var path = Write("report.sql", Encoding.UTF8.GetBytes("select 'theirs';"));
        var older = SqlFile.Read(path).Stamp;
        older = older with { LastWriteUtc = older.LastWriteUtc.AddMinutes(-5) };
        var opening = SqlFileOpening.Restored("select 'mine';", older, unsaved: true, () => SqlFile.Read(path));
        _view.WholeText = opening.Text;
        var tab = new QueryTab(
            "report.sql",
            _session,
            _view,
            _results,
            DataModel.Relational,
            () => new AppSettings(),
            files: _files,
            filePath: path,
            onDisk: opening.Baseline,
            baselineUnknown: opening.BaselineUnknown);

        await tab.CheckDiskAsync();
        var saved = await tab.SaveAsync();

        Assert.False(saved);
        Assert.True(tab.IsDirty);
        Assert.Equal<DiskChange>([DiskChange.Changed], _files.Changes);
        Assert.Equal(1, _files.OversAsked);
        Assert.Equal("select 'theirs';", File.ReadAllText(path));
    }

    [Fact]
    public async Task UnsavedTextStaysWithTheTabWhicheverTheCloseAnswerAndTheFileStaysAsItWas()
    {
        _files.CloseAnswer = SaveBeforeClose.DontSave;
        var tab = Open("edit.sql", "select 1;");
        _view.WholeText = "select 2;";
        tab.TextEdited();

        var before = tab.Snapshot();
        Assert.True(await tab.ConfirmCloseAsync(offerSave: true));
        var after = tab.Snapshot();

        Assert.True(before.FileUnsaved);
        Assert.False(before.HasRecoveredWork, "a close that asked follows Reopen at startup");
        Assert.True(tab.WithPendingWork(before).HasRecoveredWork, "an end without a close brings it back");
        Assert.NotNull(before.FileStamp);
        Assert.Equal(before, after);
        Assert.Equal("select 1;", File.ReadAllText(Path.Combine(_directory, "edit.sql")));
    }

    // Read only keeps a table's edits from the database; the file is the user's own, so Save is still offered.
    [Fact]
    public async Task ClosingForAReadOnlyReconnectStillOffersToSaveTheFile()
    {
        var tab = Open("edit.sql", "select 1;");
        _view.WholeText = "select 2;";
        tab.TextEdited();

        Assert.True(await tab.ConfirmCloseAsync(offerSave: false));

        Assert.Equal<bool>([true], _files.OfferedSave);
        Assert.Equal("select 2;", File.ReadAllText(Path.Combine(_directory, "edit.sql")));
    }

    [Fact]
    public async Task ARestoredCleanTabTakesTheFilesTextOnceReadAndAChecksWaitsForIt()
    {
        var path = Write("report.sql", Encoding.UTF8.GetBytes("select 'now';"));
        _view.WholeText = "select 'then';";
        var tab = Restoring(path);

        await tab.CheckDiskAsync();
        Assert.Empty(_files.Changes);
        await tab.LoadRestoredFileAsync(SqlFile.Read(path).Stamp, unsaved: false);

        Assert.Equal("select 'now';", _view.WholeText);
        Assert.False(tab.IsDirty);
    }

    [Fact]
    public async Task ARestoredTabEditedBeforeItsFileIsReadKeepsTheEdit()
    {
        var path = Write("report.sql", Encoding.UTF8.GetBytes("select 'now';"));
        _view.WholeText = "select 'then';";
        var tab = Restoring(path);

        var uiThread = new BusyUiThread();
        var loading = uiThread.Start(() => tab.LoadRestoredFileAsync(SqlFile.Read(path).Stamp, unsaved: false));
        _view.WholeText = "select 'typed';";
        uiThread.Free();
        await loading;

        Assert.Equal("select 'typed';", _view.WholeText);
        Assert.True(tab.IsDirty);
    }

    [Fact]
    public async Task ASaveWhileAnotherWritesWaitsAndSavesTheNewerTextAndCountsAsUnsaved()
    {
        var path = Path.Combine(_directory, "first.sql");
        _files.Picked = path;
        _files.Picking = new Gate();
        var tab = Tab();
        _view.WholeText = "select 1;";

        var first = tab.SaveAsync();
        await _files.Picking.Reached;
        Assert.True(tab.HasUnsavedChanges, "a scratch tab being saved as a file is not yet saved");
        _view.WholeText = "select 2;";
        var second = tab.SaveAsync();
        _files.Picking.Open();

        Assert.True(await first);
        Assert.True(await second);
        Assert.Equal("select 2;", File.ReadAllText(path));
        Assert.False(tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task ClosingWaitsForASaveToEnd()
    {
        _files.Picked = Path.Combine(_directory, "late.sql");
        _files.Picking = new Gate();
        var tab = Tab();
        _view.WholeText = "select 1;";

        var saving = tab.SaveAsync();
        await _files.Picking.Reached;
        var closing = tab.CloseAsync();
        Assert.False(closing.IsCompleted);
        _files.Picking.Open();
        await closing;

        Assert.True(await saving);
        Assert.Equal("select 1;", File.ReadAllText(Path.Combine(_directory, "late.sql")));
    }

    [Fact]
    public async Task AClosedTabNeitherChecksNorReloadsItsFile()
    {
        var path = Write("closed.sql", Encoding.UTF8.GetBytes("select 1;"));
        var tab = Open(path);
        File.WriteAllText(path, "select 'theirs';");

        await tab.CloseAsync();
        await tab.CheckDiskAsync();
        var reloaded = await tab.ReloadAsync();

        Assert.False(reloaded);
        Assert.Empty(_files.Changes);
        Assert.Equal("select 1;", _view.WholeText);
    }

    [Fact]
    public async Task ARestoredTabWhoseFileWentWhileTheAppWasClosedSaysSoOnceRead()
    {
        _view.WholeText = "select 'kept';";
        var tab = Restoring(Path.Combine(_directory, "gone.sql"));

        await tab.LoadRestoredFileAsync(null, unsaved: true);

        Assert.Equal<DiskChange>([DiskChange.Gone], _files.Changes);
        Assert.Equal("select 'kept';", _view.WholeText);
    }

    [Fact]
    public void AFileTabIsNotRenamedAndIgnoresANameTheSessionKept()
    {
        var path = Write("report.sql", Encoding.UTF8.GetBytes("select 1;"));
        _view.WholeText = "select 1;";
        var open = Tab(path, SqlFile.Read(path));
        var restored = new QueryTab(
            "report.sql",
            _session,
            _view,
            _results,
            DataModel.Relational,
            () => new AppSettings(),
            files: _files,
            filePath: path,
            onDisk: SqlFile.Read(path),
            customTitle: "Monthly report");

        Assert.False(open.CanRename);
        Assert.False(open.Rename("Monthly report"));
        Assert.Equal("report.sql", open.Title);
        Assert.Equal("report.sql", restored.Title);
        Assert.Null(restored.CustomTitle);
        Assert.Null(restored.Snapshot().CustomTitle);
    }

    [Fact]
    public async Task SavingANamedTabSuggestsItsNameAndTheFileNameTakesOver()
    {
        var path = Path.Combine(_directory, "monthly.sql");
        _files.Picked = path;
        var tab = Tab();
        tab.Rename("Monthly report");

        Assert.True(await tab.SaveAsync());

        Assert.Equal<(string, string?)>([("Monthly report.sql", null)], _files.Picks);
        Assert.Equal("monthly.sql", tab.Title);
        Assert.Null(tab.CustomTitle);
        Assert.False(tab.CanRename);
        var snapshot = tab.Snapshot();
        Assert.Equal(("monthly.sql", null), (snapshot.Title, snapshot.CustomTitle));
    }

    [Theory]
    [InlineData("totals.sql")]
    [InlineData("totals.SQL")]
    [InlineData("totals.pgsql")]
    public async Task ANameWithItsExtensionIsSuggestedWithoutASecondOneAndADismissedPickerKeepsIt(string name)
    {
        var tab = Tab();
        tab.Rename(name);

        Assert.False(await tab.SaveAsync());

        Assert.Equal<(string, string?)>([(name, null)], _files.Picks);
        Assert.Equal(name, tab.Title);
        Assert.Equal(name, tab.CustomTitle);
    }

    [Fact]
    public async Task AFailedSaveKeepsTheTypedName()
    {
        _files.Picked = Path.Combine(_directory, "missing", "report.sql");
        var tab = Tab();
        tab.Rename("Monthly report");

        Assert.False(await tab.SaveAsync());

        Assert.Single(_files.Failures);
        Assert.Null(tab.FilePath);
        Assert.Equal("Monthly report", tab.Title);
        Assert.True(tab.CanRename);
    }

    private QueryTab Restoring(string path) => new(
        "report.sql",
        _session,
        _view,
        _results,
        DataModel.Relational,
        () => new AppSettings(),
        files: _files,
        filePath: path,
        restoring: true);

    private QueryTab Open(string name, string text) =>
        Open(Write(name, Encoding.UTF8.GetBytes(text)));

    // As the view opens a file: the editor shows the file's text.
    private QueryTab Open(string path)
    {
        var read = SqlFile.Read(path);
        _view.WholeText = read.Text;
        return Tab(path, read);
    }

    private QueryTab Tab(string? path = null, SqlFileRead? onDisk = null) => new(
        "Query 1",
        _session,
        _view,
        _results,
        DataModel.Relational,
        () => new AppSettings(),
        files: _files,
        filePath: path,
        onDisk: onDisk);

    private string Write(string name, byte[] bytes)
    {
        var path = Path.Combine(_directory, name);
        File.WriteAllBytes(path, bytes);
        return path;
    }

    // The app awaits on its UI thread, so nothing continues while that thread is taking in what the user types.
    private sealed class BusyUiThread : SynchronizationContext
    {
        private readonly TaskCompletionSource _free = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public void Free() => _free.SetResult();

        public Task Start(Func<Task> work)
        {
            var before = Current;
            SetSynchronizationContext(this);
            try
            {
                return work();
            }
            finally
            {
                SetSynchronizationContext(before);
            }
        }

        public override void Post(SendOrPostCallback d, object? state) =>
            _ = _free.Task.ContinueWith(_ => d(state), TaskScheduler.Default);
    }

    private sealed class FakeFileView(FakeQueryView view) : IQueryFileView
    {
        public string? Picked { get; set; }

        public List<(string Name, string? Folder)> Picks { get; } = [];

        public SaveBeforeClose CloseAnswer { get; set; } = SaveBeforeClose.Save;

        public SaveOverChange OverAnswer { get; set; } = SaveOverChange.Cancel;

        public int ClosesAsked { get; private set; }

        public int OversAsked { get; private set; }

        public List<DiskChange> Changes { get; } = [];

        public List<Exception> Failures { get; } = [];

        public void ReplaceText(string text) => view.WholeText = text;

        // Waited at by the picker, as a user choosing where to save is.
        public Gate? Picking { get; set; }

        public async Task<string?> PickSavePathAsync(string suggestedName, string? folder)
        {
            Picks.Add((suggestedName, folder));
            if (Picking is { } picking)
            {
                await picking.PassAsync(CancellationToken.None);
            }

            return Picked;
        }

        public List<bool> OfferedSave { get; } = [];

        public Task<SaveBeforeClose> AskSaveBeforeCloseAsync(string tab, bool offerSave)
        {
            ClosesAsked++;
            OfferedSave.Add(offerSave);
            return Task.FromResult(CloseAnswer);
        }

        public Task<SaveOverChange> AskSaveOverChangeAsync(string path)
        {
            OversAsked++;
            return Task.FromResult(OverAnswer);
        }

        public void ShowDiskChange(DiskChange change) => Changes.Add(change);

        public Task ShowSaveFailedAsync(string path, Exception failure)
        {
            Failures.Add(failure);
            return Task.CompletedTask;
        }

        public Task ShowReloadFailedAsync(string path, Exception failure)
        {
            Failures.Add(failure);
            return Task.CompletedTask;
        }
    }
}
