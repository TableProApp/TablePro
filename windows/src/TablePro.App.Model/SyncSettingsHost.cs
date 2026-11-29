using System.Text.Json.Nodes;
using TablePro.Interop;

namespace TablePro.App.Model;

// The app's settings where the host reads and writes them, on the thread that owns them.
public interface ISettingsAccess
{
    AppSettings Settings { get; }

    Task<T> OnAppThreadAsync<T>(Func<T> work);

    // On disk when this returns, else it throws; the engine is told nothing, since it wrote them.
    void ApplySynced(AppSettings settings);
}

// The core's settings host, as the macOS app's HostSettingsCatalog (docs/decisions/0043-settings-sync.md).
public sealed class SyncSettingsHost(ISettingsAccess app, SettingsKeptFile keptFile, string build) : ISyncSettings
{
    // Past these a pull fails rather than drop a category, which would read as deleted (core ADR 0051, Limits).
    public const int MaximumDocumentBytes = 1 << 20;
    public const int MaximumKeptCategories = 512;
    public const long MaximumKeptBytes = 4 << 20;

    private SettingsKept? _kept;

    public Task<IReadOnlyList<SettingsDocument>> CategoriesAsync() => app.OnAppThreadAsync(Categories);

    public Task ApplyAsync(string category, string? document)
    {
        ArgumentNullException.ThrowIfNull(category);
        return app.OnAppThreadAsync(() =>
        {
            Apply(category, document);
            return true;
        });
    }

    private IReadOnlyList<SettingsDocument> Categories()
    {
        var before = Kept();
        var kept = before.Copy();
        TryKeptWithThisBuild(kept);
        var reported = new List<SettingsDocument>();
        foreach (var category in SettingsCatalog.Categories)
        {
            if (kept.Report(category, SettingsCatalog.Document(app.Settings, category)) is { } document)
            {
                reported.Add(new SettingsDocument(category, document.ToJsonString()));
            }
        }

        foreach (var category in kept.Entries.Keys.Where(category => !SettingsCatalog.Names(category)).ToList())
        {
            if (kept.Report(category, null) is { } document)
            {
                reported.Add(new SettingsDocument(category, document.ToJsonString()));
            }
        }

        Save(kept, before);
        return reported;
    }

    // The engine removes only a theme or a column layout, which this app has neither of, so only kept ones go.
    private void Apply(string category, string? document)
    {
        var before = Kept();
        var kept = before.Copy();
        if (document is null)
        {
            kept.Forget(category);
            Save(kept, before);
            return;
        }

        if (document.Length > MaximumDocumentBytes)
        {
            throw new InvalidDataException("a settings document is over its budget");
        }

        Write(kept, category, JsonNode.Parse(document));
        // Measured on what would be kept after this pull, so a replay of a kept category is never refused.
        if (kept.Entries.Count > MaximumKeptCategories || kept.Bytes > MaximumKeptBytes)
        {
            throw new InvalidDataException("the kept settings are over their budget");
        }

        if (kept.Entries.Count > 0 && before.Entries.Count == 0)
        {
            kept.TriedBuild = build;
        }

        Save(kept, before);
    }

    private void Write(SettingsKept kept, string category, JsonNode? sent)
    {
        if (!SettingsCatalog.Names(category))
        {
            kept.RecordDocument(category, sent, null);
            return;
        }

        if (sent is not JsonObject options)
        {
            kept.RecordDocument(category, sent, SettingsCatalog.Document(app.Settings, category));
            return;
        }

        app.ApplySynced(SettingsCatalog.Apply(app.Settings, category, options));
        kept.RecordOptions(category, options, SettingsCatalog.Document(app.Settings, category));
    }

    // Once per build, since a newer one may read what an older one kept; an edit made here is never written over.
    private void TryKeptWithThisBuild(SettingsKept kept)
    {
        if (kept.Entries.Count == 0 || kept.TriedBuild == build)
        {
            return;
        }

        foreach (var category in kept.Entries.Keys.Where(SettingsCatalog.Names).ToList())
        {
            var local = SettingsCatalog.Document(app.Settings, category);
            if (kept.Report(category, local) is { } document)
            {
                Write(kept, category, document);
            }
        }

        kept.TriedBuild = build;
    }

    private SettingsKept Kept() => _kept ??= keptFile.Read();

    // A copy replaces the held one only once on disk, so a failed write leaves nothing in memory the file lacks.
    private void Save(SettingsKept kept, SettingsKept before)
    {
        if (!kept.SameAs(before))
        {
            keptFile.Write(kept);
        }

        _kept = kept;
    }
}
