using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

internal static class NewVaultDialog
{
    // Team is the one it was asked from; without one the first that takes another vault.
    public static async Task ShowAsync(FrameworkElement owner, Workbench workbench, IShell shell, VaultTeam? team = null)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(shell);
        var dialog = KeyDialogs.Dialog(owner, "NewVaultDialog");
        using var guard = new KeyDialogs.SessionGuard(workbench, dialog);
        var model = new NewVaultModel(team, workbench.TeamVaults, guard.TeamAsync);
        if (model.Team is null)
        {
            return;
        }

        dialog.Title = Strings.Get("NewVaultTitle");
        dialog.PrimaryButtonText = Strings.Get("NewVaultCreate");
        dialog.CloseButtonText = Strings.Get("Cancel");
        dialog.IsPrimaryButtonEnabled = false;
        var lead = KeyDialogs.Paragraph(Strings.Get("NewVaultMessage"));
        var name = VaultDialogs.NameBox(string.Empty);
        var tooLong = VaultDialogs.Note(Strings.Get("VaultError_Name"));
        var teams = Teams(model);
        var people = KeyDialogs.Heading(Strings.Get("VaultPeopleHeading"));
        var ownerNote = VaultDialogs.Note(string.Empty);
        var readAgain = new Button { Content = Strings.Get("AccountTryAgain") };
        AutomationProperties.SetAutomationId(readAgain, "NewVaultReadOwner");
        var notes = VaultDialogs.Note(string.Empty);
        var notice = new InfoBar { IsClosable = false };
        AutomationProperties.SetAutomationId(notice, "NewVaultNotice");
        var editor = new VaultPeopleEditor(
            model.Draft,
            () => TeamText.Team(model.Team?.Name),
            () => (model.Candidates, model.KnowsPeople),
            model.ReadPeopleAsync);
        var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
        foreach (var part in new FrameworkElement[]
        {
            lead, name, tooLong, teams, people, ownerNote, readAgain, editor.Element, notes, notice,
        })
        {
            body.Children.Add(part);
        }

        void Render()
        {
            var made = model.Made is not null;
            lead.Visibility = Shown(!made);
            notes.Visibility = Shown(!made);
            name.IsEnabled = model.CanChange && !editor.IsWorking;
            tooLong.Visibility = Shown(VaultDialogs.IsTooLong(name.Text));
            teams.IsEnabled = model.CanChange && !editor.IsWorking;
            teams.Visibility = Shown(model.Teams.Count > 1);
            // The owner is in every vault and is never picked. Only the person here can tell that it is the right one.
            ownerNote.Visibility = Shown(model.KnowsOwner ? model.Owner is { IsSelf: false } : !made);
            ownerNote.Text = model is { KnowsOwner: true, Owner: { } boss }
                ? Strings.Format("NewVaultOwner", VaultText.FullName(boss))
                : Strings.Get("NewVaultOwnerUnknown");
            readAgain.Visibility = Shown(model.MissesOwner);
            notes.Text = Strings.Sentences(
                Strings.Get("VaultNameNote"),
                Strings.Get("VaultPermissionsNote"),
                model.Owner is { } holder ? VaultText.OnlyHolder(holder) : null);
            dialog.IsPrimaryButtonEnabled = !editor.IsWorking && model.CanCreate;
            dialog.PrimaryButtonText = Strings.Get(made || model.MayExist ? "AccountTryAgain" : "NewVaultCreate");
            dialog.CloseButtonText = Strings.Get(made ? "NewVaultOpen" : "Cancel");
            var refused = made && model.Draft.Entries.Count > 0;
            notice.Severity = refused ? InfoBarSeverity.Warning : InfoBarSeverity.Error;
            notice.Message = model.Failure is { } failure ? VaultText.MakeFailure(failure, model.MayExist)
                : model.MayExist ? Strings.Get("NewVaultMayExist")
                : refused ? Strings.Get("NewVaultNotEveryone")
                : string.Empty;
            notice.IsOpen = notice.Message.Length > 0 && !editor.IsWorking;
        }

        editor.Edited += (_, _) => Render();
        name.TextChanged += (_, _) =>
        {
            model.Name = name.Text;
            Render();
        };
        teams.SelectionChanged += (_, _) =>
        {
            if (teams.SelectedIndex >= 0)
            {
                model.Pick(model.Teams[teams.SelectedIndex]);
                editor.Show();
            }
        };
        // Not turned off while it reads, which would take the keyboard away from it.
        readAgain.Click += async (_, _) =>
        {
            if (!editor.IsWorking)
            {
                await editor.WhileWorkingAsync(async () =>
                {
                    await model.ReadPeopleAsync().ConfigureAwait(true);
                    return true;
                }).ConfigureAwait(true);
            }
        };
        var finished = false;
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            var deferral = args.GetDeferral();
            finished = await editor.WhileWorkingAsync(model.CreateAsync).ConfigureAwait(true);
            args.Cancel = !finished;
            deferral.Complete();
        };
        VaultDialogs.StayWhileWorking(dialog, workbench, editor);
        var session = workbench.SignInSession;
        var (shown, known) = (model.Candidates, model.KnowsPeople);
        // A read in the background can name another owner or lose the list. An open menu stays while the people do.
        void OnVaultsChanged(object? sender, EventArgs e)
        {
            var same = known == model.KnowsPeople && shown.SequenceEqual(model.Candidates);
            (shown, known) = (model.Candidates, model.KnowsPeople);
            if (same || editor.IsWorking)
            {
                Render();
            }
            else
            {
                editor.Show();
            }
        }

        // The people of the team may be new since the last read.
        name.Loaded += async (_, _) => await editor.WhileReadingAsync(model.ReadPeopleAsync).ConfigureAwait(true);
        dialog.Content = VaultDialogs.Scrolling(body);
        Render();
        workbench.TeamVaults.Changed += OnVaultsChanged;
        try
        {
            await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        }
        finally
        {
            workbench.TeamVaults.Changed -= OnVaultsChanged;
        }

        if (model.MayExist && workbench.SignInSession == session)
        {
            await model.ReadPeopleAsync().ConfigureAwait(true);
        }

        // The vault is on the server by then, so its page opens with whoever got in.
        if (model is { Made: { } vault, Team: { } its } && workbench.SignInSession == session)
        {
            shell.ShowVault(its, vault);
        }
    }

    private static ComboBox Teams(NewVaultModel model)
    {
        var box = new ComboBox { Header = Strings.Get("NewVaultTeam"), HorizontalAlignment = HorizontalAlignment.Stretch };
        foreach (var team in model.Teams)
        {
            box.Items.Add(TeamText.Team(team.Name));
        }

        box.SelectedIndex = model.Teams.ToList().IndexOf(model.Team!);
        AutomationProperties.SetAutomationId(box, "NewVaultTeam");
        return box;
    }

    private static Visibility Shown(bool shown) => shown ? Visibility.Visible : Visibility.Collapsed;
}
