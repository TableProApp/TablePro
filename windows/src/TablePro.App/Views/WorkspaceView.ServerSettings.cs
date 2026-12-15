using TablePro.Interop;

namespace TablePro.App.Views;

// The server's variables and status counters from the Database menu, each read on an editor of its own.
public sealed partial class WorkspaceView
{
    public bool CanShowServerSettings
    {
        get
        {
            if (_session is not { } session || _exporting is not null || _savingPending)
            {
                return false;
            }

            return SettingsSupport(session) is { } support && (support.Variables || support.Status);
        }
    }

    public async Task ShowServerSettingsAsync()
    {
        if (_session is not { } session || _exporting is not null || _savingPending)
        {
            return;
        }

        if (SettingsSupport(session) is not { } support || (!support.Variables && !support.Status))
        {
            return;
        }

        try
        {
            await ServerSettingsDialogs.ShowAsync(this, session, support).ConfigureAwait(true);
        }
        catch (ObjectDisposedException)
        {
            // The window let go of its session while the dialog was open.
        }
    }

    private static ServerSettingsSupportInfo? SettingsSupport(DatabaseSession session)
    {
        try
        {
            return session.ServerSettingsSupport();
        }
        catch (ObjectDisposedException)
        {
            // The window let go of its session while the menu was asked for.
            return null;
        }
    }
}