using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public abstract record ServerSettingText
{
    private ServerSettingText()
    {
    }

    public sealed record Server(string Text) : ServerSettingText;

    // Words the core would otherwise write in English; the app words the key from its own strings.
    public sealed record App(string Key) : ServerSettingText;
}

public enum ServerSettingMeasure
{
    Value,

    // A count the server has added to since it started, which a counter named per second can hold in place of its rate.
    Total,
}

public sealed record ServerSettingInfo(
    string Name,
    string? Value,
    string? Unit,
    ServerSettingText? Category,
    ServerSettingText? Description,
    ServerSettingMeasure Measure);

public sealed record ServerSettingsSupportInfo(bool Variables, bool Status);

public sealed partial class DatabaseSession
{
    // Read again on each call; a session with no connection offers neither list.
    public ServerSettingsSupportInfo ServerSettingsSupport()
    {
        var support = CoreCall.Run(_session.ServerSettingsSupport);
        return new ServerSettingsSupportInfo(support.Variables, support.Status);
    }

    // On an editor session of its own, under the core's metadata deadline.
    public async Task<IReadOnlyList<ServerSettingInfo>> ServerVariablesAsync(CancellationToken ct = default)
    {
        var settings = await CoreCall.RunAsync(token => _session.ServerVariables(token), ct).ConfigureAwait(false);
        return [.. settings.Select(Setting)];
    }

    public async Task<IReadOnlyList<ServerSettingInfo>> ServerStatusAsync(CancellationToken ct = default)
    {
        var settings = await CoreCall.RunAsync(token => _session.ServerStatus(token), ct).ConfigureAwait(false);
        return [.. settings.Select(Setting)];
    }

    private static ServerSettingInfo Setting(Native.ServerSettingInfo setting) => new(
        setting.Name,
        setting.Value,
        setting.Unit,
        Text(setting.Category),
        Text(setting.Description),
        setting.Measure == Native.ServerSettingMeasureTag.Total
            ? ServerSettingMeasure.Total
            : ServerSettingMeasure.Value);

    private static ServerSettingText? Text(Native.ServerSettingText? text) => text switch
    {
        Native.ServerSettingText.Server server => new ServerSettingText.Server(server.Text),
        Native.ServerSettingText.App app => new ServerSettingText.App(app.Key),
        _ => null,
    };
}
