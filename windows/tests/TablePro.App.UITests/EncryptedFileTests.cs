using System.Text;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    private const string FileKey = "correct horse";
    private const string WrongFileKey = "battery staple";

    // Made in the form with a key, then opened from the command line and from a form that was given none.
    [Theory]
    [MemberData(nameof(Themes))]
    public void AnEncryptedFileAsksForItsKeyUntilOneOpensIt(string theme)
    {
        var home = Directory.CreateTempSubdirectory("tablepro-encrypted-").FullName;
        var file = Path.Combine(home, "notes.sqlite");
        MakeEncryptedFile(theme, file);
        var folder = AppSession.NewDataFolder(theme);
        using (var app = AppSession.LaunchWith(folder, theme, file))
        {
            app.FindByName("Encryption key for “notes.sqlite”");
            Assert.StartsWith(
                "This file is encrypted", app.Find("CredentialPromptMessage").Name, StringComparison.Ordinal);
            // No saved connection stands behind the file, so there is nothing to keep the key for.
            Assert.Null(app.TryFind("SaveSecretBox"));
            app.Screenshot("441-file-key-asked");

            AnswerFileKey(app, app.Window, WrongFileKey);
            Assert.True(
                Retry.WhileFalse(
                    () => app.TryFind("CredentialPromptMessage") is { } message
                        && AppSession.TextOf(message) == "The encryption key doesn't open this file.",
                    AppSession.Wait,
                    throwOnTimeout: false).Success,
                "A wrong key did not ask again");
            app.Screenshot("442-file-key-refused");
            AnswerFileKey(app, app.Window, FileKey);
            app.FindByName("notes", app.Find("ObjectTree"));

            TestAndSaveWithoutAKey(app, file);
        }

        Assert.All(TextUnder(folder), text =>
        {
            Assert.DoesNotContain(FileKey, text, StringComparison.Ordinal);
            Assert.DoesNotContain(WrongFileKey, text, StringComparison.Ordinal);
        });
    }

    [Theory]
    [MemberData(nameof(Themes))]
    public void AKeyForAFileThatIsNotEncryptedShowsAWarning(string theme)
    {
        using var app = AppSession.Launch(theme);
        var file = AppSession.SampleDatabase(app.DataFolder);
        var form = NewSqliteForm(app, "Plain");
        app.Find("FileBox", form).AsTextBox().Text = file;
        app.Find("FileKeyInput", form).Patterns.Value.Pattern.SetValue(FileKey);
        app.Screenshot("443-file-key-field", form);

        app.Find("TestButton", form).AsButton().Invoke();
        app.FindByName(
            "Connected. This file isn't encrypted, so the encryption key wasn't used.", app.Find("FormFailureBar", form));
        app.Screenshot("444-file-key-not-used-test", form);
        app.Find("ConnectButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");

        app.FindByName("Album", app.Find("ObjectTree"));
        app.FindByName("This file isn't encrypted", app.Find("KeyNotUsedBar"));
        app.Screenshot("445-file-key-not-used");
        Credentials.Delete(FileKeyTarget(app));
    }

    private static void MakeEncryptedFile(string theme, string file)
    {
        using var app = AppSession.Launch(theme);
        var form = NewSqliteForm(app, "Notes");
        app.Click(app.Find("NewFileButton", form), () => SaveDialog(app, form) is not null, form);
        SaveInFileDialog(app, form, file);
        Assert.Equal(
            "The file is made when you connect",
            AppSession.WaitForText(app.Find("FormStatus", form), text => text.Length > 0));
        app.Find("FileKeyInput", form).Patterns.Value.Pattern.SetValue(FileKey);
        app.Find("ConnectButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");

        app.TypeInto("Query 1", "CREATE TABLE notes (body TEXT)");
        app.Chord(
            () => AppSession.TextOf(app.Find("QueryStatus")).StartsWith("Done", StringComparison.Ordinal),
            VirtualKeyShort.CONTROL,
            VirtualKeyShort.ENTER);
        Credentials.Delete(FileKeyTarget(app));
        using var stream = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        var start = new byte[15];
        stream.ReadExactly(start);
        Assert.NotEqual("SQLite format 3", Encoding.ASCII.GetString(start));
    }

    // The key that Test asks for stays in the form, so the save keeps it and the connect does not ask.
    private static void TestAndSaveWithoutAKey(AppSession app, string file)
    {
        app.Click(app.Find("HomeItem"), () => app.TryFind("NewConnectionCard") is { IsOffscreen: false });
        var form = NewSqliteForm(app, "Kept notes");
        app.Find("FileBox", form).AsTextBox().Text = file;
        app.Find("TestButton", form).AsButton().Invoke();
        AnswerFileKey(app, form, WrongFileKey);
        Assert.True(
            Retry.WhileFalse(
                () => app.TryFind("CredentialPromptMessage", form) is { } message
                    && AppSession.TextOf(message) == "The encryption key doesn't open this file.",
                AppSession.Wait,
                throwOnTimeout: false).Success,
            "A wrong key did not ask again in the form");
        AnswerFileKey(app, form, FileKey);
        Assert.Equal("Connected. These settings work.", AppSession.WaitForText(
            app.Find("FormStatus", form), text => text == "Connected. These settings work."));
        app.Find("ConnectButton", form).AsButton().Invoke();
        app.WaitForClose("New connection");

        app.Find("Rail_Kept notes");
        app.FindByName("notes", app.Find("ObjectTree"));
        Assert.Null(app.TryFind("SecretBox"));
        var target = FileKeyTarget(app);
        Assert.True(Credentials.Exists(target));
        Credentials.Delete(target);
    }

    private static Window NewSqliteForm(AppSession app, string name)
    {
        app.Click(app.Find("NewConnectionCard"), () => app.HasWindow("New connection"));
        var form = app.WaitForWindow("New connection");
        app.Click(app.Find("Engine_sqlite", form), () => app.TryFind("FileBox", form) is not null, form);
        app.Find("NameBox", form).AsTextBox().Text = name;
        return form;
    }

    private static void AnswerFileKey(AppSession app, Window window, string key)
    {
        app.Find("SecretBox", window).Patterns.Value.Pattern.SetValue(key);
        app.Find("PrimaryButton", window).AsButton().Invoke();
    }

    private static string FileKeyTarget(AppSession app) =>
        Credentials.DatabasePassword(app.DataFolder, ConnectionId(app.DataFolder));

    // What the app wrote in its folder: the log, the history, the session and the library.
    private static IEnumerable<string> TextUnder(string folder) =>
        Directory.EnumerateFiles(folder, "*", SearchOption.AllDirectories).Select(File.ReadAllText);
}
