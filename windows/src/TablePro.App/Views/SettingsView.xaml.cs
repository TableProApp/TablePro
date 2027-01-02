using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid.Model;
using TablePro.Editor;
using TablePro.Editor.Model;
using TablePro.Graphics;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

// Settings apply as they change, as the Windows settings guidance has them; there is no Save.
public sealed partial class SettingsView : UserControl
{
    public static readonly Uri DocumentationUri = new("https://docs.tablepro.app");
    public static readonly Uri UsageDataUri = new("https://docs.tablepro.app/account/usage-data");
    public static readonly Uri IssuesUri = new("https://github.com/TableProApp/TablePro/issues/new/choose");

    private readonly Workbench _workbench;
    private readonly IShell _shell;
    // SettingsExpander.Items is a plain List its ItemsRepeater never watches, so a change after the first layout
    // never showed; these say each change.
    private readonly ExpanderItems _planFeatures = [];
    private readonly ExpanderItems _devices = [];
    private readonly ExpanderItems _mcpClients = [];
    private bool _loading;
    private bool _accountBusy;
    private CoreError? _accountError;
    private int _devicesGeneration;
    private SettingsPage? _page;

    internal SettingsView(Workbench workbench, IShell shell)
    {
        _workbench = workbench;
        _shell = shell;
        InitializeComponent();
        SwitchTo(SettingsPage.General);
        SizeChanged += OnSizeChanged;
        PlanFeaturesExpander.ItemsSource = _planFeatures;
        DevicesExpander.ItemsSource = _devices;
        McpClientsExpander.ItemsSource = _mcpClients;
        VersionText.Text = Strings.Format("VersionText", AppStorage.Version);
        DataFolderCard.Description = workbench.Folder;
        ShowLicenseLinks();
        Load();
        ShowAccount();
        // The workbench outlives the page only while the window is open, so the page listens while it is shown.
        Loaded += (_, _) =>
        {
            _workbench.AccountChanged -= OnAccountChanged;
            _workbench.AccountChanged += OnAccountChanged;
            _workbench.McpChanged -= OnMcpChanged;
            _workbench.McpChanged += OnMcpChanged;
            _workbench.Updates.Changed -= OnUpdatesChanged;
            _workbench.Updates.Changed += OnUpdatesChanged;
            _workbench.SyncChanged -= OnSyncChanged;
            _workbench.SyncChanged += OnSyncChanged;
            _workbench.PolicyChanged -= OnSyncChanged;
            _workbench.PolicyChanged += OnSyncChanged;
            _workbench.PolicyChanged -= OnUsageDataPolicyChanged;
            _workbench.PolicyChanged += OnUsageDataPolicyChanged;
            _workbench.SettingsSynced -= OnSettingsSynced;
            _workbench.SettingsSynced += OnSettingsSynced;
            _workbench.TeamLibraryChanged -= OnSyncChanged;
            _workbench.TeamLibraryChanged += OnSyncChanged;
            _workbench.TeamVaults.Changed -= OnSyncChanged;
            _workbench.TeamVaults.Changed += OnSyncChanged;
            // The Team keys card shows once the teams are read.
            _workbench.RefreshTeamLibrary();
            ShowAccount();
            ShowSync();
            ShowMcp();
            ShowUpdateState();
            ShowUsageData();
            ShowGuideChoices();
        };
        Unloaded += (_, _) =>
        {
            _workbench.AccountChanged -= OnAccountChanged;
            _workbench.McpChanged -= OnMcpChanged;
            _workbench.Updates.Changed -= OnUpdatesChanged;
            _workbench.SyncChanged -= OnSyncChanged;
            _workbench.PolicyChanged -= OnSyncChanged;
            _workbench.PolicyChanged -= OnUsageDataPolicyChanged;
            _workbench.SettingsSynced -= OnSettingsSynced;
            _workbench.TeamLibraryChanged -= OnSyncChanged;
            _workbench.TeamVaults.Changed -= OnSyncChanged;
        };
    }

    public void ShowAbout()
    {
        AboutExpander.IsExpanded = true;
        BringIntoView(SettingsPage.Updates, AboutExpander);
    }

    public void ShowCard(SettingsPage page, string cardKey)
    {
        if (FindName(cardKey) is FrameworkElement card)
        {
            BringIntoView(page, card);
        }
    }

    public void ShowPage(SettingsPage page)
    {
        if (SwitchTo(page))
        {
            Scroller.ChangeView(null, 0, null, disableAnimation: true);
        }
    }

    // What F6 moves between: the list, on the page shown, then the page.
    internal IReadOnlyList<WindowPane> Panes() =>
    [
        new WindowPane(PageList, () => (PageList.SelectedItem as Control)?.Focus(FocusState.Keyboard)),
        new WindowPane(Scroller),
    ];

    // False when the page already shows, as it does once the list reports a choice made here.
    private bool SwitchTo(SettingsPage page)
    {
        if (page == _page)
        {
            return false;
        }

        _page = page;
        var name = page.ToString();
        foreach (var panel in PagesHost.Children.OfType<StackPanel>())
        {
            panel.Visibility = panel.Tag as string == name ? Visibility.Visible : Visibility.Collapsed;
        }

        var item = PageList.MenuItems.OfType<NavigationViewItem>().First(entry => entry.Tag as string == name);
        PageTitle.Text = item.Content as string ?? string.Empty;
        PageList.SelectedItem = item;
        return true;
    }

    private void OnPageSelected(NavigationView sender, NavigationViewSelectionChangedEventArgs args)
    {
        if (sender.SelectedItem is NavigationViewItem { Tag: string tag })
        {
            ShowPage(Enum.Parse<SettingsPage>(tag));
        }
    }

    private void OnSizeChanged(object sender, SizeChangedEventArgs e) =>
        PageList.PaneDisplayMode = AdaptiveLayout.SettingsListBeside(e.NewSize.Width)
            ? NavigationViewPaneDisplayMode.Left
            : NavigationViewPaneDisplayMode.Top;

    // Settings may have just opened with no layout yet, and an expander makes its cards only near the viewport. The caller
    // names the page, since a card has no Parent to find it by until Settings has loaded.
    private void BringIntoView(SettingsPage page, FrameworkElement card)
    {
        SwitchTo(page);
        if (card.IsLoaded)
        {
            UpdateLayout();
            card.StartBringIntoView();
            return;
        }

        card.Loaded += OnLoaded;

        void OnLoaded(object sender, RoutedEventArgs args)
        {
            card.Loaded -= OnLoaded;
            DispatcherQueue.TryEnqueueUi(card.StartBringIntoView);
        }
    }

    // A key or model being typed stays unless the pull changed the assistant's own settings.
    private void OnSettingsSynced(object? sender, SettingsSyncedEventArgs e) =>
        Load(assistant: e.Categories.Contains("ai", StringComparer.Ordinal));

    private void Load(bool assistant = true)
    {
        _loading = true;
        var settings = _workbench.Settings;
        ThemeBox.SelectedIndex = settings.Theme switch
        {
            AppTheme.Light => 0,
            AppTheme.Dark => 1,
            _ => 2,
        };
        ReopenSwitch.IsOn = settings.ReopenSession;
        FontSizeBox.Value = settings.EditorFontSize;
        RowLimitBox.Value = settings.RowLimit;
        TimeoutBox.Value = settings.QueryTimeoutSeconds;
        ScriptErrorBox.SelectedItem = ScriptErrorBox.Items
            .OfType<ComboBoxItem>()
            .First(item => item.Tag is string tag && tag == settings.ScriptErrorPolicy.ToString());
        // A size the file holds that the list does not offer is shown too, so the box never reads empty.
        PageSizeBox.Items.Clear();
        foreach (var size in AppSettings.PageSizeChoices.Append(settings.PageSize).Distinct().Order())
        {
            PageSizeBox.Items.Add(new ComboBoxItem { Content = Strings.Plural("PageSizeOption", size, size), Tag = size });
        }

        PageSizeBox.SelectedItem = PageSizeBox.Items
            .OfType<ComboBoxItem>()
            .First(item => item.Tag is int size && size == settings.PageSize);
        ResultsKeptBox.Items.Clear();
        foreach (var kept in AppSettings.ResultsKeptChoices.Append(settings.ResultSetsKeptPerRun).Distinct().Order())
        {
            ResultsKeptBox.Items.Add(new ComboBoxItem { Content = ResultsKeptLabel(kept), Tag = kept });
        }

        ResultsKeptBox.SelectedItem = ResultsKeptBox.Items
            .OfType<ComboBoxItem>()
            .First(item => item.Tag is int kept && kept == settings.ResultSetsKeptPerRun);
        CountThresholdBox.Items.Clear();
        var thresholds = AppSettings.CountThresholdChoices.Append(settings.CountRowsIfEstimateLessThan);
        foreach (var threshold in thresholds.Distinct().Order())
        {
            CountThresholdBox.Items.Add(new ComboBoxItem { Content = ThresholdLabel(threshold), Tag = threshold });
        }

        CountThresholdBox.SelectedItem = CountThresholdBox.Items
            .OfType<ComboBoxItem>()
            .First(item => item.Tag is long threshold && threshold == settings.CountRowsIfEstimateLessThan);
        FillFamilies(FontFamilyBox, SqlEditor.InstalledFontFamilies(monospacedOnly: true), settings.EditorFontFamily, "FontFamilyDefault");
        WordWrapSwitch.IsOn = settings.WordWrap;
        StatementSwitch.IsOn = settings.HighlightCurrentStatement;
        FoldingSwitch.IsOn = settings.CodeFolding;
        VimSwitch.IsOn = settings.VimMode;
        TerminalSwitch.IsOn = settings.TerminalEnabled;
        ShowUsageData();
        FillSchemes(LightSchemeBox, dark: false, settings.EditorLightScheme);
        FillSchemes(DarkSchemeBox, dark: true, settings.EditorDarkScheme);
        FillFamilies(GridFontBox, SqlEditor.InstalledFontFamilies(monospacedOnly: false), settings.GridFontFamily, "GridFontDefault");
        GridFontSizeBox.Value = settings.GridFontSize;
        NullDisplayBox.Text = settings.NullDisplay;
        GridWrapSwitch.IsOn = settings.GridWrapText;
        SelectTag(GridRowHeightBox, settings.GridRowHeight.ToString());
        GridAlternateRowsSwitch.IsOn = settings.GridAlternateRows;
        SelectTag(GridDateFormatBox, settings.GridDateFormat.ToString());
        FillChoices(HistoryRetentionBox, AppSettings.HistoryRetentionChoices, settings.HistoryRetentionDays, RetentionLabel);
        FillChoices(HistoryMaxBox, AppSettings.HistoryMaxEntriesChoices, settings.HistoryMaxEntries, MaxEntriesLabel);
        NotifySwitch.IsOn = settings.NotifyLongWork;
        FillChoices(NotifyAfterBox, AppSettings.NotifyAfterChoices, settings.NotifyAfterSeconds, NotifyAfterLabel);
        NotifyAfterCard.IsEnabled = settings.NotifyLongWork;
        ShowNotificationState();
        if (assistant)
        {
            LoadAssistant();
        }

        LoadMcp();
        LoadUpdates();
        LoadSync();
        _loading = false;
    }

    // TablePro first, then the presets the core has for Windows; first names an app the user came from, listed on top.
    internal static void FillPresets(ComboBox box, string? saved, string? first = null)
    {
        ArgumentNullException.ThrowIfNull(box);
        box.Items.Clear();
        box.Items.Add(new ComboBoxItem { Content = Strings.Get("ShortcutPresetTablePro"), Tag = string.Empty });
        IReadOnlyList<KeymapPresetInfo> presets;
        try
        {
            presets = TableProCore.KeymapPresets(KeymapPlatform.Windows);
        }
        catch (TableProException)
        {
            presets = [];
        }

        foreach (var preset in presets.OrderBy(preset => preset.Name == first ? 0 : 1))
        {
            box.Items.Add(new ComboBoxItem { Content = preset.Name, Tag = preset.Id });
        }

        box.SelectedItem = box.Items
            .OfType<ComboBoxItem>()
            .FirstOrDefault(item => item.Tag is string id && id == (saved ?? string.Empty))
            ?? box.Items[0];
    }

    // The setup guide writes these too, so the page shows them again each time it comes back.
    private void ShowGuideChoices()
    {
        _loading = true;
        var settings = _workbench.Settings;
        ThemeBox.SelectedIndex = settings.Theme switch
        {
            AppTheme.Light => 0,
            AppTheme.Dark => 1,
            _ => 2,
        };
        VimSwitch.IsOn = settings.VimMode;
        TerminalSwitch.IsOn = settings.TerminalEnabled;
        _loading = false;
    }

    // Windows turns the app's notifications on and off outside it, so this is read again as the window comes back.
    internal void ShowNotificationState()
    {
        var off = _workbench.Settings.NotifyLongWork && !FinishNotifications.AreAllowed;
        NotificationsOffBar.IsOpen = off;
        NotificationsOffBar.Visibility = off ? Visibility.Visible : Visibility.Collapsed;
    }

    private static string NotifyAfterLabel(int seconds) => seconds < 60
        ? Strings.Plural("NotifyAfterSeconds", seconds, seconds)
        : Strings.Plural("NotifyAfterMinutes", seconds / 60, seconds / 60);

    private void OnNotifyToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var notify = NotifySwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { NotifyLongWork = notify });
            NotifyAfterCard.IsEnabled = notify;
            ShowNotificationState();
        }
    }

    private void OnNotifyAfterChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && NotifyAfterBox.SelectedItem is ComboBoxItem { Tag: int seconds })
        {
            _workbench.UpdateSettings(settings => settings with { NotifyAfterSeconds = seconds });
        }
    }

    // The app's own choice first, then each installed family; a saved family no longer installed still shows.
    private static void FillFamilies(ComboBox box, IReadOnlyList<string> installed, string? saved, string defaultKey)
    {
        box.Items.Clear();
        box.Items.Add(new ComboBoxItem { Content = Strings.Get(defaultKey), Tag = string.Empty });
        var families = saved is null || installed.Contains(saved, StringComparer.OrdinalIgnoreCase)
            ? installed
            : [saved, .. installed];
        foreach (var family in families)
        {
            box.Items.Add(new ComboBoxItem
            {
                Content = family,
                Tag = family,
                FontFamily = new Microsoft.UI.Xaml.Media.FontFamily(family),
            });
        }

        box.SelectedItem = box.Items
            .OfType<ComboBoxItem>()
            .FirstOrDefault(item => string.Equals(item.Tag as string, saved ?? string.Empty, StringComparison.OrdinalIgnoreCase))
            ?? box.Items[0];
    }

    // An id no scheme has draws the default colors, so it shows as Default.
    private static void FillSchemes(ComboBox box, bool dark, string? saved)
    {
        box.Items.Clear();
        box.Items.Add(new ComboBoxItem { Content = Strings.Get("ColorSchemeDefault"), Tag = string.Empty });
        var schemes = ColorSchemes.All
            .Where(scheme => scheme.IsDark == dark)
            .OrderBy(scheme => scheme.Name, StringComparer.CurrentCulture);
        foreach (var scheme in schemes)
        {
            box.Items.Add(new ComboBoxItem { Content = scheme.Name, Tag = scheme.Id });
        }

        box.SelectedItem = box.Items
            .OfType<ComboBoxItem>()
            .FirstOrDefault(item => item.Tag is string id && id.Length > 0 && id == saved)
            ?? box.Items[0];
    }

    private static void FillChoices(ComboBox box, IReadOnlyList<int> choices, int saved, Func<int, string> label)
    {
        box.Items.Clear();
        // A value the file holds that the list does not offer shows too, so the box never reads empty.
        foreach (var choice in choices.Append(saved).Distinct().OrderBy(choice => choice == 0 ? int.MaxValue : choice))
        {
            box.Items.Add(new ComboBoxItem { Content = label(choice), Tag = choice });
        }

        box.SelectedItem = box.Items.OfType<ComboBoxItem>().First(item => item.Tag is int value && value == saved);
    }

    private static string RetentionLabel(int days) => days switch
    {
        0 => Strings.Get("HistoryRetentionForever"),
        365 => Strings.Get("HistoryRetentionYear"),
        _ => Strings.Plural("HistoryRetentionDays", days, days),
    };

    private static string MaxEntriesLabel(int entries) => entries == 0
        ? Strings.Get("HistoryMaxUnlimited")
        : Strings.Format("HistoryMaxOption", entries);

    private static string ResultsKeptLabel(int kept) => kept == 0
        ? Strings.Get("ResultsKeptNoLimit")
        : Strings.Format("ResultsKeptOption", kept);

    private static string ThresholdLabel(long threshold) => threshold == AppSettings.AlwaysCount
        ? Strings.Get("CountThresholdAlways")
        : Strings.Format("CountThresholdOption", threshold);

    private void OnScriptErrorChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading || ScriptErrorBox.SelectedItem is not ComboBoxItem { Tag: string tag })
        {
            return;
        }

        var policy = Enum.Parse<ScriptErrorPolicy>(tag);
        _workbench.UpdateSettings(settings => settings with { ScriptErrorPolicy = policy });
    }

    private void OnThemeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading || ThemeBox.SelectedItem is not ComboBoxItem { Tag: string tag })
        {
            return;
        }

        var theme = Enum.Parse<AppTheme>(tag);
        _workbench.UpdateSettings(settings => settings with { Theme = theme });
    }

    private void OnReopenToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var reopen = ReopenSwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { ReopenSession = reopen });
        }
    }

    private void OnFontSizeChanged(NumberBox sender, NumberBoxValueChangedEventArgs args)
    {
        if (!_loading && !double.IsNaN(args.NewValue))
        {
            _workbench.UpdateSettings(settings => settings with { EditorFontSize = args.NewValue });
        }
    }

    private void OnFontFamilyChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && FontFamilyBox.SelectedItem is ComboBoxItem { Tag: string family })
        {
            _workbench.UpdateSettings(settings => settings with { EditorFontFamily = family.Length == 0 ? null : family });
        }
    }

    private void OnWordWrapToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var wrap = WordWrapSwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { WordWrap = wrap });
        }
    }

    private void OnStatementToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var highlight = StatementSwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { HighlightCurrentStatement = highlight });
        }
    }

    private void OnFoldingToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var folding = FoldingSwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { CodeFolding = folding });
        }
    }

    private void OnVimToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var vim = VimSwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { VimMode = vim });
        }
    }

    // Kept on this PC only; turning it off closes every terminal tab (docs/decisions/0048-terminal-tabs.md).
    private void OnTerminalToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var enabled = TerminalSwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { TerminalEnabled = enabled });
        }
    }

    private void OnShortcutsCard(object sender, RoutedEventArgs e) => _shell.ShowKeyboardShortcuts();

    private void OnLightSchemeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && LightSchemeBox.SelectedItem is ComboBoxItem { Tag: string id })
        {
            _workbench.UpdateSettings(settings => settings with { EditorLightScheme = id.Length == 0 ? null : id });
        }
    }

    private void OnDarkSchemeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && DarkSchemeBox.SelectedItem is ComboBoxItem { Tag: string id })
        {
            _workbench.UpdateSettings(settings => settings with { EditorDarkScheme = id.Length == 0 ? null : id });
        }
    }

    private void OnGridFontChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && GridFontBox.SelectedItem is ComboBoxItem { Tag: string family })
        {
            _workbench.UpdateSettings(settings => settings with { GridFontFamily = family.Length == 0 ? null : family });
        }
    }

    private void OnGridFontSizeChanged(NumberBox sender, NumberBoxValueChangedEventArgs args)
    {
        if (!_loading && !double.IsNaN(args.NewValue))
        {
            _workbench.UpdateSettings(settings => settings with { GridFontSize = args.NewValue });
        }
    }

    // An empty box shows NULL in the grid without writing NULL into the box while it is being typed in.
    private void OnNullDisplayChanged(object sender, TextChangedEventArgs e)
    {
        if (!_loading)
        {
            var text = NullDisplayBox.Text;
            _workbench.UpdateSettings(settings => settings with { NullDisplay = text });
        }
    }

    private void OnGridWrapToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var wrap = GridWrapSwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { GridWrapText = wrap });
        }
    }

    private void OnGridRowHeightChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && GridRowHeightBox.SelectedItem is ComboBoxItem { Tag: string tag })
        {
            var height = Enum.Parse<GridRowHeight>(tag);
            _workbench.UpdateSettings(settings => settings with { GridRowHeight = height });
        }
    }

    private void OnGridAlternateRowsToggled(object sender, RoutedEventArgs e)
    {
        if (!_loading)
        {
            var stripes = GridAlternateRowsSwitch.IsOn;
            _workbench.UpdateSettings(settings => settings with { GridAlternateRows = stripes });
        }
    }

    private void OnGridDateFormatChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && GridDateFormatBox.SelectedItem is ComboBoxItem { Tag: string tag })
        {
            var format = Enum.Parse<GridDateFormat>(tag);
            _workbench.UpdateSettings(settings => settings with { GridDateFormat = format });
        }
    }

    private static void SelectTag(ComboBox box, string tag) =>
        box.SelectedItem = box.Items.OfType<ComboBoxItem>().First(item => item.Tag is string held && held == tag);

    private void OnHistoryRetentionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && HistoryRetentionBox.SelectedItem is ComboBoxItem { Tag: int days })
        {
            _workbench.UpdateSettings(settings => settings with { HistoryRetentionDays = days });
        }
    }

    private void OnHistoryMaxChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && HistoryMaxBox.SelectedItem is ComboBoxItem { Tag: int entries })
        {
            _workbench.UpdateSettings(settings => settings with { HistoryMaxEntries = entries });
        }
    }

    // Every connection's runs go, pinned ones included, so it asks first and Cancel is the default.
    private async void OnClearHistory(object sender, RoutedEventArgs e)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = XamlRoot,
            RequestedTheme = ActualTheme,
            Title = Strings.Get("ClearHistoryTitle"),
            Content = Strings.Get("ClearHistoryMessage"),
            PrimaryButtonText = Strings.Get("ClearHistoryConfirm"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        if (await WindowDialogs.ShowAsync(dialog, this).ConfigureAwait(true) != ContentDialogResult.Primary)
        {
            return;
        }

        ClearHistoryButton.IsEnabled = false;
        try
        {
            ClearHistoryCard.Description = Strings.Get(
                await _workbench.ClearHistoryAsync().ConfigureAwait(true) ? "ClearHistoryDone" : "ClearHistoryUnavailable");
        }
        catch (TableProException exception)
        {
            ClearHistoryCard.Description = Strings.Error(exception.Error);
        }
        finally
        {
            ClearHistoryButton.IsEnabled = true;
        }
    }

    private void OnRowLimitChanged(NumberBox sender, NumberBoxValueChangedEventArgs args)
    {
        if (!_loading && !double.IsNaN(args.NewValue))
        {
            _workbench.UpdateSettings(settings => settings with { RowLimit = (int)args.NewValue });
        }
    }

    private void OnPageSizeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && PageSizeBox.SelectedItem is ComboBoxItem { Tag: int size })
        {
            _workbench.UpdateSettings(settings => settings with { PageSize = size });
        }
    }

    private void OnResultsKeptChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && ResultsKeptBox.SelectedItem is ComboBoxItem { Tag: int kept })
        {
            _workbench.UpdateSettings(settings => settings with { ResultSetsKeptPerRun = kept });
        }
    }

    private void OnCountThresholdChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && CountThresholdBox.SelectedItem is ComboBoxItem { Tag: long threshold })
        {
            _workbench.UpdateSettings(settings => settings with { CountRowsIfEstimateLessThan = threshold });
        }
    }

    private void OnTimeoutChanged(NumberBox sender, NumberBoxValueChangedEventArgs args)
    {
        if (!_loading && !double.IsNaN(args.NewValue))
        {
            _workbench.UpdateSettings(settings => settings with { QueryTimeoutSeconds = (int)args.NewValue });
        }
    }

    // The plan's answer for TablePro Sync follows the account.
    private void OnAccountChanged(object? sender, EventArgs e)
    {
        ShowAccount();
        ShowSync();
    }

    // One card names the account and holds its one action; the notice above it says what needs doing.
    private void ShowAccount()
    {
        var panel = _workbench.AccountPanel;
        var server = _workbench.AccountServerPanel;
        var signedIn = panel.Stage == AccountStage.SignedIn;
        AccountCard.Header = (signedIn, panel.Title, server) switch
        {
            (true, { } title, _) => title,
            (false, _, { IsCompany: true, Host: { } host }) => Strings.Format("AccountSignInTo", host),
            _ => Strings.Get("AccountTitle"),
        };
        AccountCard.Description = panel.Stage switch
        {
            AccountStage.Unavailable when _workbench.AccountFailure is { } failure => Strings.Error(failure),
            AccountStage.SigningIn => Strings.Get("AccountSigningIn"),
            AccountStage.SignedIn when PlanText(AccountPlan.Of(_workbench.AccountStatus, server.OnTablePro)) is { } plan =>
                Strings.Format("AccountSignedInDescription", panel.Email ?? string.Empty, plan),
            AccountStage.SignedIn => panel.Email ?? string.Empty,
            AccountStage.Offline => Strings.Get("AccountOffline"),
            _ when server is { IsCompany: true, IsManaged: true } => Strings.Get("AccountManagedSignedOut"),
            _ when server.IsCompany => Strings.Get("AccountCompanySignedOut"),
            _ => Strings.Get("AccountSignedOut"),
        };
        AccountButton.Content = Strings.Get(panel.Stage switch
        {
            AccountStage.SigningIn => "Cancel",
            AccountStage.SignedIn => "AccountSignOut",
            _ => "AccountSignIn",
        });
        AccountButton.Visibility = panel.Stage == AccountStage.Unavailable ? Visibility.Collapsed : Visibility.Visible;
        AccountButton.IsEnabled = !_accountBusy;
        var busy = _accountBusy || panel.Stage == AccountStage.SigningIn;
        AccountProgress.IsActive = busy;
        AccountProgress.Visibility = busy ? Visibility.Visible : Visibility.Collapsed;
        AccountRefreshButton.IsEnabled = !_accountBusy;
        AccountDetails.Visibility = signedIn ? Visibility.Visible : Visibility.Collapsed;
        DevicesExpander.Visibility = signedIn ? Visibility.Visible : Visibility.Collapsed;
        ShowAccountServer(server);
        ShowPlanFeatures(panel);
        ShowAccountNotice(panel);
    }

    // An error a press here met comes first, then the account's own problem.
    private void ShowAccountNotice(AccountPanel panel)
    {
        if (AccountNotice(panel) is not { } notice)
        {
            AccountBar.IsOpen = false;
            AccountBar.Visibility = Visibility.Collapsed;
            return;
        }

        var (title, message, severity, action) = notice;
        var changed = AccountBar.Message != message || !AccountBar.IsOpen;
        AccountBar.Title = title;
        AccountBar.Message = message;
        AccountBar.Severity = severity;
        AccountBar.ActionButton = action;
        AccountBar.Visibility = Visibility.Visible;
        if (changed)
        {
            // Narrator reads an InfoBar when it opens, not when its text changes.
            AccountBar.IsOpen = false;
            AccountBar.IsOpen = true;
        }
    }

    private (string Title, string Message, InfoBarSeverity Severity, Button? Action)? AccountNotice(AccountPanel panel)
    {
        if (_accountError is { } error)
        {
            return (Strings.Get("AccountErrorTitle"), Strings.Error(error), InfoBarSeverity.Error, null);
        }

        switch (panel.Notice)
        {
            case { Kind: AccountNoticeKind.Expired }:
                return (
                    Strings.Get("AccountExpiredTitle"),
                    Strings.Get("AccountExpiredMessage"),
                    InfoBarSeverity.Warning,
                    NoticeButton("AccountRefresh", OnAccountRefresh));
            case { Kind: AccountNoticeKind.RefreshFailed, Code: var code }:
                var failed = code ?? string.Empty;
                return (
                    Strings.Get("AccountRefreshFailedTitle"),
                    Strings.Error(new CoreError(failed, [failed], failed, null, null)),
                    InfoBarSeverity.Warning,
                    NoticeButton("AccountTryAgain", OnAccountRefresh));
            case { Kind: AccountNoticeKind.DeviceLimitReached }:
                return (
                    Strings.Get("DeviceLimitTitle"),
                    Strings.Get("AccountDeviceLimitMessage"),
                    InfoBarSeverity.Error,
                    NoticeButton("AccountRemoveDevice", OnRemoveDevice));
            case { Kind: AccountNoticeKind.NotRemembered }:
                return (
                    Strings.Get("AccountNotRememberedTitle"),
                    Strings.Get("AccountNotRememberedMessage"),
                    InfoBarSeverity.Informational,
                    null);
            case { Kind: AccountNoticeKind.RemovedFromAccount }:
                return (
                    Strings.Get("AccountRemovedTitle"),
                    Strings.Get("AccountRemovedMessage"),
                    InfoBarSeverity.Warning,
                    null);
            case { Kind: AccountNoticeKind.SignInRefused }:
                return (
                    Strings.Get("AccountSignedOutTitle"),
                    Strings.Get("AccountSignInRefusedMessage"),
                    InfoBarSeverity.Warning,
                    null);
            case { Kind: AccountNoticeKind.SignedOutElsewhere }:
                return (
                    Strings.Get("AccountSignedOutTitle"),
                    Strings.Get("AccountSignedOutElsewhereMessage"),
                    InfoBarSeverity.Informational,
                    null);
            default:
                return null;
        }
    }

    // Each license's plan in the macOS app's words, or Free; null names no plan.
    private static string? PlanText(AccountPlan plan) => plan switch
    {
        { IsFree: true } => Strings.Get("AccountPlanFree"),
        { Plans.Count: > 0 } => Strings.ListAnd([.. plan.Plans.Select(code => Strings.Get(code switch
        {
            "starter" => "AccountPlanPro",
            "team" => "AccountPlanTeam",
            _ => "AccountPlanPaid",
        }))]),
        _ => null,
    };

    private static Button NoticeButton(string text, RoutedEventHandler click)
    {
        var button = new Button { Content = Strings.Get(text) };
        AutomationProperties.SetAutomationId(button, "AccountBarAction");
        button.Click += click;
        return button;
    }

    private async void OnAccountButton(object sender, RoutedEventArgs e)
    {
        switch (_workbench.AccountPanel.Stage)
        {
            case AccountStage.SigningIn:
                _workbench.CancelSignIn();
                break;
            case AccountStage.SignedIn:
                await SignOutAsync();
                break;
            default:
                await StartSignInAsync();
                break;
        }
    }

    // Team Library edits not uploaded are settled first, then this computer's keys are erased before the sign-in is
    // revoked; when they could not be, the person decides (core ADR 0056, Sign Out). The account's Team Library data
    // goes once it signed out, through the service of the sign-in that ended (TeamSignOutFlow).
    private async Task SignOutAsync()
    {
        if (_accountBusy)
        {
            return;
        }

        var session = _workbench.SignInSession;
        var leaving = _workbench.SignedInTeamLibraryOwner;
        _accountBusy = true;
        ShowAccount();
        // A lapsed or unverified plan may still hold edits this computer cannot list without the service.
        var hadTeamLibrary = _workbench.TeamLibrary.Teams.Count > 0
            || _workbench.TeamLibrary.Unsent.Count > 0
            || _workbench.Gate(PlanFeatures.TeamLibrary) is not { Kind: LicenseNoticeKind.NeedsPlan };
        using var flow = new TeamSignOutFlow(
            _workbench.Sync.LeaseAsync,
            () => _workbench.Sync.OpenFailure,
            _workbench.Sync.GetKeyFlowsAsync,
            () => _workbench.SignInSession == session,
            hadTeamLibrary,
            question => TeamDialogs.SignOutUnsentAsync(this, question),
            reason =>
            {
                CrashLog.Note("keys sign out", reason.Code);
                return KeyDialogs.SignOutFailedAsync(this, reason);
            });
        try
        {
            bool erased;
            try
            {
                erased = await flow.BeforeSignOutAsync();
            }
            finally
            {
                _accountBusy = false;
            }

            // Another sign-in meanwhile was not the one asked to end, and its keys were not erased.
            if (!erased || _workbench.SignInSession != session)
            {
                return;
            }

            await RunAccountAsync(account => account.SignOutAsync());
            if (_workbench.SignInSession != session)
            {
                _workbench.TableMemories.ForgetTeams();
                if (await flow.AfterSignOutAsync() is { } failure)
                {
                    CrashLog.Note("team library delete", failure.Code);
                    _accountError ??= failure;
                }
            }

            if (flow.Deleted is not null && leaving is not null)
            {
                _workbench.TeamLibraryOwners.Deleted(leaving);
            }
        }
        finally
        {
            ShowAccount();
        }
    }

    private async Task StartSignInAsync()
    {
        _accountError = null;
        try
        {
            await _workbench.SignInAsync();
        }
        catch (TableProException exception)
        {
            _accountError = exception.Error;
        }

        ShowAccount();
    }

    private async void OnAccountRefresh(object sender, RoutedEventArgs e) =>
        await RunAccountAsync(account => account.RefreshAsync());

    private async void OnRemoveDevice(object sender, RoutedEventArgs e)
    {
        if (_workbench.AccountPanel is { LimitDevices.Count: > 0 } panel
            && await DeviceLimitDialog.ShowAsync(this, _workbench, panel.LimitDevices) is { } failure)
        {
            _accountError = failure;
            ShowAccount();
        }
    }

    // One account call at a time from this page; the status it leaves shows when it ends, the error if it failed.
    private async Task RunAccountAsync(Func<TableProAccount, Task> call)
    {
        if (_accountBusy || await _workbench.GetAccountAsync() is not { } account)
        {
            return;
        }

        _accountBusy = true;
        _accountError = null;
        ShowAccount();
        try
        {
            await call(account);
        }
        catch (TableProException exception)
        {
            _accountError = exception.Error;
        }
        finally
        {
            _accountBusy = false;
            _workbench.ShowAccount(account.Status);
            ShowAccount();
        }
    }

    private async void OnManageAccount(object sender, RoutedEventArgs e) =>
        await Launcher.LaunchUriAsync(_workbench.Portal);

    private async void OnManageSharedLinks(object sender, RoutedEventArgs e) =>
        await Launcher.LaunchUriAsync(AccountSetup.SharedLinksPage(_workbench.Portal));

    // Read each time the list opens, since a device may have been removed on another one.
    private async void OnDevicesExpanded(object? sender, EventArgs e)
    {
        var generation = ++_devicesGeneration;
        _devices.Clear();
        DevicesProgress.IsActive = true;
        DevicesProgress.Visibility = Visibility.Visible;
        try
        {
            if (await _workbench.GetAccountAsync() is not { } account)
            {
                return;
            }

            var devices = await account.GetDevicesAsync();
            if (generation != _devicesGeneration)
            {
                return;
            }

            foreach (var device in AccountDevices.Ordered(devices))
            {
                _devices.Add(DeviceCard(device));
            }
        }
        catch (TableProException exception) when (generation == _devicesGeneration)
        {
            _devices.Add(new SettingsCard { Header = Strings.Error(exception.Error) });
        }
        finally
        {
            if (generation == _devicesGeneration)
            {
                DevicesProgress.IsActive = false;
                DevicesProgress.Visibility = Visibility.Collapsed;
            }
        }
    }

    private SettingsCard DeviceCard(AccountDevice device)
    {
        var card = new SettingsCard { Header = device.Name, Description = DeviceLimitDialog.DeviceText(device) };
        if (AccountDevices.CanRemove(device, DateTimeOffset.Now))
        {
            var remove = new Button { Content = Strings.Get("DeviceRemove") };
            AutomationProperties.SetName(remove, Strings.Format("DeviceRemoveName", device.Name));
            remove.Click += async (_, _) =>
            {
                remove.IsEnabled = false;
                await RemoveDeviceAsync(device, card);
                remove.IsEnabled = true;
            };
            card.Content = remove;
        }

        return card;
    }

    // A keyed account's row goes as End-to-end encryption removes one (core ADR 0051, Removals); any other asks first.
    private async Task RemoveDeviceAsync(AccountDevice device, SettingsCard card)
    {
        if (_accountBusy)
        {
            return;
        }

        var keys = new AccountKeysPage(_workbench.Sync.GetKeyFlowsAsync, _workbench.StepUp);
        _accountBusy = true;
        _accountError = null;
        ShowAccount();
        RowRemoval route;
        try
        {
            route = await keys.RouteRemovalAsync(device.Id, device.Name);
        }
        finally
        {
            _accountBusy = false;
        }

        if (route is RowRemoval.ByAccount)
        {
            if (!await KeyDialogs.ConfirmAsync(
                    this,
                    Strings.Format("DeviceRemoveTitle", device.Name),
                    Strings.Get("DeviceRemoveMessage"),
                    Strings.Get("DeviceRemove"),
                    "DeviceRemoveDialog"))
            {
                return;
            }

            await RunAccountAsync(async current =>
            {
                await current.RemoveDeviceAsync(device.Id);
                _devices.Remove(card);
            });
            if (_accountError is { } refused)
            {
                CrashLog.Note("device remove", refused.Code);
            }

            return;
        }

        _accountBusy = true;
        ShowAccount();
        try
        {
            _accountError = route switch
            {
                RowRemoval.NeedsKeys => KeyErrors.NeedsKeys,
                RowRemoval.Failed failed => failed.Error,
                RowRemoval.KeysHeld held => await KeyDialogs.RemoveKeyDeviceAsync(this, _workbench, keys, held.Device),
                _ => await KeyDialogs.RemoveKeylessRowAsync(this, _workbench, keys, device.Id, device.Name),
            };
        }
        finally
        {
            _accountBusy = false;
        }

        ShowAccount();
        if (DevicesExpander.IsExpanded)
        {
            OnDevicesExpanded(DevicesExpander, EventArgs.Empty);
        }
    }

    private async void OnDocumentation(object sender, RoutedEventArgs e) =>
        await Launcher.LaunchUriAsync(DocumentationUri);

    private async void OnReportIssue(object sender, RoutedEventArgs e) =>
        await Launcher.LaunchUriAsync(IssuesUri);

    // LaunchFolderPathAsync needs Windows 10 1903; this form runs on 1809.
    private async void OnOpenDataFolder(object sender, RoutedEventArgs e)
    {
        try
        {
            // A folder removed while the app runs is made again, as the app's next write would make it.
            Directory.CreateDirectory(_workbench.Folder);
            await Launcher.LaunchFolderAsync(await Windows.Storage.StorageFolder.GetFolderFromPathAsync(_workbench.Folder));
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            // The card names the folder, so it can still be opened by hand.
        }
    }
}
