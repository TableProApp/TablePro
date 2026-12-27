using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Team Library's connection dialogs, worded as the macOS app's publish alert and local credential prompt.
internal static class TeamConnectionDialogs
{
    // The team picked, under the sign-in shown when the dialog opened; null when the person cancelled.
    public static async Task<TeamDestination?> ConfirmPublishAsync(
        FrameworkElement owner,
        Workbench workbench,
        IReadOnlyList<SavedConnection> connections,
        TeamView team)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(connections);
        ArgumentNullException.ThrowIfNull(team);
        // Taken before the dialog waits: a publish under another sign-in never goes.
        var destination = workbench.TeamLibrary.Destination(team.TeamId);
        var dialog = KeyDialogs.Dialog(owner, "TeamPublishConnectionsDialog");
        // One connection is named, as the macOS alert names it; several are counted.
        dialog.Title = connections is [var only]
            ? Strings.Format("TeamPublishConnectionTitle", only.Name, TeamText.Team(team.Name))
            : Strings.Plural("TeamPublishConnectionsTitle", connections.Count, connections.Count, TeamText.Team(team.Name));
        dialog.PrimaryButtonText = Strings.Get("TeamPublishButton");
        dialog.CloseButtonText = Strings.Get("Cancel");
        var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
        body.Children.Add(KeyDialogs.Paragraph(Strings.Get(
            team.SyncsPasswords ? "TeamPublishConnectionsExplain" : "TeamPublishConnectionsExplainNoPasswords")));
        if (TeamText.CreatesKeys(team))
        {
            body.Children.Add(KeyDialogs.Paragraph(Strings.Get("TeamPublishCreatesKeys")));
        }

        dialog.Content = body;
        using var guard = new KeyDialogs.SessionGuard(workbench, dialog);
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary
            ? destination
            : null;
    }

    // Asked once per destination before the first connect of a team's copy that would use this computer's own
    // credentials; Cancel is the default, and a connect cancelled meanwhile closes it.
    public static async Task<LocalUseAnswer> AskLocalUseAsync(
        FrameworkElement owner,
        Workbench workbench,
        LocalUseQuestion question,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(question);
        var connection = question.Connection;
        var opensFile = workbench.IsFileEngine(connection.EngineId);
        var signsIn = !opensFile || question.Uses.Any(use => use is not LocalUse.File);
        var dialog = KeyDialogs.Dialog(owner, "LocalUseDialog");
        dialog.Title = Strings.Get(signsIn ? "LocalUseTitle" : "LocalUseFileTitle");
        dialog.PrimaryButtonText = Strings.Get(signsIn ? "LocalUseConnect" : "LocalUseOpen");
        dialog.CloseButtonText = Strings.Get("Cancel");
        dialog.DefaultButton = ContentDialogButton.Close;
        var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
        var destination = DestinationText.Connection(connection, opensFile);
        body.Children.Add(KeyDialogs.Paragraph(Strings.Format(
            signsIn ? "LocalUseSummary" : "LocalUseFileSummary",
            connection.Name,
            destination)));
        var uses = new StackPanel { Spacing = 4 };
        AutomationProperties.SetAutomationId(uses, "LocalUses");
        foreach (var use in question.Uses)
        {
            uses.Children.Add(KeyDialogs.Paragraph(Use(use)));
        }

        body.Children.Add(uses);
        body.Children.Add(KeyDialogs.Paragraph(Strings.Get(signsIn ? "LocalUseFromTeam" : "LocalUseFileFromTeam")));
        body.Children.Add(KeyDialogs.Paragraph(Strings.Get(signsIn ? "LocalUseWarning" : "LocalUseFileWarning")));
        dialog.Content = body;
        using var registration = cancellationToken.Register(dialog.Hide);
        return await WindowDialogs.ShowAsync(dialog, owner, cancellationToken).ConfigureAwait(true) == ContentDialogResult.Primary
            && !cancellationToken.IsCancellationRequested
            ? LocalUseAnswer.Connect
            : LocalUseAnswer.Cancel;
    }

    // Each SSH use names the server it signs in to, so a hop the person never typed is in the question.
    private static string Use(LocalUse use) => use switch
    {
        LocalUse.SshAgent agent => Strings.Format("LocalUseSshAgent", Server(agent.Host, agent.Port)),
        LocalUse.SshKeyFile key => Strings.Format("LocalUseSshKeyFile", key.Path, Server(key.Host, key.Port)),
        LocalUse.SshDefaultKeys keys => Strings.Format("LocalUseSshDefaultKeys", Server(keys.Host, keys.Port)),
        LocalUse.SshProfile profile => Strings.Format("LocalUseSshProfile", profile.Id),
        LocalUse.File file => Strings.Format("LocalUseFile", file.Path),
        _ => string.Empty,
    };

    private static string Server(string host, int port) => Strings.Format("LocalUseServer", DestinationText.Shown(host), port);
}
