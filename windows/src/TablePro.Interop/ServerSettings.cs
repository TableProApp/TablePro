using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// One server variable or status counter, as the engine reports it; the app shows the value with its unit.
public sealed record ServerSettingInfo(string Name, string? Value, string? Category, string? Description, string? Unit);

// Which of the two lists the engine can read, so the dialog offers only those.
public sealed record ServerSettingsSupportInfo(bool Variables, bool Status);

public sealed partial class DatabaseSession
{
    // Read again on each call; a session with no connection offers neither list.
    public ServerSettingsSupportInfo ServerSettingsSupport()
    {
        var support = CoreCall.Run(_session.ServerSettingsSupport);
        return new ServerSettingsSupportInfo(support.Variables, support.Status);
    }

    // The server's variables, read on an editor session of its own, so a workspace transaction never sees it.
    public async Task<IReadOnlyList<ServerSettingInfo>> ServerVariablesAsync(CancellationToken ct = default)
    {
        var settings = await CoreCall.RunAsync(token => _session.ServerVariables(token), ct).ConfigureAwait(false);
        return [.. settings.Select(Setting)];
    }

    // The server's status counters, read the same way.
    public async Task<IReadOnlyList<ServerSettingInfo>> ServerStatusAsync(CancellationToken ct = default)
    {
        var settings = await CoreCall.RunAsync(token => _session.ServerStatus(token), ct).ConfigureAwait(false);
        return [.. settings.Select(Setting)];
    }

    private static ServerSettingInfo Setting(Native.ServerSettingInfo setting) => new(
        setting.Name,
        setting.Value,
        setting.Category,
        setting.Description,
        setting.Unit);
}