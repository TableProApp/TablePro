using System.Collections.ObjectModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using FlaUI.Core;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Capturing;
using FlaUI.Core.Definitions;
using FlaUI.Core.Exceptions;
using FlaUI.Core.Input;
using FlaUI.Core.Tools;
using FlaUI.Core.WindowsAPI;
using FlaUI.UIA3;
using Regex = System.Text.RegularExpressions.Regex;

namespace TablePro.App.UITests;

// The data folder outlives the session, so a test can relaunch the app over it.
internal sealed partial class AppSession : IDisposable
{
    public static readonly TimeSpan Wait = TimeSpan.FromSeconds(30);
    private const int ElementNotAvailable = unchecked((int)0x80040201);
    private const int OperationTimedOut = unchecked((int)0x80131505);
    private const uint FailCriticalErrors = 0x0001;
    private const uint EndSessionMessage = 0x0016;
    private static readonly PackageTestState _packageState = new();

    private readonly UIA3Automation _automation = new();
    private readonly Application _application;

    private AppSession(string dataFolder, string theme, Func<Application> launch, bool maximize = true)
    {
        DataFolder = dataFolder;
        Theme = theme;
        _application = launch();
        // A restored tab window can be the process's first visible ownerless window.
        Window = Retry.WhileNull(
                () => TopLevelWindow("TablePro"),
                Wait,
                throwOnTimeout: false).Result
            ?? throw new InvalidOperationException("The main window did not open.");
        // The runner's screen is small; a maximized window fits it whole for the screenshots.
        if (maximize)
        {
            Window.Patterns.Window.Pattern.SetWindowVisualState(WindowVisualState.Maximized);
        }

        CloseShellUi();
    }

    public string DataFolder { get; }

    public string Theme { get; }

    public Window Window { get; }

    // Seen by default, so a test that starts with an empty library lands on the Connections page, not the setup guide.
    public static string NewDataFolder(string theme, bool setupGuideSeen = true)
    {
        var folder = Directory.CreateTempSubdirectory("tablepro-ui-").FullName;
        WriteSettings(folder, theme, setupGuideSeen);
        return folder;
    }

    public static AppSession Launch(string theme, bool setupGuideSeen = true) =>
        Relaunch(NewDataFolder(theme, setupGuideSeen), theme);

    public static AppSession Relaunch(string dataFolder, string theme, bool maximize = true) =>
        new(dataFolder, theme, () => LaunchBuild(dataFolder, []), maximize);

    // With variables the app reads besides the data folder, such as the license ask's quiet period.
    public static AppSession LaunchWithEnvironment(
        string dataFolder, string theme, IReadOnlyDictionary<string, string> environment) =>
        new(dataFolder, theme, () => Application.Launch(StartInfo(dataFolder, [], environment)));

    // Started as Explorer or a browser starts it, with files or links on its command line.
    public static AppSession LaunchWith(string dataFolder, string theme, params string[] arguments) =>
        new(dataFolder, theme, () => LaunchBuild(dataFolder, arguments));

    // The installed MSIX, started as the Start menu starts it, so it keeps its files in the package's LocalState.
    public static AppSession LaunchPackage(string familyName, string theme)
    {
        if (string.IsNullOrWhiteSpace(familyName)
            || familyName.AsSpan().IndexOfAny('/', '\\', ':') >= 0
            || familyName is "." or "..")
        {
            throw new ArgumentException("Expected a package family name, not a path.", nameof(familyName));
        }

        var packages = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Packages");
        var folder = Path.Combine(packages, familyName, "LocalState");
        _packageState.Prepare(folder);
        WriteSettings(folder, theme, setupGuideSeen: true);
        return new(folder, theme, () => Application.LaunchStoreApp(familyName + "!App"));
    }

    private static void WriteSettings(string folder, string theme, bool setupGuideSeen)
    {
        var seen = setupGuideSeen ? "true" : "false";
        File.WriteAllText(
            Path.Combine(folder, "settings.json"),
            $$"""{ "theme": "{{theme}}", "setupGuideSeen": {{seen}} }""");
    }

    // Help > Open the sample database, which works from any page, the setup guide's included.
    public void OpenSampleFromHelp()
    {
        Click(Find("HelpMenu"), () => TryFind("MenuSample") is { IsEnabled: true });
        Click(Find("MenuSample"), () => TryFind("Rail_Chinook (Sample)") is not null);
    }

    private static Application LaunchBuild(string dataFolder, IReadOnlyList<string> arguments) =>
        Application.Launch(StartInfo(dataFolder, arguments));

    private static ProcessStartInfo StartInfo(
        string dataFolder, IReadOnlyList<string> arguments, IReadOnlyDictionary<string, string>? environment = null)
    {
        var path = Environment.GetEnvironmentVariable("TABLEPRO_APP");
        if (string.IsNullOrEmpty(path) || !File.Exists(path))
        {
            throw new InvalidOperationException("TABLEPRO_APP must name the built TablePro.exe.");
        }

        // A GitHub runner keeps Windows from dumping the processes under it that crash, and the app would inherit that.
        _ = SetErrorMode(FailCriticalErrors);
        var start = new ProcessStartInfo(path) { UseShellExecute = false };
        foreach (var argument in arguments)
        {
            start.ArgumentList.Add(argument);
        }

        start.Environment["TABLEPRO_DATA_DIR"] = dataFolder;
        foreach (var (name, value) in environment ?? ReadOnlyDictionary<string, string>.Empty)
        {
            start.Environment[name] = value;
        }

        return start;
    }

    [LibraryImport("kernel32.dll")]
    private static partial uint SetErrorMode(uint mode);

    // A second launch on this data folder hands its files and links to this app and exits without a window.
    public void HandOver(params string[] arguments) => HandOverFrom(null, arguments);

    // As a terminal in that folder starts it, so a relative path names a file there.
    public void HandOverFrom(string? workingDirectory, params string[] arguments)
    {
        var start = StartInfo(DataFolder, arguments);
        if (workingDirectory is not null)
        {
            start.WorkingDirectory = workingDirectory;
        }

        using var process = Process.Start(start)
            ?? throw new InvalidOperationException("The second launch did not start.");
        if (!process.WaitForExit(Wait))
        {
            process.Kill();
            throw Failure("The second launch did not hand over.", screen: true);
        }
    }

    public static string LibraryFile(string folder) =>
        Directory.EnumerateFiles(folder, "connections.json", SearchOption.AllDirectories).First();

    // Whether a save from here on put the pattern in the library. Windows refuses to replace a file someone has open,
    // however it was opened, so the file is read only once a save has changed it, never while waiting for one.
    public Func<bool> LibrarySaves(string pattern)
    {
        var file = LibraryFile(DataFolder);
        var read = File.GetLastWriteTimeUtc(file);
        return () =>
        {
            var saved = File.GetLastWriteTimeUtc(file);
            if (saved == read)
            {
                return false;
            }

            read = saved;
            return Regex.IsMatch(File.ReadAllText(file), pattern);
        };
    }

    // Steps past the drag threshold, as a person's drag does.
    public void Drag(AutomationElement from, AutomationElement to)
    {
        var start = PointOf(from);
        Front();
        Uncovered(start, "The drag");
        Drag(start, PointOf(to));
    }

    // The Arm64 runner's own windows take keys and drags now and then, so each goes again until it lands.
    public void Drag(Func<AutomationElement> from, Func<AutomationElement> to, Func<bool> landed) =>
        Again(() => Drag(from(), to()), landed, "The drag");

    public void Drag(Window window, Func<System.Drawing.Point> start, Func<System.Drawing.Point> end, Func<bool> landed) =>
        Again(
            () =>
            {
                var from = start();
                Uncovered(from, "The drag");
                Drag(from, end());
            },
            landed,
            "The drag",
            window);

    public void DragThrough(Window window, Func<System.Drawing.Point> start, Func<System.Drawing.Point> via,
        Func<bool> reachedVia, Func<System.Drawing.Point> end, Func<bool> landed)
    {
        Front(window);
        var first = start();
        var middle = via();
        var last = end();
        Uncovered(first, "The drag");
        var merged = false;
        PointerInput.Move(first);
        Thread.Sleep(100);
        PointerInput.Button(down: true);
        try
        {
            MovePointer(first, middle);
            merged = Retry.WhileFalse(reachedVia, TimeSpan.FromSeconds(5), throwOnTimeout: false).Success;
            if (merged)
            {
                MovePointer(middle, last);
            }
        }
        finally
        {
            PointerInput.Button(down: false);
        }

        if (!merged)
        {
            throw Failure("The dragged window did not merge into the target strip.", screen: true);
        }

        if (!Retry.WhileFalse(landed, TimeSpan.FromSeconds(5), throwOnTimeout: false).Success)
        {
            throw Failure("The merged tab did not tear out again before the drag ended.", screen: true);
        }
    }

    public void RightClick(AutomationElement element, Func<bool> landed) =>
        Again(() => RightClick(element), landed, "The right-click");

    // A list built again after a change drops the row just found, so each try finds it again.
    public void RightClick(Func<AutomationElement> find, Func<bool> landed) =>
        Again(() => RightClick(find), landed, "The right-click");

    public void RightClick(AutomationElement element) => RightClick(() => element);

    private void RightClick(Func<AutomationElement> find)
    {
        var (element, point) = PointOf(find);
        Front();
        Uncovered(point, $"Right-clicking {element.Properties.AutomationId.ValueOrDefault}");
        Mouse.RightClick(point);
        FlaUI.Core.Input.Wait.UntilInputIsProcessed();
    }

    public void DoubleClick(AutomationElement element, Func<bool> landed, Window? window = null) =>
        Again(() => DoubleClick(element, window), landed, "The double-click", window);

    public void DoubleClick(AutomationElement element, Window? window = null)
    {
        var point = PointOf(element);
        Front(window);
        Uncovered(point, $"Double-clicking {element.Properties.AutomationId.ValueOrDefault}");
        Mouse.DoubleClick(point);
        FlaUI.Core.Input.Wait.UntilInputIsProcessed();
    }

    public void Chord(Func<bool> landed, params VirtualKeyShort[] keys) =>
        Again(() => Keyboard.TypeSimultaneously(keys), landed, string.Join("+", keys));

    // Keys reach the foreground window, so a chord for another window brings that one forward.
    public void Chord(Window window, Func<bool> landed, params VirtualKeyShort[] keys) =>
        Again(() => Keyboard.TypeSimultaneously(keys), landed, string.Join("+", keys), window);

    // Keyboard.Type sends '\n' as Ctrl+Enter, which runs the query, so a line break is typed as '\r': Enter.
    public void TypeInto(string title, string text) =>
        Again(
            () =>
            {
                var editor = FindEditor(title);
                editor.Focus();
                if (!Retry.WhileFalse(
                        () => editor.Properties.HasKeyboardFocus.ValueOrDefault,
                        Wait,
                        throwOnTimeout: false).Success)
                {
                    throw Failure($"The {title} editor did not take keyboard focus.", screen: true);
                }

                Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_A);
                Keyboard.Type(text);
            },
            () => EditorText(FindEditor(title)).TrimEnd('\r', '\n') == text.Replace('\r', '\n'),
            $"Typing {text}");

    public AutomationElement FindEditor(string title) =>
        Retry.WhileNull(
                () =>
                {
                    // A tab header appears before its selected editor has finished layout.
                    var editor = Window.FindFirstDescendant(condition =>
                        condition.ByAutomationId("SqlEditor").And(condition.ByName($"SQL editor, {title}")));
                    if (editor is null || !editor.IsEnabled || editor.IsOffscreen)
                    {
                        return null;
                    }

                    var bounds = editor.BoundingRectangle;
                    return bounds.Width > 0 && bounds.Height > 0 ? editor : null;
                },
                Wait,
                throwOnTimeout: false).Result
            ?? throw Failure($"The {title} editor did not become ready.", screen: true);

    private void Again(Action act, Func<bool> landed, string what, Window? window = null)
    {
        for (var attempt = 0; attempt < 3; attempt++)
        {
            Front(window);
            act();
            if (Retry.WhileFalse(landed, TimeSpan.FromSeconds(5), throwOnTimeout: false).Success)
            {
                return;
            }
        }

        throw Failure($"{what} did nothing.", screen: true);
    }

    // WinUI does not see FlaUI's SetCursorPos as a pointer moving with the button down, so this uses SendInput.
    public static void Drag(System.Drawing.Point start, System.Drawing.Point end)
    {
        PointerInput.Move(start);
        Thread.Sleep(100);
        PointerInput.Button(down: true);
        try
        {
            MovePointer(start, end);
        }
        finally
        {
            PointerInput.Button(down: false);
        }

        Thread.Sleep(300);
    }

    private static void MovePointer(System.Drawing.Point start, System.Drawing.Point end)
    {
        Thread.Sleep(200);
        for (var step = 1; step <= 20; step++)
        {
            PointerInput.Move(new System.Drawing.Point(
                start.X + ((end.X - start.X) * step / 20),
                start.Y + ((end.Y - start.Y) * step / 20)));
            Thread.Sleep(40);
        }

        Thread.Sleep(300);
    }

    // TreeViewItem's check box is raw to UI Automation, so a row in selection mode checks through its selection.
    public void Check(AutomationElement row, bool isChecked = true)
    {
        Front();
        if (row.FindFirstDescendant(condition => condition.ByControlType(ControlType.CheckBox)) is { } box)
        {
            if (box.AsCheckBox().IsChecked != isChecked)
            {
                Click(box);
            }

            return;
        }

        if (row.Patterns.SelectionItem.PatternOrDefault is { } selection)
        {
            if (isChecked)
            {
                selection.AddToSelection();
            }
            else
            {
                selection.RemoveFromSelection();
            }

            return;
        }

        Click(row);
    }

    // The ContentDialog template names its primary button PrimaryButton; a name tells it from a dialog still closing.
    public void PressDialogButton(string? name = null)
    {
        var button = Retry.WhileNull(
                () => Window.FindFirstDescendant(condition => name is null
                    ? condition.ByAutomationId("PrimaryButton")
                    : condition.ByAutomationId("PrimaryButton").And(condition.ByName(name))),
                Wait,
                throwOnTimeout: false).Result
            ?? throw Failure("No dialog opened.", screen: true);
        button.AsButton().Invoke();
    }

    public void CloseDialog()
    {
        var button = Retry.WhileNull(
                () => Window.FindFirstDescendant(condition => condition.ByAutomationId("CloseButton")),
                Wait,
                throwOnTimeout: false).Result
            ?? throw Failure("No dialog opened.", screen: true);
        button.AsButton().Invoke();
    }

    // A menu flyout's item, which UI Automation lists under the window that opened it.
    public AutomationElement FindMenuItem(string name, Window? window = null) =>
        Retry.WhileNull(() => TryFindMenuItem(name, window), Wait, throwOnTimeout: false).Result
            ?? throw Failure($"No menu item {name} appeared.", screen: true);

    // A click did not always open a submenu on the runner, and a pointer gliding to its item opens its neighbours'.
    public AutomationElement OpenSubmenu(string name, string child)
    {
        var item = FindMenuItem(name);
        for (var attempt = 0; attempt < 3; attempt++)
        {
            if (item.Patterns.ExpandCollapse.PatternOrDefault is { } submenu)
            {
                submenu.Expand();
            }
            else
            {
                Click(item);
            }

            var found = Retry.WhileNull(() => TryFindMenuItem(child), TimeSpan.FromSeconds(5), throwOnTimeout: false).Result;
            if (found is not null)
            {
                return found;
            }
        }

        throw Failure($"No menu item {child} appeared.", screen: true);
    }

    public AutomationElement? TryFindMenuItem(string name, Window? window = null) =>
        (window ?? Window).FindFirstDescendant(condition =>
            condition.ByControlType(ControlType.MenuItem).And(condition.ByName(name)));

    public static string EditorText(AutomationElement editor) =>
        editor.Patterns.Text.Pattern.DocumentRange.GetText(-1);

    public static string SampleDatabase(string folder)
    {
        var app = Environment.GetEnvironmentVariable("TABLEPRO_APP")!;
        var source = Path.Combine(Path.GetDirectoryName(app)!, "Assets", "Samples", "Chinook.sqlite");
        var target = Path.Combine(folder, "chinook-copy.sqlite");
        File.Copy(source, target, overwrite: true);
        return target;
    }

    public AutomationElement Find(string automationId, Window? window = null) =>
        Retry.WhileNull(
                () => Answered(() => (window ?? Window).FindFirstDescendant(condition => condition.ByAutomationId(automationId))),
                Wait,
                throwOnTimeout: false).Result
            ?? throw Failure($"No element {automationId} appeared.");

    // Settings opens on General; its list holds the other pages, and only the page shown is in the tree.
    public void ShowSettingsPage(string page)
    {
        Find("SettingsPage");
        Find("SettingsPage_" + page).AsListBoxItem().Select();
    }

    public AutomationElement FindByName(string name, AutomationElement? scope = null) =>
        Retry.WhileNull(
                () => Answered(() => (scope ?? Window).FindFirstDescendant(condition => condition.ByName(name))),
                Wait,
                throwOnTimeout: false).Result
            ?? throw Failure($"No element named {name} appeared.");

    public AutomationElement FindByNamePrefix(string prefix, AutomationElement scope) =>
        Retry.WhileNull(
                () => Answered(() => scope.FindAllDescendants().FirstOrDefault(element => Holds(() =>
                    element.Properties.Name.TryGetValue(out var name) && name.StartsWith(prefix, StringComparison.Ordinal)))),
                Wait,
                throwOnTimeout: false).Result
            ?? throw Failure($"No element named {prefix}... appeared.");

    // UI Automation gives up on a window that is busy for a moment. The wait around the search has its own limit, so it
    // asks again until then.
    private static AutomationElement? Answered(Func<AutomationElement?> search)
    {
        try
        {
            return search();
        }
        catch (COMException exception) when (exception.HResult == OperationTimedOut)
        {
            return null;
        }
    }

    // A list built again after a change drops the row just found, which WinUI then reports gone or, for a tree row's state, not supported.
    public static bool Holds(Func<bool> check)
    {
        try
        {
            return check();
        }
        catch (Exception exception) when (exception is PropertyNotSupportedException or ElementNotAvailableException
            || exception is COMException { HResult: ElementNotAvailable })
        {
            return false;
        }
    }

    // Mouse and keys reach the foreground window, and the Arm64 runner opens windows of its own over the app.
    public void Front(Window? window = null) => (window ?? Window).SetForeground();

    // Start, Search or a shell flyout left in front covers the app's menus; Escape closes it, as it does for a person.
    private void CloseShellUi()
    {
        if (!TopWindows.Foreground().IsShellShowing)
        {
            return;
        }

        Keyboard.Type(VirtualKeyShort.ESCAPE);
        var closed = Retry.WhileTrue(
            () => TopWindows.Foreground().IsShellShowing, TimeSpan.FromSeconds(5), throwOnTimeout: false);
        if (!closed.Success)
        {
            throw Failure($"Escape left {TopWindows.Foreground()} in front of the app.", screen: true);
        }
    }

    // Another process's window on top at the point covers the app, and clicking again does not change that.
    private void Uncovered(System.Drawing.Point point, string what)
    {
        var top = TopWindows.At(point);
        if (top.ProcessId != (uint)_application.ProcessId)
        {
            throw Failure($"{what} would land on {top}, which covers the app at {point.X},{point.Y}.", screen: true);
        }
    }

    public void Click(AutomationElement element, Window? window = null)
    {
        var point = PointOf(element);
        Front(window);
        Uncovered(point, $"Clicking {element.Properties.AutomationId.ValueOrDefault}");
        Mouse.Click(point);
        FlaUI.Core.Input.Wait.UntilInputIsProcessed();
    }

    // FlaUI's own click gives up on the first failed read, and a live element's point can fail to read for a moment.
    public System.Drawing.Point PointOf(AutomationElement element) => PointOf(() => element).Point;

    private (AutomationElement Element, System.Drawing.Point Point) PointOf(Func<AutomationElement> find)
    {
        AutomationElement? element = null;
        var point = System.Drawing.Point.Empty;
        if (!Retry.WhileFalse(
                () => Holds(() => (element = find()).TryGetClickablePoint(out point)),
                TimeSpan.FromSeconds(5),
                throwOnTimeout: false).Success)
        {
            throw Failure("The element to click has no clickable point.", screen: true);
        }

        return (element!, point);
    }

    // A click the app's own window took can be dropped while a runner window takes the activation; it goes again.
    public void Click(AutomationElement element, Func<bool> landed, Window? window = null)
    {
        for (var attempt = 0; attempt < 3; attempt++)
        {
            Click(element, window);
            if (Retry.WhileFalse(landed, TimeSpan.FromSeconds(5), throwOnTimeout: false).Success)
            {
                return;
            }
        }

        throw Failure($"Clicking {element.Properties.AutomationId.ValueOrDefault} did nothing.", screen: true);
    }

    // Below the fold an element has no point to click and reports an empty rectangle.
    public AutomationElement FindInView(string automationId, Window? window = null)
    {
        AutomationElement? element = null;
        if (!Retry.WhileFalse(
                () => Holds(() =>
                {
                    element = TryFind(automationId, window);
                    element?.Patterns.ScrollItem.Pattern.ScrollIntoView();
                    return element is { IsOffscreen: false };
                }),
                Wait,
                throwOnTimeout: false).Success)
        {
            throw Failure($"{automationId} stayed out of view.", screen: true);
        }

        return element!;
    }

    // An option near the end of a connection form's Options. A second click folds the expander, and its cards open past the
    // fold, realized only in view.
    public AutomationElement OpenOption(Window form, string automationId)
    {
        var header = Find("OptionsExpander", form)
            .FindAllDescendants(condition => condition.ByControlType(ControlType.Button))
            .FirstOrDefault(button => button.Patterns.ExpandCollapse.IsSupported);
        Assert.NotNull(header);
        header.Patterns.ExpandCollapse.Pattern.Expand();
        var page = Find("DetailsPage", form).Patterns.Scroll.Pattern;
        // The page grows while the cards open, so its end moves until they have.
        if (!Retry.WhileFalse(
                () =>
                {
                    if (page.VerticallyScrollable)
                    {
                        page.SetScrollPercent(-1, 100);
                    }

                    return TryFind(automationId, form) is { IsOffscreen: false };
                },
                Wait,
                throwOnTimeout: false).Success)
        {
            throw Failure($"{automationId} stayed out of view.", screen: true);
        }

        return Find(automationId, form);
    }

    public bool HasWindow(string title) => OpenWindow(title) is not null;

    // Waits, since rows from a new run replace the old ones.
    public string WaitForCell(AutomationElement grid, int row, int column, Func<string, bool> done)
    {
        var text = string.Empty;
        if (!Retry.WhileFalse(
                () =>
                {
                    text = grid.Patterns.Grid.Pattern.GetItem(row, column)?.Name ?? string.Empty;
                    return done(text);
                },
                Wait,
                throwOnTimeout: false).Success)
        {
            throw Failure($"Cell ({row}, {column}) stayed '{text}'.");
        }

        return text;
    }

    // A header is found again each time: a new run's data can hand its element to another column.
    public static string WaitForItemStatus(Func<AutomationElement> header, string expected)
    {
        var status = string.Empty;
        Retry.WhileFalse(
            () =>
            {
                status = header().Properties.ItemStatus.ValueOrDefault ?? string.Empty;
                return status == expected;
            },
            Wait,
            throwOnTimeout: false);
        return status;
    }

    public static double WaitForWidth(Func<AutomationElement> element, double expected)
    {
        var width = 0.0;
        Retry.WhileFalse(
            () =>
            {
                width = element().BoundingRectangle.Width;
                return Math.Abs(width - expected) < 1;
            },
            Wait,
            throwOnTimeout: false);
        return width;
    }

    public static string Cell(AutomationElement grid, int row, int column) =>
        grid.Patterns.Grid.Pattern.GetItem(row, column)?.Name ?? string.Empty;

    public void SortBy(AutomationElement grid, string column) =>
        FindByName(column, grid).Patterns.Invoke.Pattern.Invoke();

    public AutomationElement? TryFind(string automationId, Window? window = null) =>
        (window ?? Window).FindFirstDescendant(condition => condition.ByAutomationId(automationId));

    // UI Automation lists an owned window under its owner, not under the desktop.
    public Window WaitForWindow(string title) =>
        Retry.WhileNull(() => OpenWindow(title), Wait, throwOnTimeout: false).Result
            ?? throw Failure($"No window {title} opened.");

    public void WaitForClose(string title)
    {
        if (!Retry.WhileTrue(() => OpenWindow(title) is not null, Wait, throwOnTimeout: false).Success)
        {
            throw Failure($"The window {title} stayed open.", screen: true);
        }
    }

    private Window? OpenWindow(string title) =>
        TopLevelWindow(title)
        ?? Window.FindFirstChild(condition => condition.ByControlType(ControlType.Window).And(condition.ByName(title)))
            ?.AsWindow();

    // Query the name with the window, since a closing window can expire before a later property read.
    private Window? TopLevelWindow(string title) =>
        _automation.GetDesktop().FindFirstChild(condition => condition.ByControlType(ControlType.Window)
            .And(condition.ByProcessId(_application.ProcessId)).And(condition.ByName(title)))?.AsWindow();

    private InvalidOperationException Failure(string message, bool screen = false)
    {
        Screenshot("failure-" + DateTime.UtcNow.ToString("HHmmssfff", System.Globalization.CultureInfo.InvariantCulture), screen: screen);
        var crash = Path.Combine(DataFolder, "crash.log");
        var log = File.Exists(crash) ? Environment.NewLine + File.ReadAllText(crash) : string.Empty;
        var exited = _application.HasExited ? " The app has exited." : string.Empty;
        return new InvalidOperationException(message + exited + NewestCrashReport() + log);
    }

    private string NewestCrashReport()
    {
        try
        {
            var folder = Path.Combine(DataFolder, "crashes");
            var report = Directory.Exists(folder)
                ? Directory.GetFiles(folder, "crash-*.txt").Order(StringComparer.Ordinal).LastOrDefault()
                : null;
            return report is null ? string.Empty : Environment.NewLine + File.ReadAllText(report);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return string.Empty;
        }
    }

    // A status has no UIA Name while its text is empty, and FlaUI's Name throws for it then.
    public static string TextOf(AutomationElement element) => element.Properties.Name.ValueOrDefault ?? string.Empty;

    public static string WaitForText(AutomationElement element, Func<string, bool> done)
    {
        var text = string.Empty;
        Retry.WhileFalse(
            () =>
            {
                text = TextOf(element);
                return done(text);
            },
            Wait,
            throwOnTimeout: false);
        return text;
    }

    // Saved under TABLEPRO_UI_SCREENSHOTS/<theme>/ when the variable is set, for the pull request.
    public void Screenshot(string name, Window? window = null, bool screen = false)
    {
        var root = Environment.GetEnvironmentVariable("TABLEPRO_UI_SCREENSHOTS");
        if (string.IsNullOrEmpty(root))
        {
            return;
        }

        Thread.Sleep(500);
        var folder = Path.Combine(root, Theme.ToLowerInvariant());
        Directory.CreateDirectory(folder);
        if (screen || _application.HasExited)
        {
            Capture.Screen().ToFile(Path.Combine(folder, name + ".png"));
            return;
        }

        Capture.Element(window ?? Window).ToFile(Path.Combine(folder, name + ".png"));
    }

    public IReadOnlyList<string> ScanAccessibility()
    {
        var config = Axe.Windows.Automation.Config.Builder
            .ForProcessId(_application.ProcessId)
            .Build();
        var scanner = Axe.Windows.Automation.ScannerFactory.CreateScanner(config);
        var output = scanner.Scan(null);

        var errors = new List<string>();
        foreach (var windowOutput in output.WindowScanOutputs)
        {
            foreach (var error in windowOutput.Errors.Where(error => !IsPopupInputPane(error)))
            {
                var rule = error.Rule;
                errors.Add($"[{rule.ID}] {rule.Description} at {Describe(error.Element)} in {Describe(error.Element?.Parent)}");
            }
        }

        return errors;
    }

    // WinUI puts a pane as large as the screen in the window of each popup that can leave its app's window.
    private static bool IsPopupInputPane(Axe.Windows.Automation.ScanResult error) =>
        error.Rule.ID.ToString() == "BoundingRectangleCompletelyObscuresContainer"
        && ClassOf(error.Element) == "InputSiteWindowClass"
        && ClassOf(error.Element?.Parent) == "Microsoft.UI.Content.PopupWindowSiteBridge";

    private static string? ClassOf(Axe.Windows.Automation.ElementInfo? element) =>
        element?.Properties?.GetValueOrDefault("ClassName");

    private static readonly string[] ScannedProperties =
        ["Name", "AutomationId", "ClassName", "ControlType", "BoundingRectangle"];

    private static string Describe(Axe.Windows.Automation.ElementInfo? element) =>
        element?.Properties is { } properties
            ? string.Join(' ', ScannedProperties.Select(key => $"{key}={properties.GetValueOrDefault(key)}"))
            : "(unknown)";

    public void Close()
    {
        Window.Close();
        Retry.WhileFalse(() => _application.HasExited, Wait, throwOnTimeout: false);
    }

    public bool HasExited => _application.HasExited;

    public int ExitCode => _application.ExitCode;

    // As Restart Manager ends the app for an update, which asks nothing.
    public void EndSession()
    {
        Assert.True(PostMessage(Window.Properties.NativeWindowHandle.Value, EndSessionMessage, 1, 1));
        Retry.WhileFalse(() => _application.HasExited, Wait, throwOnTimeout: false);
    }

    [LibraryImport("user32.dll", EntryPoint = "PostMessageW")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool PostMessage(IntPtr window, uint message, nuint wParam, nint lParam);

    // As a crash, Task Manager or a power cut ends it: nothing runs on the way out.
    public void Kill()
    {
        _application.Kill();
        Retry.WhileFalse(() => _application.HasExited, Wait, throwOnTimeout: false);
    }

    public void Dispose()
    {
        if (!_application.HasExited)
        {
            if (Window.IsAvailable)
            {
                Window.Close();
            }

            if (!Retry.WhileFalse(ExitedOrAsked, TimeSpan.FromSeconds(5), throwOnTimeout: false, ignoreException: true).Success)
            {
                _application.Kill();
            }
        }

        _application.Dispose();
        _automation.Dispose();
    }

    // A test may leave edits in a connection form, and the app asks about them before it quits.
    private bool ExitedOrAsked()
    {
        if (_application.HasExited)
        {
            return true;
        }

        if ((OpenWindow("New connection") ?? OpenWindow("Edit connection")) is { } form)
        {
            TryFind("SecondaryButton", form)?.AsButton().Invoke();
        }

        return false;
    }
}
