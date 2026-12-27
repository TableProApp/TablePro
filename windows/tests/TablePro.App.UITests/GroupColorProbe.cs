using System.Text.RegularExpressions;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;

namespace TablePro.App.UITests;

public sealed partial class ShellTests
{
    // For #5689 only: picks colours over and over, and says what the app held when one was not saved.
    [Theory]
    [InlineData("polled")]
    [InlineData("fresh")]
    [InlineData("held")]
    [InlineData("shared")]
    public void ProbeGroupColors(string reading)
    {
        using var app = AppSession.Launch("Dark");
        app.OpenSampleFromHelp();
        app.Find("HomeItem").AsListBoxItem().Select();
        var tree = app.Find("ConnectionTree");
        void Make(string group)
        {
            app.Find("NewGroupButton").AsButton().Invoke();
            app.Find("NameDialogBox").AsTextBox().Text = group;
            app.PressDialogButton();
        }

        var file = AppSession.LibraryFile(app.DataFolder);
        // As the test does it: the pick follows the group at once.
        var fresh = reading == "fresh";
        var held = reading is "held" or "shared";
        if (!fresh)
        {
            Make("Production");
            app.FindByName("Production", tree);
            Thread.Sleep(1000);
        }

        var turns = reading switch { "polled" => 40, "fresh" => 15, _ => 12 };
        var wrong = new List<string>();
        for (var turn = 0; turn < turns; turn++)
        {
            var (name, saved) = turn % 2 == 0 ? ("Red", "red") : ("Teal", "teal");
            var group = fresh ? $"Group {turn}" : "Production";
            if (fresh)
            {
                Make(group);
            }

            app.RightClick(() => app.FindByName(group, tree), () => app.TryFindMenuItem("Color") is not null);
            var item = app.OpenSubmenu("Color", name);
            var stopped = false;
            var reader = new Thread(() => ReadUntil(file, reading == "shared", () => Volatile.Read(ref stopped)));
            if (held)
            {
                reader.Start();
            }

            app.Click(item, () => app.TryFindMenuItem("Color") is null);
            if (held)
            {
                Thread.Sleep(1000);
                Volatile.Write(ref stopped, true);
                reader.Join();
            }

            var text = string.Empty;
            if (!Retry.WhileFalse(
                    () => Regex.IsMatch(text = File.ReadAllText(file), $"\"name\"\\s*:\\s*\"{group}\"[^}}]*\"color\"\\s*:\\s*\"{saved}\"|\"color\"\\s*:\\s*\"{saved}\"[^}}]*\"name\"\\s*:\\s*\"{group}\""),
                    TimeSpan.FromSeconds(4),
                    throwOnTimeout: false).Success)
            {
                var groups = Regex.Replace(Regex.Match(text, "\"groups\"\\s*:\\s*\\[[^\\]]*\\]").Value, "\\s+", " ");
                var bar = app.TryFind("HomeMessageBar") is { } message
                    ? string.Join(" / ", message.FindAllDescendants().Select(part => part.Properties.Name.ValueOrDefault))
                    : "no message";
                wrong.Add($"{reading} turn {turn} {name}: file has {groups}, app says [{bar}]");
            }

            Thread.Sleep(300);
        }

        Assert.True(wrong.Count == 0, string.Join("\n", wrong));
    }

    private static void ReadUntil(string file, bool shared, Func<bool> stopped)
    {
        while (!stopped())
        {
            try
            {
                using var stream = new FileStream(
                    file, FileMode.Open, FileAccess.Read, shared ? FileShare.ReadWrite | FileShare.Delete : FileShare.Read);
                Thread.Sleep(20);
            }
            catch (IOException)
            {
            }
            catch (UnauthorizedAccessException)
            {
            }
        }
    }
}
