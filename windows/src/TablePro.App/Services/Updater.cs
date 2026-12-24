using System.Net.Http;
using TablePro.App.Model;
using Windows.ApplicationModel;
using Windows.Management.Deployment;

namespace TablePro.App.Services;

internal abstract record UpdateState
{
    // Only an installed package has a package version and an App Installer file to follow.
    public sealed record Unsupported : UpdateState;

    // The Microsoft Store installs its updates, and no App Installer file names its package (ADR 0061).
    public sealed record FromStore : UpdateState;

    // The organization's UpdateChecksAllowed turned this app's own checks off (core ADR 0055).
    public sealed record Managed : UpdateState;

    public sealed record NotChecked : UpdateState;

    public sealed record Checking : UpdateState;

    public sealed record Current(DateTimeOffset CheckedAt) : UpdateState;

    public sealed record Available(string Version, DateTimeOffset CheckedAt) : UpdateState;

    public sealed record Installing(string Version, uint Percent) : UpdateState;

    // Installed without the restart ForceTargetAppShutdown asks for; Windows finishes it when the app closes.
    public sealed record ReadyToRestart(string Version) : UpdateState;

    public sealed record Failed(string Reason, DateTimeOffset CheckedAt) : UpdateState;
}

// Reads the App Installer file this install follows and installs the update it names (ADR 0020).
internal sealed class Updater
{
    private static readonly HttpClient Http = new() { Timeout = TimeSpan.FromSeconds(30) };

    private Uri? _offered;
    private int _generation;
    // Apart from State, since an install under way keeps its state and a failed one must not let checks run.
    private bool _checksAllowed = true;
    // The check under way, cancelled when the organization turns checks off so it sends nothing more.
    private CancellationTokenSource? _checking;

    public UpdateState State { get; private set; } =
        AppStorage.IsFromStore ? new UpdateState.FromStore()
        : AppStorage.IsPackaged ? new UpdateState.NotChecked()
        : new UpdateState.Unsupported();

    // Raised on the UI thread after State changed.
    public event EventHandler? Changed;

    // The channel Settings shows: its own choice, else the channel of the file this install came from.
    public static UpdateChannel ChannelFor(UpdateChannel? chosen)
    {
        if (chosen is not null || !AppStorage.IsPackaged)
        {
            return chosen ?? UpdateChannel.Stable;
        }

        try
        {
            return UpdateFeeds.Effective(InstalledPackage().GetAppInstallerInfo()?.Uri, null);
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
            return UpdateChannel.Stable;
        }
    }

    // On Package.Current itself the check fails with access denied (Package.CheckUpdateAvailabilityAsync, Remarks).
    private static Package InstalledPackage() =>
        new PackageManager().FindPackageForUser(string.Empty, Package.Current.Id.FullName);

    public static Uri ReleaseNotes(string version) =>
        AppStorage.IsFromStore ? StoreListing.Page : UpdateFeeds.ReleaseNotes(version);

    public static Version PackageVersion()
    {
        var version = Package.Current.Id.Version;
        return new Version(version.Major, version.Minor, version.Build, version.Revision);
    }

    // Windows still checks an App Installer install on its own; a check under way stops, an install goes on.
    public void Manage(bool checksAllowed)
    {
        _checksAllowed = checksAllowed;
        switch (State)
        {
            case UpdateState.Unsupported or UpdateState.FromStore or UpdateState.Installing
                or UpdateState.ReadyToRestart:
                return;
            case UpdateState.Managed when checksAllowed:
                Set(new UpdateState.NotChecked());
                return;
            case not UpdateState.Managed when !checksAllowed:
                ++_generation;
                _checking?.Cancel();
                _offered = null;
                Set(new UpdateState.Managed());
                return;
        }
    }

    // A check started while another runs replaces it, so a channel changed mid-check reads the new channel's file.
    public async Task CheckAsync(UpdateChannel? channel)
    {
        if (!_checksAllowed || State is UpdateState.Unsupported or UpdateState.FromStore or UpdateState.Managed
            or UpdateState.Installing or UpdateState.ReadyToRestart)
        {
            return;
        }

        var generation = ++_generation;
        _checking?.Cancel();
        using var checking = new CancellationTokenSource();
        _checking = checking;
        Set(new UpdateState.Checking());
        Finding finding;
        try
        {
            finding = await Task.Run(() => FindAsync(channel, checking.Token), checking.Token).ConfigureAwait(true);
        }
        catch (OperationCanceledException) when (checking.IsCancellationRequested)
        {
            return;
        }
        catch (Exception exception)
        {
            // Whatever the network, the file or Windows throws, the check shows it; being offline is no bug to log.
            if (exception is not (HttpRequestException or TaskCanceledException))
            {
                CrashLog.Write(exception);
            }

            finding = new Finding(null, null, null, exception.Message);
        }
        finally
        {
            if (ReferenceEquals(_checking, checking))
            {
                _checking = null;
            }
        }

        if (generation != _generation)
        {
            return;
        }

        _offered = finding.File;
        Set(finding switch
        {
            { ProblemKey: { } key } => new UpdateState.Failed(Strings.Get(key), DateTimeOffset.Now),
            { Error: { } error } => new UpdateState.Failed(
                Strings.Format("UpdateCheckFailedReason", error), DateTimeOffset.Now),
            { Version: { } version } => new UpdateState.Available(version, DateTimeOffset.Now),
            _ => new UpdateState.Current(DateTimeOffset.Now),
        });
    }

    // ForceTargetAppShutdown ends the process through Restart Manager, which starts the new version (AppRestart); a
    // call that returns without that leaves the new version for the next start.
    public async Task InstallAsync()
    {
        if (State is not UpdateState.Available available || _offered is not { } file)
        {
            return;
        }

        ++_generation;
        Set(new UpdateState.Installing(available.Version, 0));
        try
        {
            var manager = new PackageManager();
            var progress = new Progress<DeploymentProgress>(step =>
            {
                if (State is UpdateState.Installing installing)
                {
                    Set(installing with { Percent = step.percentage });
                }
            });
            var options = AddPackageByAppInstallerOptions.ForceTargetAppShutdown;
            await manager
                .AddPackageByAppInstallerFileAsync(file, options, manager.GetDefaultPackageVolume())
                .AsTask(progress)
                .ConfigureAwait(true);
            Set(new UpdateState.ReadyToRestart(available.Version));
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
            Set(_checksAllowed
                ? new UpdateState.Failed(exception.Message, DateTimeOffset.Now)
                : new UpdateState.Managed());
        }
    }

    // Off the UI thread, so a problem comes back as its resource key and CheckAsync words it.
    private static async Task<Finding> FindAsync(UpdateChannel? channel, CancellationToken cancellationToken)
    {
        var package = InstalledPackage();
        var installedFrom = package.GetAppInstallerInfo()?.Uri;
        var file = UpdateFeeds.ToCheck(installedFrom, channel);
        var offer = UpdateOffer.Parse(await ReadAsync(file, cancellationToken).ConfigureAwait(false));
        var problem = offer switch
        {
            null => "UpdateFileUnreadable",
            _ when !offer.IsFor(package.Id.Name, package.Id.Publisher) => "UpdateFileOtherPackage",
            _ when !offer.IsSafeToInstallFrom(file) => "UpdateFileElsewhere",
            _ => null,
        };
        if (offer is null || problem is not null)
        {
            return new Finding(null, null, problem, null);
        }

        bool available;
        if (installedFrom is not null && file == installedFrom)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var result = await package.CheckUpdateAvailabilityAsync().AsTask(cancellationToken).ConfigureAwait(false);
            if (result.Availability is not (PackageUpdateAvailability.Available or PackageUpdateAvailability.Required
                or PackageUpdateAvailability.NoUpdates))
            {
                throw new IOException(result.ExtendedError?.Message ?? result.Availability.ToString());
            }

            available = result.Availability != PackageUpdateAvailability.NoUpdates;
        }
        else
        {
            available = offer.Version > PackageVersion();
        }

        return available
            ? new Finding(ReleaseVersions.Display(offer.Version), file, null, null)
            : new Finding(null, null, null, null);
    }

    private static async Task<string> ReadAsync(Uri file, CancellationToken cancellationToken) => file.IsFile
        ? await File.ReadAllTextAsync(file.LocalPath, cancellationToken).ConfigureAwait(false)
        : await Http.GetStringAsync(file, cancellationToken).ConfigureAwait(false);

    private sealed record Finding(string? Version, Uri? File, string? ProblemKey, string? Error);

    private void Set(UpdateState state)
    {
        if (state == State)
        {
            return;
        }

        State = state;
        Changed?.Invoke(this, EventArgs.Empty);
    }
}
