using Microsoft.UI.Xaml;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The server the account signs in to, the choice of another while signed out, and a company server's license
// (docs/decisions/0036-signing-in-to-a-company-server.md).
public sealed partial class SettingsView
{
    private void ShowAccountServer(AccountServerPanel server)
    {
        CompanyServerCard.Visibility = server.OffersCompanyServer ? Visibility.Visible : Visibility.Collapsed;
        UseCompanyServerButton.IsEnabled = !_accountBusy;
        AccountServerCard.Visibility = server.ShowsServer ? Visibility.Visible : Visibility.Collapsed;
        AccountServerCard.Description = server switch
        {
            { IsManaged: true, Host: { } host } => Strings.Format("AccountServerManaged", host),
            { Host: { } host } => host,
            _ => string.Empty,
        };
        UseTableProServerButton.Visibility = server.OffersTableProServer ? Visibility.Visible : Visibility.Collapsed;
        UseTableProServerButton.IsEnabled = !_accountBusy;
        ShowServerLicense(server.License);
    }

    private void ShowServerLicense(ServerLicense? license)
    {
        if (license is null)
        {
            ServerLicenseCard.Visibility = Visibility.Collapsed;
            return;
        }

        ServerLicenseCard.Header = license.LicenseType == "trial"
            ? Strings.Get("ServerLicenseTrial")
            : Strings.Get("ServerLicense");
        ServerLicenseCard.Description = Strings.Plural("ServerLicenseSeats", license.Seats, license.Seats);
        ServerLicenseStatus.Text = ServerLicenseText(license);
        ServerLicenseCard.Visibility = Visibility.Visible;
    }

    private static string ServerLicenseText(ServerLicense license)
    {
        if (license.ExpiresAt is not { } expires)
        {
            return Strings.Get("ServerLicenseNoEndDate");
        }

        var date = expires.LocalDateTime;
        return license.State switch
        {
            ServerLicenseState.Active => Strings.Format("ServerLicenseValidUntil", date),
            ServerLicenseState.Grace when license.GraceEndsAt is { } grace =>
                Strings.Format("ServerLicenseGrace", date, grace.LocalDateTime),
            ServerLicenseState.Grace => Strings.Format("ServerLicenseExpired", date),
            _ => Strings.Format("ServerLicenseLapsed", date),
        };
    }

    // The core checks the address and runs its discovery in the dialog; the browser sign-in follows once it took it.
    private async void OnUseCompanyServer(object sender, RoutedEventArgs e)
    {
        if (_accountBusy)
        {
            return;
        }

        _accountError = null;
        if (await CompanyServerDialog.ShowAsync(this, _workbench))
        {
            await StartSignInAsync();
        }
        else
        {
            ShowAccount();
        }
    }

    private async void OnUseTableProServer(object sender, RoutedEventArgs e) =>
        await RunAccountAsync(account => account.ChooseServerAsync(AccountSetup.ProductionApi));
}
