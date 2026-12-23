using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App.Views;

// Truncate and Drop waiting for Save, as the Mac holds them until Save (docs/decisions/0040, 0059).
public sealed partial class PendingBar : UserControl
{
    public PendingBar() => InitializeComponent();

    internal event EventHandler? SaveRequested;

    internal event EventHandler? PreviewRequested;

    internal event EventHandler? DiscardRequested;

    // Keyspaces says the engine calls its databases that.
    internal void Show(PendingCatalogChanges pending, bool keyspaces)
    {
        if (pending.IsEmpty)
        {
            Bar.IsOpen = false;
            Bar.Visibility = Visibility.Collapsed;
            return;
        }

        var truncated = pending.Truncated.Select(target => target.Name).ToList();
        var dropped = pending.Dropped.Select(target => Named(target, keyspaces)).ToList();
        Bar.Title = Strings.Plural("PendingBarTitle", pending.Count, pending.Count);
        Bar.Message = Strings.Sentences(
            truncated.Count > 0 ? Strings.Format("PendingTruncateList", Strings.List(truncated)) : null,
            dropped.Count > 0 ? Strings.Format("PendingDropList", Strings.List(dropped)) : null);
        Bar.Visibility = Visibility.Visible;
        // Narrator reads an InfoBar when it opens, not when its text changes, so it opens again.
        Bar.IsOpen = false;
        Bar.IsOpen = true;
    }

    // A schema or database says so, since its name alone reads as a table's.
    private static string Named(PendingObject target, bool keyspaces) => target.Container switch
    {
        PendingContainer.Schema => Strings.Format("PendingSchemaName", target.Name),
        PendingContainer.Database => Strings.Format(keyspaces ? "PendingKeyspaceName" : "PendingDatabaseName", target.Name),
        _ => target.Name,
    };

    internal void AllowAnswers(bool allowed)
    {
        PendingSaveButton.IsEnabled = allowed;
        PendingDiscardButton.IsEnabled = allowed;
    }

    private void OnSave(object sender, RoutedEventArgs e) => SaveRequested?.Invoke(this, EventArgs.Empty);

    private void OnPreview(object sender, RoutedEventArgs e) => PreviewRequested?.Invoke(this, EventArgs.Empty);

    private void OnDiscard(object sender, RoutedEventArgs e) => DiscardRequested?.Invoke(this, EventArgs.Empty);
}
