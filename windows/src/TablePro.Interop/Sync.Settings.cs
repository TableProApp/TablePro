using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// One category of the app's settings as one JSON document (core ADR 0091).
public sealed record SettingsDocument(string Category, string Document);

// The app's settings as TablePro Sync's windows_settings records. The core calls it on a thread of its own, and a
// failure fails the pass, so a category the app could not read is never taken for deleted.
public interface ISyncSettings
{
    // Every category that holds a value. One the app does not name, as a newer build wrote it, comes back as applied.
    Task<IReadOnlyList<SettingsDocument>> CategoriesAsync();

    // Null removes the category. Returns once the write is on disk, since the engine commits its base after it.
    Task ApplyAsync(string category, string? document);
}

// The detail names no category or value: what a settings record holds stays out of the core's log.
internal sealed class SettingsBridge(ISyncSettings host) : Native.HostSettings
{
    public async Task<Native.SettingsCategoryArg[]> Categories()
    {
        try
        {
            var documents = await host.CategoriesAsync().ConfigureAwait(false);
            return [.. documents.Select(document => new Native.SettingsCategoryArg(document.Category, document.Document))];
        }
        catch (Exception exception)
        {
            throw new Native.HostSecretException.Failed("the settings could not be read: " + exception.GetType().Name);
        }
    }

    public async Task Apply(string category, string? document)
    {
        try
        {
            await host.ApplyAsync(category, document).ConfigureAwait(false);
        }
        catch (Exception exception)
        {
            throw new Native.HostSecretException.Failed("the settings could not be written: " + exception.GetType().Name);
        }
    }
}
