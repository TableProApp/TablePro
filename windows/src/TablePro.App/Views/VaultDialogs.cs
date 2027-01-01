using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

internal static class VaultDialogs
{
    public static async Task AddPeopleAsync(FrameworkElement owner, Workbench workbench, VaultPageModel model)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(model);
        if (model.Vault is not { } vault)
        {
            return;
        }

        var draft = new VaultDraft(vault.IsFirst);
        var dialog = KeyDialogs.Dialog(owner, "VaultAddDialog");
        dialog.Title = Strings.Format("VaultAddTitle", model.Title);
        dialog.PrimaryButtonText = Strings.Get("VaultAddConfirm");
        dialog.CloseButtonText = Strings.Get("Cancel");
        dialog.IsPrimaryButtonEnabled = false;
        var editor = new VaultPeopleEditor(
            draft,
            () => TeamText.Team(model.Team.Name),
            () => (model.Candidates, model.KnowsPeople),
            model.LoadAsync);
        editor.Edited += (_, _) => dialog.IsPrimaryButtonEnabled = !editor.IsWorking && draft.Entries.Count > 0;
        var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
        body.Children.Add(KeyDialogs.Paragraph(Strings.Get("VaultAddMessage")));
        body.Children.Add(editor.Element);
        body.Children.Add(Note(Strings.Sentences(
            Strings.Get("VaultPermissionsNote"),
            vault.IsFirst ? Strings.Get("VaultFirstNote") : null)));
        dialog.Content = Scrolling(body);
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            var deferral = args.GetDeferral();
            args.Cancel = !await editor.WhileWorkingAsync(() => model.AddAsync(draft)).ConfigureAwait(true);
            deferral.Complete();
        };
        StayWhileWorking(dialog, workbench, editor);
        using var guard = new KeyDialogs.SessionGuard(workbench, dialog);
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
    }

    public static async Task RenameAsync(FrameworkElement owner, Workbench workbench, VaultPageModel model)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(model);
        var shown = model.Vault?.Name ?? string.Empty;
        var dialog = KeyDialogs.Dialog(owner, "VaultRenameDialog");
        dialog.Title = Strings.Format("VaultRenameTitle", model.Title);
        dialog.PrimaryButtonText = Strings.Get("VaultRenameConfirm");
        dialog.CloseButtonText = Strings.Get("Cancel");
        dialog.IsPrimaryButtonEnabled = false;
        var name = NameBox(shown);
        var tooLong = Note(Strings.Get("VaultError_Name"));
        tooLong.Visibility = Visibility.Collapsed;
        name.TextChanged += (_, _) =>
        {
            dialog.IsPrimaryButtonEnabled = model.CanRename(name.Text);
            tooLong.Visibility = IsTooLong(name.Text) ? Visibility.Visible : Visibility.Collapsed;
        };
        name.Loaded += (_, _) => name.SelectAll();
        var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
        body.Children.Add(name);
        body.Children.Add(tooLong);
        body.Children.Add(Note(Strings.Get("VaultNameNote")));
        dialog.Content = body;
        using (new KeyDialogs.SessionGuard(workbench, dialog))
        {
            if (await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) != ContentDialogResult.Primary)
            {
                return;
            }
        }

        await model.RenameAsync(name.Text).ConfigureAwait(true);
    }

    // Deleting can't be undone, so the owner types the vault's title, which only the app checks (core ADR 0160). Its creator
    // can delete it only while nothing was shared in it, and types nothing.
    public static async Task DeleteAsync(FrameworkElement owner, Workbench workbench, VaultPageModel model)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(model);
        if (model.Vault is not { } vault)
        {
            return;
        }

        var isUsed = vault.Role == TeamRole.Owner;
        var title = model.Title;
        var dialog = KeyDialogs.Dialog(owner, "VaultDeleteDialog");
        dialog.Title = Strings.Format("VaultDeleteTitle", title);
        dialog.PrimaryButtonText = Strings.Get("VaultDeleteConfirm");
        dialog.CloseButtonText = Strings.Get("Cancel");
        dialog.DefaultButton = ContentDialogButton.Close;
        var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
        body.Children.Add(KeyDialogs.Paragraph(VaultText.Deletion(isUsed, model.Unsent)));
        if (isUsed)
        {
            dialog.IsPrimaryButtonEnabled = false;
            var typed = new TextBox { Header = Strings.Format("VaultDeleteType", title) };
            AutomationProperties.SetAutomationId(typed, "VaultDeleteName");
            typed.TextChanged += (_, _) => dialog.IsPrimaryButtonEnabled = typed.Text.Trim() == title.Trim();
            body.Children.Add(typed);
        }

        dialog.Content = body;
        using (new KeyDialogs.SessionGuard(workbench, dialog))
        {
            if (await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) != ContentDialogResult.Primary)
            {
                return;
            }
        }

        await model.DeleteAsync().ConfigureAwait(true);
    }

    // The server may have some of it by then. A sign-in that ended closes the dialog all the same.
    internal static void StayWhileWorking(ContentDialog dialog, Workbench workbench, VaultPeopleEditor editor)
    {
        var session = workbench.SignInSession;
        dialog.Closing += (_, args) => args.Cancel = editor.IsWorking
            && args.Result == ContentDialogResult.None
            && workbench.SignInSession == session;
    }

    internal static TextBox NameBox(string text)
    {
        var box = new TextBox { Header = Strings.Get("VaultNameHeader"), Text = text };
        AutomationProperties.SetAutomationId(box, "VaultNameBox");
        return box;
    }

    internal static bool IsTooLong(string name) => !string.IsNullOrWhiteSpace(name) && !VaultDraft.IsName(name);

    internal static TextBlock Note(string text) => new()
    {
        Text = text,
        TextWrapping = TextWrapping.Wrap,
        Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"],
    };

    internal static ScrollViewer Scrolling(StackPanel body)
    {
        // Room for a focus rectangle and the scroll bar beside the controls.
        body.Margin = new Thickness(4, 0, 16, 4);
        return new ScrollViewer { Content = body, MaxHeight = 480, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
    }
}

// The people a vault is about to get, each with what they may do: in Add people and in New vault.
internal sealed class VaultPeopleEditor
{
    private readonly VaultDraft _draft;
    private readonly Func<string> _team;
    private readonly Func<(IReadOnlyList<TeamPerson> People, bool Known)> _candidates;
    private readonly Func<Task> _read;

    public VaultPeopleEditor(
        VaultDraft draft,
        Func<string> team,
        Func<(IReadOnlyList<TeamPerson> People, bool Known)> candidates,
        Func<Task> read)
    {
        _draft = draft;
        _team = team;
        _candidates = candidates;
        _read = read;
        Render();
    }

    // The people picked changed, or whether the dialog is working.
    public event EventHandler? Edited;

    public StackPanel Element { get; } = new() { Spacing = 8 };

    public bool IsWorking { get; private set; }

    public async Task<bool> WhileWorkingAsync(Func<Task<bool>> work)
    {
        ArgumentNullException.ThrowIfNull(work);
        IsWorking = true;
        Show();
        try
        {
            return await work().ConfigureAwait(true);
        }
        finally
        {
            IsWorking = false;
            Show();
        }
    }

    // The name can be typed meanwhile.
    public async Task WhileReadingAsync(Func<Task> read)
    {
        ArgumentNullException.ThrowIfNull(read);
        await read().ConfigureAwait(true);
        if (!IsWorking)
        {
            Show();
        }
    }

    public void Show()
    {
        Render();
        Edited?.Invoke(this, EventArgs.Empty);
    }

    private void Render()
    {
        var (people, known) = _candidates();
        var choices = _draft.Choices(people);
        Element.Children.Clear();
        foreach (var entry in _draft.Entries)
        {
            AddRow(entry, people);
        }

        Element.Children.Add(AddButton(choices, people));
        if (IsWorking)
        {
            Element.Children.Add(KeyDialogs.Working(Strings.Get("VaultWorking")));
        }
        else if (!known)
        {
            var again = new Button { Content = Strings.Get("AccountTryAgain") };
            again.Click += async (_, _) => await WhileWorkingAsync(async () =>
            {
                await _read().ConfigureAwait(true);
                return true;
            }).ConfigureAwait(true);
            var bar = new InfoBar
            {
                Severity = InfoBarSeverity.Warning,
                Message = Strings.Get("VaultPeopleUnread"),
                IsClosable = false,
                IsOpen = true,
                ActionButton = again,
            };
            AutomationProperties.SetAutomationId(bar, "VaultPeopleUnread");
            Element.Children.Add(bar);
        }
        else if (_draft.Entries.Count == 0 && choices.Count == 0)
        {
            Element.Children.Add(VaultDialogs.Note(Strings.Get("VaultNobodyToAdd")));
        }
    }

    private static string NameAmong(VaultPerson person, IReadOnlyList<TeamPerson> people) =>
        VaultText.NameAmong(person, people.Select(each => each.Person));

    private DropDownButton AddButton(IReadOnlyList<TeamPerson> choices, IReadOnlyList<TeamPerson> people)
    {
        var menu = new MenuFlyout();
        void AddItem(string text, IReadOnlyList<TeamPerson> picked)
        {
            var item = new MenuFlyoutItem { Text = text };
            item.Click += (_, _) =>
            {
                _draft.Add(picked);
                Show();
            };
            menu.Items.Add(item);
        }

        AddItem(Strings.Format("VaultAddEveryone", _team()), choices);
        menu.Items.Add(new MenuFlyoutSeparator());
        foreach (var person in choices)
        {
            AddItem(NameAmong(person.Person, people), [person]);
        }

        var button = new DropDownButton
        {
            Content = Strings.Get("VaultAddPerson"),
            Flyout = menu,
            IsEnabled = !IsWorking && choices.Count > 0,
        };
        AutomationProperties.SetAutomationId(button, "VaultAddPerson");
        return button;
    }

    private void AddRow(VaultDraftEntry entry, IReadOnlyList<TeamPerson> people)
    {
        var account = entry.Person.Account;
        var name = NameAmong(entry.Person, people);
        var row = new Grid { ColumnSpacing = 8 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.Children.Add(new TextBlock
        {
            Text = name,
            VerticalAlignment = VerticalAlignment.Center,
            TextTrimming = TextTrimming.CharacterEllipsis,
        });
        var permission = Permission(entry, name);
        Grid.SetColumn(permission, 1);
        row.Children.Add(permission);
        var remove = new Button { Content = Strings.Get("VaultDraftRemove"), IsEnabled = !IsWorking };
        AutomationProperties.SetName(remove, Strings.Format("VaultDraftRemoveName", name));
        remove.Click += (_, _) =>
        {
            _draft.Remove(account);
            Show();
        };
        Grid.SetColumn(remove, 2);
        row.Children.Add(remove);
        Element.Children.Add(row);
        if (entry.Refusal is { } refusal)
        {
            Element.Children.Add(new InfoBar
            {
                Severity = InfoBarSeverity.Error,
                Message = VaultText.Failure(refusal, entry.Person),
                IsClosable = false,
                IsOpen = true,
            });
        }
    }

    private FrameworkElement Permission(VaultDraftEntry entry, string name)
    {
        if (_draft.UsesTeamRoles)
        {
            return new TextBlock { Text = VaultText.Role(entry.Role), VerticalAlignment = VerticalAlignment.Center };
        }

        var box = new ComboBox { IsEnabled = !IsWorking };
        foreach (var role in VaultDraft.Roles)
        {
            box.Items.Add(VaultText.Role(role));
        }

        box.SelectedIndex = VaultDraft.Roles.ToList().IndexOf(entry.Role);
        box.SelectionChanged += (_, _) =>
        {
            if (box.SelectedIndex >= 0)
            {
                _draft.SetRole(entry.Person.Account, VaultDraft.Roles[box.SelectedIndex]);
            }
        };
        AutomationProperties.SetName(box, Strings.Format("VaultDraftPermission", name));
        return box;
    }
}
