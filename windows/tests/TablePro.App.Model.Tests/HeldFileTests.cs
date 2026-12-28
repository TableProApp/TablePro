using System.Text;

namespace TablePro.App.Model.Tests;

// Another program with one of the app's files open, as antivirus, backup and indexing tools have for a moment.
public sealed class HeldFileTests : IDisposable
{
    private static readonly AppSettings Before = new() { Theme = AppTheme.Dark };
    private static readonly AppSettings After = new() { Theme = AppTheme.Light, PageSize = 250 };

    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-held-").FullName;

    public static TheoryData<FileShare> Shares =>
        [FileShare.None, FileShare.Read, FileShare.ReadWrite | FileShare.Delete];

    public void Dispose() => Directory.Delete(_directory, recursive: true);

    [Theory]
    [MemberData(nameof(Shares))]
    public void SettingsLandOnceTheFileIsLetGo(FileShare share)
    {
        SkipUnlessWindows();
        var store = new SettingsStore(PathOf("settings.json"));
        store.Save(Before);

        using (HoldForAMoment(store.Path, share))
        {
            store.Save(After);
        }

        Assert.Equal(After, store.Load());
    }

    [Fact]
    public void SettingsLandOnceTheLastTemporaryFileIsLetGo()
    {
        SkipUnlessWindows();
        var store = new SettingsStore(PathOf("settings.json"));
        File.WriteAllText(store.Path + ".tmp", "{}");

        using (HoldForAMoment(store.Path + ".tmp", FileShare.Read))
        {
            store.Save(After);
        }

        Assert.Equal(After, store.Load());
    }

    [Fact]
    public void SettingsHeldAsTheAppStartsAreNotReadAsTheDefaults()
    {
        SkipUnlessWindows();
        var store = new SettingsStore(PathOf("settings.json"));
        store.Save(Before);

        using (HoldForAMoment(store.Path, FileShare.None))
        {
            Assert.Equal(Before, store.Load());
        }
    }

    [Fact]
    public void AnSqlFileWrittenElsewhereBeforeTheFirstTryIsNotOverwritten()
    {
        var path = PathOf("query.sql");
        var replaced = SqlFile.Write(path, "SELECT 1", SqlFileFormat.Utf8);
        var temporary = PathOf("query.tmp");
        File.WriteAllText(temporary, "SELECT 2");
        File.WriteAllText(path, "SELECT 'theirs'");

        Assert.Throws<SqlFileChangedException>(() => SqlFile.Place(temporary, path, replaced));
        Assert.Equal("SELECT 'theirs'", File.ReadAllText(path));
    }

    [Fact]
    public void AnSqlFileMadeElsewhereDuringTheFirstSaveIsNotOverwritten()
    {
        var path = PathOf("query.sql");
        var temporary = PathOf("query.tmp");
        File.WriteAllText(temporary, "SELECT 2");
        File.WriteAllText(path, "SELECT 'theirs'");

        Assert.Throws<SqlFileChangedException>(() => SqlFile.Place(temporary, path, replaced: null));
        Assert.Equal("SELECT 'theirs'", File.ReadAllText(path));
    }

    // The first try finds the file held or already written; the save is refused either way.
    [Fact]
    public void AnSqlFileWrittenElsewhereWhileTheSaveWaitsIsNotOverwritten()
    {
        SkipUnlessWindows();
        var path = PathOf("query.sql");
        var replaced = SqlFile.Write(path, "SELECT 1", SqlFileFormat.Utf8);
        var temporary = PathOf("query.tmp");
        File.WriteAllText(temporary, "SELECT 2");

        using (WriteInAMoment(path, "SELECT 'theirs'"))
        {
            Assert.Throws<SqlFileChangedException>(() => SqlFile.Place(temporary, path, replaced));
        }

        Assert.Equal("SELECT 'theirs'", File.ReadAllText(path));
    }

    [Theory]
    [MemberData(nameof(Shares))]
    public void TheLastSessionSaveLandsOnceTheFileIsLetGo(FileShare share)
    {
        SkipUnlessWindows();
        var store = new SessionStore(PathOf("session.json"));
        store.Save(SessionState.Empty);
        var last = new SessionState
        {
            Connections =
            [
                new SessionConnection
                {
                    FilePath = @"C:\data\app.sqlite",
                    Name = "app",
                    EngineId = "sqlite",
                    Tabs = [new SessionTab { Kind = TabKind.Query, Title = "Query 1", Sql = "SELECT 1" }],
                },
            ],
        };

        using (HoldForAMoment(store.Path, share))
        {
            Assert.Equal(SessionSave.Written, new SessionWriter(store).Save(last, last: true));
        }

        Assert.Equal("SELECT 1", store.Load().Connections[0].Tabs[0].Sql);
    }

    [Theory]
    [MemberData(nameof(Shares))]
    public void AnSqlFileIsSavedAndReadOnceItIsLetGo(FileShare share)
    {
        SkipUnlessWindows();
        var path = PathOf("query.sql");
        SqlFile.Write(path, "SELECT 1", SqlFileFormat.Utf8);

        using (HoldForAMoment(path, share))
        {
            SqlFile.Write(path, "SELECT 2", SqlFileFormat.Utf8);
        }

        using (HoldForAMoment(path, share))
        {
            Assert.Equal("SELECT 2", SqlFile.Read(path).Text);
        }

        Assert.Equal<string>([path], Directory.GetFiles(_directory));
    }

    [Fact]
    public void AnSqlFileReadOnceAWriteElsewhereEndsHasThatWritesStamp()
    {
        SkipUnlessWindows();
        var path = PathOf("query.sql");
        SqlFile.Write(path, "SELECT 1", SqlFileFormat.Utf8);

        SqlFileRead read;
        using (WriteInAMoment(path, "SELECT 'theirs'"))
        {
            read = SqlFile.Read(path);
        }

        Assert.Equal("SELECT 'theirs'", read.Text);
        Assert.Equal(SqlFile.Stamp(path), read.Stamp);
    }

    [Fact]
    public void AFileThatStaysHeldRefusesTheSaveAndKeepsItsContent()
    {
        SkipUnlessWindows();
        var store = new SettingsStore(PathOf("settings.json"));
        store.Save(Before);
        var query = PathOf("query.sql");
        SqlFile.Write(query, "SELECT 1", SqlFileFormat.Utf8);

        using (new FileStream(store.Path, FileMode.Open, FileAccess.Read, FileShare.Read))
        using (new FileStream(query, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            Assert.True(Refused(() => store.Save(After)));
            Assert.True(Refused(() => SqlFile.Write(query, "SELECT 2", SqlFileFormat.Utf8)));
        }

        Assert.Equal(Before, store.Load());
        Assert.Equal("SELECT 1", File.ReadAllText(query, Encoding.UTF8));
        Assert.DoesNotContain(Directory.GetFiles(_directory), file => Path.GetFileName(file).StartsWith('.'));
    }

    [Fact]
    public void AStepThatFailsForAnotherReasonIsNotTriedAgain()
    {
        var tries = 0;

        Assert.Throws<FileNotFoundException>(() => HeldFile.Retry(() =>
        {
            tries++;
            throw new FileNotFoundException();
        }));

        Assert.Equal(1, tries);
    }

    private string PathOf(string name) => Path.Combine(_directory, name);

    // Elsewhere a file another program has open can still be replaced.
    private static void SkipUnlessWindows() => Assert.SkipUnless(OperatingSystem.IsWindows(), "Windows only");

    private static bool Refused(Action save)
    {
        try
        {
            save();
            return false;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return true;
        }
    }

    private static Holder HoldForAMoment(string path, FileShare share) =>
        new(new FileStream(path, FileMode.Open, FileAccess.Read, share), _ => { });

    private static Holder WriteInAMoment(string path, string text) =>
        new(new FileStream(path, FileMode.Open, FileAccess.ReadWrite, FileShare.Read), stream =>
        {
            stream.SetLength(0);
            stream.Write(Encoding.UTF8.GetBytes(text));
        });

    private sealed class Holder : IDisposable
    {
        private readonly Thread _thread;

        public Holder(FileStream held, Action<FileStream> last)
        {
            _thread = new Thread(() =>
            {
                Thread.Sleep(50);
                last(held);
                held.Dispose();
            });
            _thread.Start();
        }

        public void Dispose() => _thread.Join();
    }
}
