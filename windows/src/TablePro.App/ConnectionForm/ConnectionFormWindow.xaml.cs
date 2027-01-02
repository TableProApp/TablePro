using Microsoft.UI.Composition.SystemBackdrops;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Graphics;
using TablePro.Interop;
using Windows.Foundation;
using Windows.Graphics;
using Windows.System;

namespace TablePro.App.ConnectionForm;

// FileKey: the key typed for a file, which its connect is given.
internal sealed record FormResult(SavedConnection Saved, bool Connect, bool ChangesConnect, ConnectionSecrets? FileKey);

// An edit of a team's copy went to the team: what the publish said.
internal sealed record TeamEditResult(TeamConnectionRow Row, TeamPublishOutcome Outcome);

// A separate window lets the form stay open while the workspace remains usable.
public sealed partial class ConnectionFormWindow : Window, IUnsavedForm
{
    private static readonly string[] Colors = ["", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate"];

    private readonly Workbench _workbench;
    // Native AOT trims OverlappedPresenter's wrapper, so AppWindow.Presenter reads back as its base type.
    private readonly OverlappedPresenter _presenter = OverlappedPresenter.Create();
    private readonly bool _isNew;
    private readonly SavedConnection? _existing;
    private ConnectionDraft? _draft;
    private DatabaseEngine? _engine;
    // The path New file gave with nothing there yet; another path in the box opens what is there.
    private string? _newFile;
    private IReadOnlyList<ConnectionGroup> _groups = [];
    private int _groupsRead;
    private bool _groupsShown;
    private readonly Guid? _groupToSelect;
    // What the form opened with, read back from its fields, and the group it opened on.
    private ConnectionDraft? _shown;
    private Guid? _shownGroup;
    private CancellationTokenSource? _testing;
    private Task _tested = Task.CompletedTask;
    private bool _busy;
    private bool _askingToClose;
    private Task _closeQuestion = Task.CompletedTask;
    private bool _closed;
    private bool _fillingTls;
    private TlsRemedy? _remedy;
    // A team's copy, which a save publishes to the team instead of the library, under the sign-in shown when it opened.
    private readonly TeamConnectionRow? _teamCopy;
    private readonly TeamDestination? _teamDestination;
    // The team's secrets the form opened with, null when they could not be read; a secret changes only when its field
    // no longer holds what it showed.
    private readonly ConnectionSecrets? _teamShown;

    // What the password field holds, and what was typed there for the other kind of secret.
    private bool _showsToken;
    private string _otherPassword = string.Empty;

    internal ConnectionFormWindow(
        Workbench workbench, Window owner, SavedConnection? existing, ConnectionDraft? draft = null)
    {
        _workbench = workbench;
        _isNew = existing is null;
        _existing = existing;
        Key = Keys(existing?.Id);
        InitializeComponent();
        EngineGrid.ContainerContentChanging += OnEngineContainerChanging;
        EngineGrid.ChoosingGroupHeaderContainer += OnEngineHeaderChoosing;
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(FormTitleBar);
        Title = Strings.Get(_isNew ? "NewConnectionTitle" : "EditConnectionTitle");
        FormTitleBar.Title = Title;
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico"));
        if (MicaController.IsSupported())
        {
            SystemBackdrop = new MicaBackdrop { Kind = MicaKind.BaseAlt };
        }

        WindowInterop.SetOwner(this, owner);
        Place(owner);
        Themes.Apply(this, workbench.Settings.Theme);
        FillEngines(string.Empty);
        FillColors();
        SetBusy(false);
        AppWindow.Closing += OnClosing;
        Closed += (_, _) =>
        {
            _closed = true;
            WindowDialogs.Dismiss(Root.XamlRoot);
            _testing?.Cancel();
            workbench.ScopeChanged -= OnScopeChanged;
        };
        // A new connection lands in the active project, so its groups follow a switch made in another window.
        if (existing is null)
        {
            workbench.ScopeChanged += OnScopeChanged;
        }

        _groupToSelect = existing?.GroupId;
        if (existing is not null && workbench.Engine(existing.EngineId) is { } engine)
        {
            ShowDetails(engine, ConnectionDraft.From(existing, engine));
        }
        else if (draft is not null && workbench.Engine(draft.EngineId) is { } drafted)
        {
            ShowDetails(drafted, draft);
        }
        else
        {
            ShowChooser();
        }

        _ = LoadGroupsAsync();
    }

    // An owner's, admin's or editor's edit of a team's copy (core ADR 0080), as the macOS app opens it: the copy's
    // settings with the passwords the team uses, and the edit names only a password whose field changed.
    internal ConnectionFormWindow(Workbench workbench, Window owner, TeamConnectionRow teamCopy, ConnectionSecrets? shown)
        : this(workbench, owner, teamCopy.Connection)
    {
        _teamCopy = teamCopy;
        _teamShown = shown;
        if (workbench.Engine(teamCopy.Connection.EngineId) is { } engine)
        {
            var draft = ConnectionDraft.From(teamCopy.Connection, engine);
            draft.Password = shown?.DatabasePassword ?? string.Empty;
            draft.SshPassword = shown?.SshPassword ?? string.Empty;
            ShowDetails(engine, draft);
        }

        _teamDestination = workbench.TeamLibrary.Destination(teamCopy.Team);
        Key = TeamKeys(teamCopy);
        Title = Strings.Get("EditTeamConnectionTitle");
        FormTitleBar.Title = Title;
        // The team's copy keeps no group of this computer, and a test would sign in with this computer's credentials.
        GroupCard.Visibility = Visibility.Collapsed;
        TestButton.Visibility = Visibility.Collapsed;
        ConnectButton.Visibility = Visibility.Collapsed;
    }

    internal event EventHandler<FormResult>? Completed;

    internal event EventHandler<TeamEditResult>? TeamEditCompleted;

    // A URL pasted on the Connections page while this new connection's form is open replaces what it holds.
    internal void ShowDraft(ConnectionDraft draft)
    {
        if (_isNew && !_busy && _workbench.Engine(draft.EngineId) is { } engine)
        {
            ShowDetails(engine, draft);
        }
    }

    internal string Key { get; }

    internal static string Keys(Guid? id) => id?.ToString() ?? "new";

    internal static string FileAccessKeys(SessionConnection opened) =>
        "file/" + (opened.TeamRow is { } row ? row.Team + "/" + row.Item : opened.FilePath)?.ToLowerInvariant();

    internal static string TeamKeys(TeamConnectionRow row) => "team/" + row.Team + "/" + row.Id.ToLowerInvariant();

    private void Place(Window owner)
    {
        var scale = WindowInterop.Scale(owner);
        var size = new SizeInt32((int)(760 * scale), (int)(780 * scale));
        var center = owner.AppWindow.Position;
        var ownerSize = owner.AppWindow.Size;
        AppWindow.MoveAndResize(new RectInt32(
            center.X + Math.Max(0, (ownerSize.Width - size.Width) / 2),
            center.Y + Math.Max(0, (ownerSize.Height - size.Height) / 2),
            size.Width,
            size.Height));
        _presenter.IsMinimizable = false;
        _presenter.PreferredMinimumWidth = (int)(560 * scale);
        _presenter.PreferredMinimumHeight = (int)(480 * scale);
        AppWindow.SetPresenter(_presenter);
    }

    // By family, as the macOS app lists them.
    private void FillEngines(string query)
    {
        EngineSource.Source = EngineCatalog.Sections(EngineCatalog.WithAliases(_workbench.Engines), query)
            .Select(section => new EngineGroup(
                Strings.Get("EngineGroup_" + section.Category),
                section.Engines.Select(Choice).ToList()))
            .ToList();
    }

    private static EngineChoice Choice(DatabaseEngine engine) => new(
        engine,
        engine.DefaultPort is { } port
            ? Strings.Format("EngineDefaultPort", port)
            : Strings.List(engine.FileSuffixes.Select(suffix => "." + suffix)));

    private void FillColors()
    {
        ColorBox.Items.Clear();
        foreach (var color in Colors)
        {
            ColorBox.Items.Add(new ComboBoxItem
            {
                Content = Strings.Get(color.Length == 0 ? "ColorNone" : "Color_" + color),
                Tag = color,
            });
        }
    }

    private async void OnScopeChanged(object? sender, EventArgs e) => await LoadGroupsAsync().ConfigureAwait(true);

    private async Task LoadGroupsAsync()
    {
        var read = ++_groupsRead;
        IReadOnlyList<ConnectionGroup> groups;
        try
        {
            var scope = LibraryScope.FormScope(_existing, _workbench.ActiveProject);
            var snapshot = await _workbench.Library.GetSnapshotAsync(scope).ConfigureAwait(true);
            groups = snapshot.Groups;
        }
        catch (TableProException)
        {
            groups = [];
        }

        // A later read is of the scope as it is now; this one would list another project's groups.
        if (read != _groupsRead)
        {
            return;
        }

        // The group picked stays picked while the new scope still holds it.
        var picked = PickedGroup;
        var untouched = picked == _shownGroup;
        _groups = groups;
        var byId = _groups.ToDictionary(group => group.Id);
        GroupBox.Items.Clear();
        GroupBox.Items.Add(new ComboBoxItem { Content = Strings.Get("GroupNone"), Tag = null });
        foreach (var group in _groups)
        {
            GroupBox.Items.Add(new ComboBoxItem { Content = LibraryTree.GroupPath(group.Id, byId), Tag = group.Id });
        }

        var selected = _groupsShown ? picked : _draft?.GroupId ?? _groupToSelect;
        _groupsShown = true;
        GroupBox.SelectedItem = GroupBox.Items.OfType<ComboBoxItem>().FirstOrDefault(item => item.Tag is Guid id && id == selected)
            ?? GroupBox.Items[0];
        if (untouched)
        {
            _shownGroup = PickedGroup;
        }
    }

    private Guid? PickedGroup => GroupBox.SelectedItem is ComboBoxItem { Tag: Guid group } ? group : null;

    private void ShowChooser()
    {
        // Its result would land under the next engine picked.
        _testing?.Cancel();
        ChooserPage.Visibility = Visibility.Visible;
        DetailsPage.Visibility = Visibility.Collapsed;
        Footer.Visibility = Visibility.Collapsed;
        HideFailure();
        FormTitleBar.IsBackButtonVisible = false;
        EngineSearch.Focus(FocusState.Programmatic);
    }

    private void ShowDetails(DatabaseEngine engine, ConnectionDraft draft)
    {
        _engine = engine;
        _draft = draft;
        _newFile = null;
        ChooserPage.Visibility = Visibility.Collapsed;
        DetailsPage.Visibility = Visibility.Visible;
        Footer.Visibility = Visibility.Visible;
        FormTitleBar.IsBackButtonVisible = _isNew;
        ChangeEngineButton.Visibility = _isNew ? Visibility.Visible : Visibility.Collapsed;
        var displayId = EngineCatalog.DisplayId(engine.Id, draft.RecordedType);
        EngineText.Text = EngineCatalog.DisplayName(engine.Id, draft.RecordedType) ?? engine.DisplayName;
        EngineIcon.Content = EngineIcons.Glyph(displayId);
        ConnectButton.Style = _isNew ? (Style)Application.Current.Resources["AccentButtonStyle"] : null;
        SaveButton.Style = _isNew ? null : (Style)Application.Current.Resources["AccentButtonStyle"];

        NetworkFields.Visibility = draft.IsFileEngine ? Visibility.Collapsed : Visibility.Visible;
        FileFields.Visibility = draft.IsFileEngine ? Visibility.Visible : Visibility.Collapsed;
        FileKeyInput.Visibility = draft.OpensEncryptedFiles ? Visibility.Visible : Visibility.Collapsed;
        SshExpander.Visibility = draft.IsFileEngine ? Visibility.Collapsed : Visibility.Visible;
        TlsExpander.Visibility = draft.IsFileEngine ? Visibility.Collapsed : Visibility.Visible;

        NameBox.Text = draft.Name;
        HostBox.Text = draft.Host;
        PortBox.Text = draft.Port;
        UserBox.Text = draft.UserName;
        PasswordInput.Password = draft.IsFileEngine ? string.Empty : draft.Password;
        FileKeyInput.Password = draft.Key ?? string.Empty;
        // A team's passwords fill the fields, so one of those left empty has nothing saved to keep.
        var keepsSecrets = !draft.IsNew && _teamShown is null;
        FileKeyInput.PlaceholderText =
            Strings.Get(keepsSecrets ? "FileKeyKeptPlaceholder" : "DatabaseOptionalPlaceholder");
        var oracle = draft.OffersOracleLogin ? Visibility.Visible : Visibility.Collapsed;
        OracleRoleButtons.Visibility = oracle;
        OracleEncryptionBox.Visibility = oracle;
        OracleTypeButtons.Visibility = oracle;
        OracleRoleButtons.SelectedIndex = (int)draft.OracleRole;
        OracleEncryptionBox.SelectedIndex = (int)draft.OracleEncryption;
        OracleTypeButtons.SelectedIndex = draft.NamesSid ? 1 : 0;
        UpdateDatabaseHeader();
        DatabaseBox.Text = draft.Database;
        DatabaseBox.PlaceholderText = draft.DatabaseRequired ? string.Empty : Strings.Get("DatabaseOptionalPlaceholder");
        FileBox.Text = draft.IsFileEngine ? draft.Database : string.Empty;
        SshSwitch.IsOn = draft.UseSsh;
        SshHostBox.Text = draft.SshHost;
        SshPortBox.Text = draft.SshPort;
        SshUserBox.Text = draft.SshUserName;
        SshAuthBox.SelectedIndex = (int)draft.SshAuth;
        SshKeyBox.Text = draft.SshKeyPath;
        SshPasswordInput.Password = draft.SshPassword;
        SshPasswordInput.PlaceholderText = keepsSecrets && draft.KeepsSshPassword
            ? Strings.Get("PasswordKeptPlaceholder")
            : string.Empty;
        SshJumpHostsBox.Text = draft.JumpHosts;
        _showsToken = draft.AuthMode == AuthMode.EntraToken;
        _otherPassword = string.Empty;
        FillAuthModes(engine, draft.AuthMode);
        FillTlsModes(engine, draft.TlsMode);
        CaFileBox.Text = draft.CaFile;
        ServerNameBox.Text = draft.ServerName;
        ClientCertificateBox.Text = draft.ClientCertificate;
        ClientKeyBox.Text = draft.ClientKey;
        SafeModeBox.SelectedIndex = (int)draft.SafeMode;
        AiPolicyBox.SelectedIndex = (int)draft.AiPolicy;
        ExternalAccessBox.SelectedIndex = (int)draft.ExternalAccess;
        TimeoutBox.Text = draft.Timeout;
        ConnectTimeoutBox.Text = draft.ConnectTimeout;
        LocalOnlyCard.Visibility = ConnectionDraft.OffersLocalOnly(_workbench.Settings.Sync.Provider, _teamCopy is not null)
            ? Visibility.Visible
            : Visibility.Collapsed;
        LocalOnlySwitch.IsOn = draft.LocalOnly;
        // The choice stays on the person's own devices, so a team's copy never carries it.
        FileAccessCard.Visibility = draft.OffersFileAccess && _teamCopy is null ? Visibility.Visible : Visibility.Collapsed;
        FileAccessSwitch.IsOn = draft.AllowsFileAccess;
        UpdateFileAccessSwitch();
        OptionsExpander.IsExpanded |= draft.IsNew && draft.AllowsFileAccess;
        ColorBox.SelectedIndex = Math.Max(0, Array.IndexOf(Colors, draft.Color ?? string.Empty));
        NameBox.PlaceholderText = draft.SuggestedName();
        ClearErrors();
        SetStatus(string.Empty, null);
        UpdateSsh();
        UpdateAuthentication();
        UpdateTls();
        UpdateSummaries();
        _shown = Fill(BlankLike(draft));
        (draft.IsFileEngine ? (Control)FileBox : HostBox).Focus(FocusState.Programmatic);
    }

    private ConnectionDraft ReadDraft() => Fill(_draft!);

    // Fill reads the fields its draft says the form shows.
    private static ConnectionDraft BlankLike(ConnectionDraft shown) =>
        new() { IsFileEngine = shown.IsFileEngine, OpensEncryptedFiles = shown.OpensEncryptedFiles };

    private ConnectionDraft Fill(ConnectionDraft draft)
    {
        draft.Name = NameBox.Text;
        if (draft.IsFileEngine)
        {
            draft.Database = FileBox.Text;
            if (draft.OpensEncryptedFiles)
            {
                draft.Password = FileKeyInput.Password;
            }
        }
        else
        {
            draft.Host = HostBox.Text;
            draft.Port = PortBox.Text;
            draft.UserName = UserBox.Text;
            draft.AuthMode = SelectedAuthMode;
            draft.Password = PasswordInput.Password;
            draft.Database = DatabaseBox.Text;
            draft.NamesSid = PicksSid;
            draft.OracleRole = (OracleRole)Math.Max(0, OracleRoleButtons.SelectedIndex);
            draft.OracleEncryption = (OracleEncryption)Math.Max(0, OracleEncryptionBox.SelectedIndex);
            draft.UseSsh = SshSwitch.IsOn;
            draft.SshHost = SshHostBox.Text;
            draft.SshPort = SshPortBox.Text;
            draft.SshUserName = SshUserBox.Text;
            draft.SshAuth = (SshAuthMethod)Math.Max(0, SshAuthBox.SelectedIndex);
            draft.SshKeyPath = SshKeyBox.Text;
            draft.SshPassword = SshPasswordInput.Password;
            draft.JumpHosts = SshJumpHostsBox.Text;
            draft.TlsMode = SelectedTlsMode;
            draft.CaFile = CaFileBox.Text;
            draft.ServerName = ServerNameBox.Text;
            draft.ClientCertificate = ClientCertificateBox.Text;
            draft.ClientKey = ClientKeyBox.Text;
        }

        draft.SafeMode = (SafeMode)Math.Max(0, SafeModeBox.SelectedIndex);
        draft.AiPolicy = (AiPolicy)Math.Max(0, AiPolicyBox.SelectedIndex);
        draft.ExternalAccess = ExternalAccessBox.SelectedIndex < 0
            ? ExternalAccess.ReadOnly
            : (ExternalAccess)ExternalAccessBox.SelectedIndex;
        draft.Timeout = TimeoutBox.Text;
        draft.ConnectTimeout = ConnectTimeoutBox.Text;
        draft.LocalOnly = LocalOnlySwitch.IsOn;
        draft.AllowsFileAccess = FileAccessSwitch.IsOn;
        draft.Color = ColorBox.SelectedItem is ComboBoxItem { Tag: string color } && color.Length > 0 ? color : null;
        draft.GroupId = PickedGroup;
        return draft;
    }

    private bool PicksSid => OracleTypeButtons.SelectedIndex == 1;

    private void OnOracleTypeChanged(object sender, SelectionChangedEventArgs e) => UpdateDatabaseHeader();

    // Oracle opens a service or a SID, which takes the Database field.
    private void UpdateDatabaseHeader()
    {
        if (_draft is { } draft)
        {
            DatabaseBox.Header = Strings.Get(!draft.OffersOracleLogin
                ? "DatabaseBox/Header"
                : PicksSid ? "OracleSidHeader" : "OracleServiceNameHeader");
        }
    }

    private bool Validate()
    {
        ClearErrors();
        var draft = ReadDraft();
        var errors = draft.Validate().ToList();
        if (draft is { IsFileEngine: false, UseSsh: true } && !string.IsNullOrWhiteSpace(draft.JumpHosts))
        {
            try
            {
                TableProCore.CheckJumpHosts(draft.JumpHosts);
            }
            catch (TableProException)
            {
                errors.Add(new FieldError(FormField.JumpHosts, FieldProblem.Invalid));
            }
        }

        if (errors.Count == 0)
        {
            return true;
        }

        Control? first = null;
        foreach (var error in errors)
        {
            var field = Field(error.Field);
            FieldMessage.Show(field, Message(error));
            first ??= field;
            if (error.Field is FormField.SshHost or FormField.SshPort or FormField.SshKey or FormField.JumpHosts)
            {
                SshExpander.IsExpanded = true;
            }
            else if (error.Field is FormField.TlsMode or FormField.CaFile or FormField.ClientCertificate
                or FormField.ClientKey)
            {
                TlsExpander.IsExpanded = true;
            }
            else if (error.Field is FormField.Timeout or FormField.ConnectTimeout)
            {
                OptionsExpander.IsExpanded = true;
            }
        }

        SetStatus(Strings.Get("FormHasErrors"), false);
        if (first is not null)
        {
            ShowRefused(first);
        }

        return false;
    }

    // Focus scrolls to the box as it was. Its message and a section just opened take their place in the next layout.
    private void ShowRefused(Control field)
    {
        field.Focus(FocusState.Programmatic);
        _ = DispatcherQueue.TryEnqueueUi(() =>
        {
            field.UpdateLayout();
            const double gap = 16;
            field.StartBringIntoView(new BringIntoViewOptions
            {
                TargetRect = new Rect(0, -gap, field.ActualWidth, field.ActualHeight + (2 * gap)),
            });
        });
    }

    private Control Field(FormField field) => field switch
    {
        FormField.Host => HostBox,
        FormField.Port => PortBox,
        FormField.Database => DatabaseBox,
        FormField.File => FileBox,
        FormField.Token => PasswordInput,
        FormField.TlsMode => TlsModeBox,
        FormField.SshHost => SshHostBox,
        FormField.SshPort => SshPortBox,
        FormField.SshKey => SshKeyBox,
        FormField.JumpHosts => SshJumpHostsBox,
        FormField.CaFile => CaFileBox,
        FormField.ClientCertificate => ClientCertificateBox,
        FormField.ClientKey => ClientKeyBox,
        FormField.ConnectTimeout => ConnectTimeoutBox,
        _ => TimeoutBox,
    };

    private string Message(FieldError error) => (error.Field, error.Problem) switch
    {
        (_, FieldProblem.NotText) => Strings.Format("PathNotText", ((TextBox)Field(error.Field)).Text),
        (FormField.Token, FieldProblem.Invalid) => Strings.Get("Error_config_access_token_invalid"),
        (FormField.TlsMode, _) => Strings.Get("Error_config_access_token_needs_tls"),
        (FormField.ClientKey, _) => Strings.Get("FieldClientPair"),
        (FormField.JumpHosts, _) => Strings.Get("FieldJumpHosts"),
        (_, FieldProblem.Required) => Strings.Get("FieldRequired"),
        (_, FieldProblem.NotANumber) => Strings.Get("FieldNotANumber"),
        (_, FieldProblem.NotAbsolute) => Strings.Get("FieldNotAbsolute"),
        (FormField.Timeout, FieldProblem.OutOfRange) => Strings.Get("FieldTimeoutRange"),
        (FormField.ConnectTimeout, FieldProblem.OutOfRange) => Strings.Get("FieldConnectTimeoutRange"),
        _ => Strings.Get("FieldPortRange"),
    };

    private void ClearErrors()
    {
        Control[] fields =
            [HostBox, PortBox, DatabaseBox, FileBox, SshHostBox, SshPortBox, SshKeyBox, SshJumpHostsBox, CaFileBox,
                ClientCertificateBox, ClientKeyBox, TimeoutBox, ConnectTimeoutBox, PasswordInput, TlsModeBox];
        foreach (var field in fields)
        {
            FieldMessage.Clear(field);
        }
    }

    private void SetStatus(string text, bool? success)
    {
        HideFailure();
        StatusText.Text = text;
        StatusText.Style = (Style)(success switch
        {
            true => Root.Resources["FormSuccessTextStyle"],
            false => Application.Current.Resources["FieldErrorTextStyle"],
            null => Root.Resources["FormNeutralTextStyle"],
        });
        ToolTipService.SetToolTip(StatusText, string.IsNullOrEmpty(text) ? null : text);
    }

    private void OnFooterSizeChanged(object sender, SizeChangedEventArgs e)
    {
        var beside = AdaptiveLayout.FormStatusBeside(e.NewSize.Width);
        Grid.SetRow(StatusText, beside ? 1 : 0);
        Grid.SetColumn(StatusText, beside ? 2 : 0);
        Grid.SetColumnSpan(StatusText, beside ? 1 : 4);
        StatusText.Margin = new Thickness(0, 0, 0, beside ? 0 : 12);
        StatusText.TextWrapping = beside ? TextWrapping.NoWrap : TextWrapping.Wrap;
    }

    private void SetFailure(CoreError error)
    {
        var message = error.TlsFailure is { } failure
            ? Strings.Get("TlsFailure_" + failure)
            : string.Empty;
        var remedy = error.TlsFailure is { } tlsFailure
            ? TlsRemedies.For(tlsFailure, _engine?.ShowsServerName(SshSwitch.IsOn) == true)
            : null;
        ShowFailure(string.IsNullOrEmpty(message) ? Strings.Error(error) : message, remedy);
    }

    private void ShowFailure(string message, TlsRemedy? remedy = null) =>
        ShowBar(InfoBarSeverity.Error, message, remedy);

    private void ShowBar(InfoBarSeverity severity, string message, TlsRemedy? remedy = null)
    {
        SetStatus(string.Empty, null);
        FailureBar.Severity = severity;
        _remedy = remedy;
        TlsRemedyButton.Content = remedy is { } offered ? Strings.Get("TlsRemedy_" + offered) : null;
        TlsRemedyButton.Visibility = remedy is null ? Visibility.Collapsed : Visibility.Visible;
        FailureBar.Message = message;
        FailureBar.IsOpen = true;
        FailurePanel.Visibility = Visibility.Visible;
        // The bar has no template to look in until its first layout.
        FailureBar.UpdateLayout();
        LetMessageBeSelected(FailureBar);
    }

    private void HideFailure()
    {
        FailureBar.IsOpen = false;
        FailurePanel.Visibility = Visibility.Collapsed;
    }

    // InfoBar draws its message in its template and has no setting to let people select it.
    private static void LetMessageBeSelected(DependencyObject root)
    {
        for (var index = 0; index < VisualTreeHelper.GetChildrenCount(root); index++)
        {
            var child = VisualTreeHelper.GetChild(root, index);
            if (child is TextBlock { Name: "Message" } message)
            {
                message.IsTextSelectionEnabled = true;
                return;
            }

            LetMessageBeSelected(child);
        }
    }

    private void OnTlsRemedy(object sender, RoutedEventArgs e)
    {
        TlsExpander.IsExpanded = true;
        Control target = _remedy switch
        {
            TlsRemedy.ChooseCaCertificate => CaFileBox,
            TlsRemedy.SetServerName => ServerNameBox,
            _ => TlsModeBox,
        };
        target.StartBringIntoView();
        target.Focus(FocusState.Programmatic);
        TlsModeBox.IsDropDownOpen = _remedy is TlsRemedy.ChangeEncryption;
    }

    private void SetBusy(bool busy)
    {
        _busy = busy;
        // A running test turns its button into the one that stops it.
        TestButton.IsEnabled = !busy || _testing is not null;
        TestButton.Content = Strings.Get(_testing is null ? "TestStart" : "TestCancel");
        ConnectButton.IsEnabled = !busy;
        SaveButton.IsEnabled = !busy;
        TestRing.IsActive = busy;
        if (!busy)
        {
            FollowFile();
        }
    }

    private TlsMode SelectedTlsMode => TlsModeBox.SelectedItem is ComboBoxItem { Tag: TlsMode mode }
        ? mode
        : TlsMode.Disable;

    private void FillTlsModes(DatabaseEngine engine, TlsMode selected)
    {
        _fillingTls = true;
        TlsModeBox.Items.Clear();
        // A stored mode the engine does not offer shows as the one it rounds up to, never the weakest in the list.
        if (!engine.SupportedTlsModes.Contains(selected))
        {
            selected = TlsModes.AtLeastIn(selected, engine.SupportedTlsModes);
        }

        foreach (var mode in engine.SupportedTlsModes)
        {
            var item = new ComboBoxItem { Content = Strings.Get("TlsMode_" + mode), Tag = mode };
            TlsModeBox.Items.Add(item);
            if (mode == selected)
            {
                TlsModeBox.SelectedItem = item;
            }
        }

        if (TlsModeBox.SelectedItem is null && TlsModeBox.Items.Count > 0)
        {
            TlsModeBox.SelectedIndex = 0;
        }

        _fillingTls = false;
    }

    private void OnPortChanged(object sender, TextChangedEventArgs e)
    {
        if (_draft is null || _engine is null || _fillingTls)
        {
            return;
        }

        _draft.Port = PortBox.Text;
        _draft.FollowTlsDefault(_engine);
        if (SelectedTlsMode != _draft.TlsMode)
        {
            FillTlsModes(_engine, _draft.TlsMode);
            UpdateTls();
            UpdateSummaries();
        }
    }

    private AuthMode SelectedAuthMode => ModeOf(AuthBox.SelectedItem as ComboBoxItem);

    private static AuthMode ModeOf(ComboBoxItem? item) =>
        Enum.TryParse<AuthMode>(item?.Tag as string, out var mode) ? mode : AuthMode.Password;

    // A stored sign-in the engine does not offer on this PC still shows, so a save keeps it.
    private void FillAuthModes(DatabaseEngine engine, AuthMode selected)
    {
        AuthBox.Visibility = engine.AuthModes.Any(mode => mode != AuthMode.Password)
            ? Visibility.Visible
            : Visibility.Collapsed;
        foreach (var item in AuthBox.Items.OfType<ComboBoxItem>())
        {
            var mode = ModeOf(item);
            item.Visibility = mode == selected || engine.AuthModes.Contains(mode)
                ? Visibility.Visible
                : Visibility.Collapsed;
            if (mode == selected)
            {
                AuthBox.SelectedItem = item;
            }
        }
    }

    private void UpdateAuthentication()
    {
        var mode = SelectedAuthMode;
        var token = mode == AuthMode.EntraToken;
        UserBox.Visibility = mode == AuthMode.Password ? Visibility.Visible : Visibility.Collapsed;
        PasswordInput.Visibility = mode == AuthMode.Integrated ? Visibility.Collapsed : Visibility.Visible;
        if (mode == AuthMode.Integrated)
        {
            return;
        }

        if (token != _showsToken)
        {
            (PasswordInput.Password, _otherPassword) = (_otherPassword, PasswordInput.Password);
            _showsToken = token;
        }

        PasswordInput.Header = Strings.Get(token ? "Secret_AccessToken" : "PasswordInput/Header");
        PasswordInput.PlaceholderText = _teamShown is null && _draft?.KeepsPassword(mode) == true
            ? Strings.Get("PasswordKeptPlaceholder")
            : token ? Strings.Get("AccessTokenPlaceholder") : string.Empty;
    }

    private void UpdateTls()
    {
        var verifies = SelectedTlsMode is TlsMode.VerifyCa or TlsMode.VerifyFull or TlsMode.Strict;
        CaFileCard.Visibility = verifies ? Visibility.Visible : Visibility.Collapsed;
        var serverName = verifies && _engine?.ShowsServerName(SshSwitch.IsOn) == true;
        ServerNameCard.Visibility = serverName ? Visibility.Visible : Visibility.Collapsed;
        var clientIdentity = _engine?.SupportsClientIdentity == true && SelectedTlsMode != TlsMode.Disable;
        ClientCertificateCard.Visibility = clientIdentity ? Visibility.Visible : Visibility.Collapsed;
        ClientKeyCard.Visibility = clientIdentity ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnAuthChanged(object sender, SelectionChangedEventArgs e) => UpdateAuthentication();

    private void OnTlsChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_draft is not null)
        {
            // A fill selects the draft's own mode, so only a different one is the user's pick.
            if (!_fillingTls && SelectedTlsMode != _draft.TlsMode)
            {
                _draft.TlsMode = SelectedTlsMode;
                _draft.TlsModeChosen = true;
            }

            UpdateTls();
            UpdateSummaries();
        }
    }

    private void UpdateSsh()
    {
        var method = (SshAuthMethod)Math.Max(0, SshAuthBox.SelectedIndex);
        SshKeyCard.Visibility = method == SshAuthMethod.PrivateKey ? Visibility.Visible : Visibility.Collapsed;
        SshPasswordCard.Visibility = method == SshAuthMethod.Password ? Visibility.Visible : Visibility.Collapsed;
    }

    // Each section says what it holds while folded.
    private void UpdateSummaries()
    {
        var server = string.IsNullOrWhiteSpace(SshUserBox.Text)
            ? SshHostBox.Text.Trim()
            : $"{SshUserBox.Text.Trim()}@{SshHostBox.Text.Trim()}";
        var jumps = SshJumpHostsBox.Text.Trim();
        SshExpander.Description = SshSwitch.IsOn && !string.IsNullOrWhiteSpace(SshHostBox.Text)
            ? jumps.Length == 0 ? server : Strings.Format("SshThroughSummary", server, jumps)
            : Strings.Get(SshSwitch.IsOn ? "SshOnSummary" : "SshOffSummary");
        TlsExpander.Description = (TlsModeBox.SelectedItem as ComboBoxItem)?.Content as string ?? string.Empty;
        var safeMode = (SafeModeBox.SelectedItem as ComboBoxItem)?.Content as string ?? string.Empty;
        List<string> options = [Strings.Format("OptionsSummary", safeMode)];
        if (!string.IsNullOrWhiteSpace(ConnectTimeoutBox.Text))
        {
            options.Add(Strings.Format("OptionsSummaryConnectTimeout", ConnectTimeoutBox.Text.Trim()));
        }

        if (!string.IsNullOrWhiteSpace(TimeoutBox.Text))
        {
            options.Add(Strings.Format("OptionsSummaryTimeout", TimeoutBox.Text.Trim()));
        }

        if (FileAccessCard.Visibility == Visibility.Visible && FileAccessSwitch.IsOn)
        {
            options.Add(Strings.Get("OptionsSummaryFileAccess"));
        }

        OptionsExpander.Description = Strings.List(options);
        var color = (ColorBox.SelectedItem as ComboBoxItem)?.Content as string ?? string.Empty;
        var group = (GroupBox.SelectedItem as ComboBoxItem)?.Content as string ?? string.Empty;
        AppearanceExpander.Description = Strings.Format("AppearanceSummary", color, group);
    }

    // The card says what the chosen policy sends, as the Linux connection dialog does.
    private void OnAiPolicyChanged(object sender, SelectionChangedEventArgs e) =>
        AiPolicyCard.Description = Strings.Get(AiPolicyBox.SelectedIndex switch
        {
            1 => "AiPolicyAllowDescription",
            2 => "AiPolicyNeverDescription",
            _ => "AiPolicyAskDescription",
        });

    private void OnExternalAccessChanged(object sender, SelectionChangedEventArgs e) =>
        ExternalAccessCard.Description = Strings.Get(ExternalAccessBox.SelectedIndex switch
        {
            0 => "ExternalAccessBlockedDescription",
            2 => "ExternalAccessReadWriteDescription",
            _ => "ExternalAccessReadOnlyDescription",
        });

    private void OnSummaryChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_draft is not null)
        {
            UpdateSummaries();
        }
    }

    private void OnSshToggled(object sender, RoutedEventArgs e)
    {
        UpdateTls();
        UpdateSummaries();
        if (SshSwitch.IsOn)
        {
            SshExpander.IsExpanded = true;
        }
    }

    private void OnSshAuthChanged(object sender, SelectionChangedEventArgs e) => UpdateSsh();

    private void OnTimeoutChanged(object sender, TextChangedEventArgs e)
    {
        if (_draft is not null)
        {
            UpdateSummaries();
        }
    }

    private void OnFileChanged(object sender, TextChangedEventArgs e) => FollowFile();

    // Access was given to another file, so the switch shows as it goes off. A save under way keeps the draft it checked.
    private void FollowFile()
    {
        if (_busy || _draft is not { IsFileEngine: true } draft)
        {
            return;
        }

        draft.Database = FileBox.Text;
        UpdateFileAccessSwitch();
        if (FileAccessSwitch.IsOn && !draft.AllowsFileAccess)
        {
            FileAccessSwitch.IsOn = false;
            OptionsExpander.IsExpanded = true;
        }
    }

    // Access is for a file, so there is none to give before one is chosen.
    private void UpdateFileAccessSwitch() => FileAccessSwitch.IsEnabled = !string.IsNullOrWhiteSpace(FileBox.Text);

    private void OnFileAccessToggled(object sender, RoutedEventArgs e)
    {
        if (_draft is { } draft)
        {
            if (!_busy)
            {
                draft.AllowsFileAccess = FileAccessSwitch.IsOn;
            }

            UpdateSummaries();
        }
    }

    private void OnSshSummaryChanged(object sender, TextChangedEventArgs e)
    {
        if (_draft is not null)
        {
            UpdateSummaries();
        }
    }

    private void OnEngineSearchChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) =>
        FillEngines(sender.Text);

    // A GridView item's name comes from its container, not from the template inside it.
    private static void OnEngineContainerChanging(ListViewBase sender, ContainerContentChangingEventArgs args)
    {
        if (args.Item is EngineChoice choice)
        {
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(args.ItemContainer, choice.AccessibleName);
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetAutomationId(args.ItemContainer, "Engine_" + choice.Engine.Id);
        }
    }

    // A header otherwise reads its group's type name, the same for every group.
    private static void OnEngineHeaderChoosing(ListViewBase sender, ChoosingGroupHeaderContainerEventArgs args)
    {
        var group = args.Group switch
        {
            EngineGroup own => own,
            Microsoft.UI.Xaml.Data.ICollectionViewGroup { Group: EngineGroup inner } => inner,
            _ => null,
        };
        if (group is not null)
        {
            args.GroupHeaderContainer ??= new GridViewHeaderItem();
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(args.GroupHeaderContainer, group.Title);
        }
    }

    private void OnEngineClick(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is EngineChoice choice)
        {
            var driverId = EngineCatalog.DriverId(choice.Engine.Id);
            var engine = _workbench.Engine(driverId) ?? choice.Engine;
            var draft = ConnectionDraft.New(engine);
            draft.RecordedType = EngineCatalog.RecordedTypeFor(choice.Engine.Id);
            ShowDetails(engine, draft);
        }
    }

    private void OnUrlFlyoutOpened(object sender, object e)
    {
        FieldMessage.Clear(UrlBox);
        UrlBox.Focus(FocusState.Programmatic);
    }

    private void OnUrlKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter)
        {
            e.Handled = true;
            ContinueFromUrl();
        }
    }

    private void OnUrlContinue(object sender, RoutedEventArgs e) => ContinueFromUrl();

    private void ContinueFromUrl()
    {
        try
        {
            var parsed = TableProCore.ParseConnectionUrl(UrlBox.Text);
            var engine = _workbench.Engine(parsed.EngineId);
            if (engine is null)
            {
                FieldMessage.Show(UrlBox, Strings.Get("Error_url_unknown_scheme"));
                return;
            }

            // The core parses a lone surrogate as U+FFFD, so a path the URL names, a file engine's database or a
            // server's TLS file, would come back as another file. The URL is not shown, as it can hold a password.
            if (!Utf8Text.CanEncode(UrlBox.Text))
            {
                FieldMessage.Show(UrlBox, Strings.Get("UrlNotText"));
                return;
            }

            UrlFlyout.Hide();
            var draft = ConnectionDraft.FromUrl(parsed, engine);
            if (UrlBox.Text.TrimStart().StartsWith("mariadb://", StringComparison.OrdinalIgnoreCase))
            {
                draft.RecordedType = EngineCatalog.MariaDbRecordedType;
            }
            ShowDetails(engine, draft);
        }
        catch (TableProException exception)
        {
            FieldMessage.Show(UrlBox, Strings.Error(exception.Error));
        }
    }

    private void OnChangeEngine(object sender, RoutedEventArgs e) => ShowChooser();

    private void OnBack(TitleBar sender, object args) => ShowChooser();

    private async void OnEscape(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        if (UrlFlyout.IsOpen || WindowDialogs.IsOpen(Root.XamlRoot))
        {
            return;
        }

        args.Handled = true;
        await CloseAsync().ConfigureAwait(true);
    }

    private async void OnCancel(object sender, RoutedEventArgs e) => await CloseAsync().ConfigureAwait(true);

    // The title bar's X. Window.Close raises no AppWindow.Closing, so a save and the app's own exit pass.
    private void OnClosing(AppWindow sender, AppWindowClosingEventArgs args)
    {
        if (_askingToClose || LosesEdits)
        {
            args.Cancel = true;
            DispatcherQueue.TryEnqueueUi(async () => await CloseAsync().ConfigureAwait(true));
        }
    }

    // A save under way has what was typed, and going back to the engine list gave it up.
    private bool LosesEdits =>
        DetailsPage.Visibility == Visibility.Visible
        && (!_busy || _testing is not null)
        && _shown is { } shown
        && (PickedGroup != _shownGroup || !shown.HoldsTheSameAs(Fill(BlankLike(shown))));

    public bool HasUnsavedEdits => _askingToClose || LosesEdits;

    // Such as a password a test asks for, which is answered before a quit asks anything.
    internal bool AsksSomethingElse => !_askingToClose && WindowDialogs.IsOpen(Root.XamlRoot);

    // A quit asks as Cancel does, and waits for the question if it is already open.
    public async Task<bool> ConfirmCloseAsync()
    {
        Activate();
        await CloseAsync().ConfigureAwait(true);
        return _closed;
    }

    private Task CloseAsync() => _askingToClose ? _closeQuestion : _closeQuestion = AskAndCloseAsync();

    // Asks as a tab with unsaved edits does.
    private async Task AskAndCloseAsync()
    {
        if (!LosesEdits)
        {
            Close();
            return;
        }

        SaveBeforeClose answer;
        _askingToClose = true;
        try
        {
            // A running test may ask for a password of its own, and a save waits for it to end.
            _testing?.Cancel();
            await _tested.ConfigureAwait(true);
            answer = await RowEditDialogs.AskSaveBeforeCloseAsync(Root, ReadDraft().SavedName, offerSave: true).ConfigureAwait(true);
        }
        finally
        {
            _askingToClose = false;
        }

        if (answer == SaveBeforeClose.Save)
        {
            await SaveAsync(connect: false).ConfigureAwait(true);
        }
        else if (answer == SaveBeforeClose.DontSave)
        {
            Close();
        }
    }

    private async void OnBrowseFile(object sender, RoutedEventArgs e)
    {
        var picker = new FileOpenPicker(AppWindow.Id) { SuggestedStartLocation = PickerLocationId.DocumentsLibrary };
        foreach (var suffix in _engine?.FileSuffixes ?? [])
        {
            picker.FileTypeFilter.Add("." + suffix);
        }

        picker.FileTypeFilter.Add("*");
        var result = await picker.PickSingleFileAsync();
        if (result is not null)
        {
            FileBox.Text = result.Path;
            _newFile = null;
            SetStatus(string.Empty, null);
        }
    }

    private bool CreatesFile => _newFile is { } path && FileBox.Text == path;

    private async void OnNewFile(object sender, RoutedEventArgs e)
    {
        var suffixes = _engine?.FileSuffixes ?? [];
        var picker = new FileSavePicker(AppWindow.Id)
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
            SuggestedFileName = Strings.Get("NewDatabaseFileName"),
            // A file that is there already is opened as it is, never replaced, so the picker does not ask to replace it.
            ShowOverwritePrompt = false,
        };
        if (suffixes.Count > 0)
        {
            picker.FileTypeChoices.Add(_engine!.DisplayName, suffixes.Select(suffix => "." + suffix).ToList());
        }

        var result = await picker.PickSaveFileAsync();
        if (result is not null)
        {
            FileBox.Text = result.Path;
            _newFile = File.Exists(result.Path) ? null : result.Path;
            SetStatus(Strings.Get(CreatesFile ? "NewFileOnConnect" : "NewFileExists"), null);
        }
    }

    private async void OnBrowseKey(object sender, RoutedEventArgs e)
    {
        var picker = new FileOpenPicker(AppWindow.Id);
        picker.FileTypeFilter.Add("*");
        var result = await picker.PickSingleFileAsync();
        if (result is not null)
        {
            SshKeyBox.Text = result.Path;
        }
    }

    private async void OnBrowseCertificate(object sender, RoutedEventArgs e)
    {
        var picker = new FileOpenPicker(AppWindow.Id);
        foreach (var suffix in new[] { ".pem", ".crt", ".cer", ".key", "*" })
        {
            picker.FileTypeFilter.Add(suffix);
        }

        var result = await picker.PickSingleFileAsync();
        if (result is not null && sender is FrameworkElement { Tag: string target } && Root.FindName(target) is TextBox box)
        {
            box.Text = result.Path;
        }
    }

    private async void OnTest(object sender, RoutedEventArgs e)
    {
        if (_testing is { } running)
        {
            running.Cancel();
        }
        else if (!_busy && Validate())
        {
            _tested = TestAsync();
            await _tested.ConfigureAwait(true);
        }
    }

    private async Task TestAsync()
    {
        var draft = ReadDraft();
        if (CreatesFile)
        {
            SetStatus(Strings.Get("NewFileOnConnect"), null);
            return;
        }

        using var testing = new CancellationTokenSource();
        _testing = testing;
        SetBusy(true);
        SetStatus(Strings.Get("Testing"), null);
        try
        {
            var prompter = new CredentialDialogs(Root);
            var record = draft.ToConnection();
            IReadOnlyList<ConnectionWarning> warnings = [];
            var asked = false;
            var replaced = new HashSet<string>(StringComparer.Ordinal);
            while (true)
            {
                try
                {
                    if (_teamCopy is { } team)
                    {
                        await _workbench.Core.TestSharedRowAsync(team.Copy, record, draft.Secrets(), prompter, testing.Token)
                            .ConfigureAwait(true);
                    }
                    else
                    {
                        warnings = await _workbench.Core
                            .TestConnectionAsync(record, draft.Secrets(), prompter, testing.Token).ConfigureAwait(true);
                    }

                    break;
                }
                catch (TableProException exception) when (exception.Error.HostKey is { TrustAllowed: true } key && replaced.Add(key.Host))
                {
                    if (!await prompter.RecoverHostKeyAsync(
                        _workbench.Core, record, exception.Error.HostKey!, testing.Token).ConfigureAwait(true))
                    {
                        throw;
                    }
                }
                catch (TableProException exception) when (FileKeys.Question(exception.Error) is { } question)
                {
                    // The answer stays in the form, which a save stores as if it had been typed there.
                    var answer = await prompter
                        .AskFileKeyAsync(question, draft.SavedName, offerSave: false, testing.Token).ConfigureAwait(true)
                        ?? throw new OperationCanceledException(testing.Token);
                    draft.Password = answer.Secret;
                    asked = true;
                }
            }

            if (asked)
            {
                FileKeyInput.Password = draft.Password;
            }

            if (warnings.Count > 0)
            {
                var found = warnings.Select(ConnectionWarningText.For);
                ShowBar(InfoBarSeverity.Warning, Strings.Sentences([Strings.Get("TestWarned"), .. found]));
            }
            else
            {
                SetStatus(Strings.Get("TestSucceeded"), true);
            }
        }
        catch (TableProException exception)
        {
            SetFailure(exception.Error);
        }
        catch (OperationCanceledException)
        {
            SetStatus(string.Empty, null);
        }
        finally
        {
            _testing = null;
            SetBusy(false);
        }
    }

    private async void OnSave(object sender, RoutedEventArgs e) => await SaveAsync(connect: false).ConfigureAwait(true);

    private async void OnConnect(object sender, RoutedEventArgs e) => await SaveAsync(connect: true).ConfigureAwait(true);

    private async Task SaveAsync(bool connect)
    {
        if (_busy || !Validate())
        {
            return;
        }

        var draft = ReadDraft();
        SetBusy(true);
        try
        {
            if (CreatesFile && draft.IsFileEngine)
            {
                await CreateFileAsync(draft).ConfigureAwait(true);
            }

            var secrets = draft.Secrets();
            if (_teamCopy is { } row && _teamDestination is { } destination)
            {
                await PublishTeamEditAsync(row, destination, draft).ConfigureAwait(true);
                return;
            }

            // A new connection lands in the project the Connections page shows; an edit keeps its own.
            draft.ProjectId = _existing is null ? _workbench.ActiveProject : null;
            var saved = await _workbench.Library.SaveAsync(draft.ToConnection(), secrets).ConfigureAwait(true);
            _workbench.NotifyLibraryChanged();
            var changesConnect = _existing is null
                || secrets != ConnectionSecrets.None
                || ConnectionDraft.ChangesConnect(_existing, saved);
            Completed?.Invoke(this, new FormResult(
                saved, connect, changesConnect, draft.Key is { } key ? new ConnectionSecrets(key) : null));
            Close();
        }
        catch (TableProException exception)
        {
            SetFailure(exception.Error);
            SetBusy(false);
        }
    }

    // A publish the team refused keeps the form open with why; one the team took, queued or holds in conflict closes it.
    private async Task PublishTeamEditAsync(TeamConnectionRow row, TeamDestination destination, ConnectionDraft draft)
    {
        draft.GroupId = row.Connection.GroupId;
        draft.ProjectId = row.Connection.ProjectId;
        var outcome = await _workbench.TeamLibrary
            .PublishConnectionEditAsync(destination, row, draft.ToConnection(), TeamSecretChanges(draft))
            .ConfigureAwait(true);
        if (outcome is TeamPublishOutcome.Cancelled)
        {
            SetBusy(false);
            return;
        }

        if (outcome is TeamPublishOutcome.Failed or TeamPublishOutcome.NotWritable or TeamPublishOutcome.SignedOut
            or TeamPublishOutcome.NeedsEncryption)
        {
            ShowFailure(TeamText.Outcome(outcome));
            SetBusy(false);
            return;
        }

        TeamEditCompleted?.Invoke(this, new TeamEditResult(row, outcome));
        Close();
    }

    // A field that still holds what it opened with keeps the team's secret; an emptied one clears it. A field the
    // team's secrets could not fill names nothing until something is typed.
    private List<TeamSecretChange> TeamSecretChanges(ConnectionDraft draft)
    {
        var changes = new List<TeamSecretChange>();
        // A password never stays with the team as the token, nor the token as a password.
        if (!draft.KeepsPassword(draft.AuthMode))
        {
            changes.Add(new TeamSecretChange(
                SecretKind.DatabasePassword, draft.AuthMode == AuthMode.Integrated ? string.Empty : draft.Password));
        }

        void Compare(SecretKind kind, bool used, string typed, string? shown)
        {
            if (used && !string.Equals(typed, shown ?? string.Empty, StringComparison.Ordinal))
            {
                changes.Add(new TeamSecretChange(kind, typed));
            }
        }

        Compare(
            SecretKind.DatabasePassword,
            draft.AuthMode != AuthMode.Integrated && draft.KeepsPassword(draft.AuthMode),
            draft.Password,
            _teamShown?.DatabasePassword);
        Compare(
            SecretKind.SshPassword,
            draft.UseSsh && draft.SshAuth == SshAuthMethod.Password,
            draft.SshPassword,
            _teamShown?.SshPassword);
        return changes;
    }

    private async Task CreateFileAsync(ConnectionDraft draft)
    {
        var path = draft.Database;
        try
        {
            var session = await _workbench.Core
                .OpenFileAsync(new FileOpenOptions(path, draft.EngineId, Create: true, Key: draft.Key)).ConfigureAwait(true);
            await session.DisposeAsync().ConfigureAwait(true);
            SetStatus(Strings.Format("FileCreated", Path.GetFileName(path)), true);
        }
        catch (TableProException exception) when (exception.Code == "driver.file_exists")
        {
            // A file made there since it was named opens as it is, as one there when it was named does.
            SetStatus(Strings.Get("NewFileExists"), null);
        }

        _newFile = null;
    }
}
