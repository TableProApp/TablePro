using System.Runtime.InteropServices;
using TablePro.App.Model;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Services;

// The TablePro account's settings (docs/decisions/0008-tablepro-account.md). A release build signs in to tablepro.app or
// the company server the person or the organization picked, which the core keeps (docs/decisions/0036).
internal static class AccountSetup
{
    public static readonly Uri ProductionPortal = new("https://account.tablepro.app");

    // Named rather than null when the person leaves a company server: null would take the organization's server.
    public static readonly Uri ProductionApi = new("https://api.tablepro.app");

    public static AccountConfiguration Configuration(string folder)
    {
        var configuration = new AccountConfiguration(
            Environment.MachineName,
            AppStorage.Version,
            RuntimeInformation.OSDescription,
            Path.Combine(folder, "account.json"),
            Strings.Get("AccountCallbackFinished"),
            Strings.Get("AccountCallbackUnknown"));
#if DEBUG
        // A development build may sign in to a local tablepro-cloud, or check a company server's license with its keys.
        if (Development() is { } stack)
        {
            return configuration with
            {
                AccountUrl = stack.AccountUrl,
                ApiUrl = stack.ApiBase,
                EntitlementKeys = stack.EntitlementKeys,
                LicenseKeys = stack.LicenseKeys,
            };
        }
#endif
        return configuration;
    }

    public static Uri Portal()
    {
#if DEBUG
        if (Development() is { AccountUrl: { } account } && Uri.TryCreate(account, UriKind.Absolute, out var local))
        {
            return local;
        }
#endif
        return ProductionPortal;
    }

    public static Uri SharedLinksPage(Uri portal) => new(portal, "shared-links");

    // Where a signed-in Free account upgrades, as the macOS and Linux apps send it: the checkout knows the account.
    public static Uri BillingPage(Uri portal) => new(portal, "billing");

#if DEBUG
    private static AccountDevelopmentSetup? Development() => AccountDevelopmentSetup.Read(Environment.GetEnvironmentVariable);
#endif
}

// The core asks on a thread of its own; Launcher runs on the UI thread, where the window it opens over lives.
internal sealed class SystemBrowser(Microsoft.UI.Dispatching.DispatcherQueue queue) : IAccountBrowser
{
    public Task<bool> OpenAsync(Uri url)
    {
        var opened = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        var queued = queue.TryEnqueue(async () =>
        {
            try
            {
                opened.TrySetResult(await Launcher.LaunchUriAsync(url));
            }
            catch (Exception exception)
            {
                opened.TrySetException(exception);
            }
        });
        if (!queued)
        {
            opened.TrySetResult(false);
        }

        return opened.Task;
    }
}
