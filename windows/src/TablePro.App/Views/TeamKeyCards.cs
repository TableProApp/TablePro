using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The cards about a key that the Team keys page and a vault's page share. Button is the page's own, which runs one flow at
// a time.
internal sealed class TeamKeyCards(
    FrameworkElement page,
    Workbench workbench,
    Func<string, string, Func<Task>, Button> button)
{
    public SettingsCard Notice(TeamKeysModel model, TeamKeyNotice notice, bool mustCompare = false)
    {
        ArgumentNullException.ThrowIfNull(model);
        ArgumentNullException.ThrowIfNull(notice);
        var member = notice.Account is { } account ? model.Member(account) : null;
        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        if (notice.Kind == TeamKeyNoticeKind.KeysChanged && member is { Status: MemberKeyStatus.Alert })
        {
            actions.Children.Add(button(
                "TeamNoticeCompare",
                "TeamCompare",
                () => TeamDialogs.KeyChangeAsync(page, workbench, model, member, mustCompare)));
        }
        else if (notice.Kind == TeamKeyNoticeKind.KeysChanged && member is { Status: MemberKeyStatus.WordsDiffer })
        {
            actions.Children.Add(button(
                "TeamNoticeCompare",
                "TeamCompare",
                () => TeamDialogs.ConfirmMemberAsync(page, workbench, model, member)));
        }
        else if (notice.Kind == TeamKeyNoticeKind.RestartHeld)
        {
            actions.Children.Add(button(
                "TeamNoticeCompare",
                "TeamCompare",
                () => TeamDialogs.HeldRestartAsync(page, workbench, model)));
        }

        actions.Children.Add(button("TeamNoticeDismiss", "TeamDismiss", () => model.DismissAsync(notice)));
        var text = model.Team.InVault
            && notice.Kind is (TeamKeyNoticeKind.Restarted or TeamKeyNoticeKind.SupersededWrap)
                ? Strings.Get("VaultKeyNotice_" + notice.Kind)
                : TeamText.Notice(notice, member);
        return Card("TeamKeyNotice", text, null, actions);
    }

    // What this person can do about a member's key, null when nothing. mustCompare: a key hangs on their new keys.
    public Button? MemberButton(TeamKeysModel model, MemberKeys member, bool mustCompare = false)
    {
        ArgumentNullException.ThrowIfNull(model);
        ArgumentNullException.ThrowIfNull(member);
        Button? action = model.ActionFor(member) switch
        {
            TeamMemberAction.Confirm => button(
                "TeamMemberConfirm",
                "TeamConfirmEllipsis",
                () => TeamDialogs.ConfirmMemberAsync(page, workbench, model, member)),
            TeamMemberAction.CompareAgain => button(
                "TeamMemberCompareAgain",
                "TeamCompareWords",
                () => TeamDialogs.ConfirmMemberAsync(page, workbench, model, member)),
            TeamMemberAction.CompareKeyChange => button(
                "TeamMemberCompare",
                "TeamCompare",
                () => TeamDialogs.KeyChangeAsync(page, workbench, model, member, mustCompare)),
            _ => null,
        };
        if (action is not null)
        {
            AutomationProperties.SetName(action, Strings.Format(
                model.ActionFor(member) == TeamMemberAction.Confirm ? "TeamConfirmName" : "TeamCompareName",
                TeamText.MemberName(member)));
        }

        return action;
    }

    // A device the team stopped on: an owner or admin who held its version confirms it again by rotating.
    public SettingsCard Stopped(TeamKeysModel model, StoppedDevice device)
    {
        ArgumentNullException.ThrowIfNull(model);
        ArgumentNullException.ThrowIfNull(device);
        var who = device.IsSelf
            ? Strings.Get("TeamStoppedOwnDevice")
            : Strings.Format("TeamStoppedDevice", device.Name ?? device.Email ?? Strings.Get("KeysUnnamedTeammate"));
        var action = device.CanReconfirm && model.Snapshot is { NeedsUpdate: false }
            ? button("TeamStoppedConfirm", "TeamConfirmAgain", () => RotateAsync(
                model,
                "TeamReconfirmTitle",
                model.Team.InVault ? "VaultReconfirmMessage" : "TeamReconfirmMessage"))
            : null;
        return Card(
            "TeamStoppedDevice",
            who,
            Strings.Format(
                device switch
                {
                    { CanReconfirm: true } => "TeamStoppedAt",
                    { ConfirmedAgain: true } => "TeamStoppedConfirmedAgain",
                    _ => "TeamStoppedAtOthers",
                },
                device.Version),
            action);
    }

    public async Task RotateAsync(TeamKeysModel model, string title, string message)
    {
        ArgumentNullException.ThrowIfNull(model);
        if (await KeyDialogs.ConfirmAsync(
                page,
                Strings.Get(title),
                Strings.Get(message),
                Strings.Get(model.Team.InVault ? "VaultChangeKeyButton" : "TeamRotateButton"),
                "TeamRotateDialog").ConfigureAwait(true))
        {
            await model.RotateAsync([]).ConfigureAwait(true);
        }
    }

    // The secrets someone who left could read, to change on the servers they sign in to.
    public IEnumerable<SettingsCard> ToRotate(TeamKeysModel model)
    {
        ArgumentNullException.ThrowIfNull(model);
        if (model.ToRotate.Count == 0)
        {
            yield break;
        }

        var inVault = model.Team.InVault;
        yield return Card(
            "TeamKeysToRotate",
            Strings.Get(inVault ? "VaultToRotateTitle" : "TeamToRotateTitle"),
            Strings.Get(inVault ? "VaultToRotateExplain" : "TeamToRotateExplain"),
            null);
        foreach (var credential in model.ToRotate)
        {
            yield return Card(
                "TeamKeysToRotateItem",
                credential.ConnectionName ?? CopyName(model.Team.Id, credential) ?? Strings.Get("TeamToRotateUnnamed"),
                TeamText.SecretName(credential.Field),
                null);
        }
    }

    // A team's copy is named by that team's library, which this computer never saves; another team's copy of the same
    // connection keeps its id and may carry another name.
    public string? CopyName(string team, CredentialToRotate credential) => workbench.TeamLibrary.Connections
        .FirstOrDefault(row => row.Team == team
            && string.Equals(row.Id, credential.ParentId, StringComparison.OrdinalIgnoreCase))?.Name;

    public static SettingsCard Card(string automationId, string header, string? description, object? content)
    {
        var card = new SettingsCard { Header = header };
        if (description is not null)
        {
            card.Description = description;
        }

        if (content is not null)
        {
            card.Content = content;
        }

        AutomationProperties.SetAutomationId(card, automationId);
        return card;
    }
}
