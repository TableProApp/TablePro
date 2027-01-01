using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;

namespace TablePro.App;

// File > Vault, there only while a team offers vaults.
public sealed partial class MainWindow
{
    private void OnVaultsChanged(object? sender, EventArgs e) => ShowVaults();

    // Built again when the vaults change, in each window's own menu bar, as Open recent is.
    private void ShowVaults()
    {
        var vaults = _workbench.TeamVaults;
        var rows = VaultMenu.Rows(vaults);
        MenuVault.Visibility = vaults.Offered.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        MenuVault.Items.Clear();
        var add = new MenuFlyoutItem { Text = Strings.Get("MenuNewVault"), IsEnabled = vaults.TeamsToMakeIn.Count > 0 };
        add.Click += async (_, _) => await NewVaultDialog.ShowAsync(Root, _workbench, this);
        MenuVault.Items.Add(add);
        if (rows.Count > 0)
        {
            MenuVault.Items.Add(new MenuFlyoutSeparator());
        }

        foreach (var row in rows)
        {
            var item = new MenuFlyoutItem { Text = Strings.Format("MenuVaultSettings", row.Title) };
            item.Click += (_, _) => ShowVault(row.Team, row.Vault);
            MenuVault.Items.Add(item);
        }
    }
}
