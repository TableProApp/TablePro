using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Services;

namespace TablePro.App.Views;

// What stands in for the workspace while its connection opens, and once it could not.
public sealed partial class ConnectionStatusView : UserControl
{
    private string _failureDetails = string.Empty;

    public ConnectionStatusView() => InitializeComponent();

    internal event EventHandler? CancelRequested;

    internal event EventHandler? RetryRequested;

    internal event EventHandler? EditRequested;

    internal void Rename(string title)
    {
        if (ConnectingPanel.Visibility == Visibility.Visible)
        {
            ConnectingText.Text = Strings.Format("ConnectingTo", title);
        }
        else if (FailedPanel.Visibility == Visibility.Visible)
        {
            FailureBar.Title = Strings.Format("ConnectFailedTitle", title);
        }
    }

    internal void ShowConnecting(string title)
    {
        FailedPanel.Visibility = Visibility.Collapsed;
        FailureBar.IsOpen = false;
        ConnectingPanel.Visibility = Visibility.Visible;
        ConnectingRing.IsActive = true;
        ConnectingText.Text = Strings.Format("ConnectingTo", title);
        CancelConnectButton.Focus(FocusState.Programmatic);
    }

    internal void ShowFailed(string title, string message, string details, bool canEdit)
    {
        _failureDetails = details;
        ConnectingRing.IsActive = false;
        ConnectingPanel.Visibility = Visibility.Collapsed;
        FailedPanel.Visibility = Visibility.Visible;
        EditConnectionButton.Visibility = canEdit ? Visibility.Visible : Visibility.Collapsed;
        FailureBar.Title = Strings.Format("ConnectFailedTitle", title);
        FailureBar.Message = message;
        // Narrator reads an InfoBar when it opens, not when its text changes, so it opens again.
        FailureBar.IsOpen = false;
        FailureBar.IsOpen = true;
        RetryButton.Focus(FocusState.Programmatic);
    }

    internal void Hide()
    {
        ConnectingRing.IsActive = false;
        ConnectingPanel.Visibility = Visibility.Collapsed;
        FailedPanel.Visibility = Visibility.Collapsed;
    }

    private void OnCancel(object sender, RoutedEventArgs e) => CancelRequested?.Invoke(this, EventArgs.Empty);

    private void OnRetry(object sender, RoutedEventArgs e) => RetryRequested?.Invoke(this, EventArgs.Empty);

    private void OnEdit(object sender, RoutedEventArgs e) => EditRequested?.Invoke(this, EventArgs.Empty);

    private void OnCopyDetails(object sender, RoutedEventArgs e) =>
        AppClipboard.Copy(_failureDetails, (FrameworkElement)sender);
}
