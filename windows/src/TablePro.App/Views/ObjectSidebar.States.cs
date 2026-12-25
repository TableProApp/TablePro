using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App.Views;

// What the pane says besides its rows: a read under way, one that failed, and a database with nothing in it.
public sealed partial class ObjectSidebar
{
    private ObjectReadFailure? _shownFailure;

    private void ShowReads()
    {
        ReadProgress.IsIndeterminate = _reads.IsReading;
        ReadProgress.Visibility = _reads.IsReading ? Visibility.Visible : Visibility.Collapsed;
        ShowFailure();
        ShowEmpty();
    }

    private void ShowFailure()
    {
        var failure = _reads.Failure;
        if (ReferenceEquals(failure, _shownFailure))
        {
            return;
        }

        _shownFailure = failure;
        var focused = ObjectsTryAgainButton.FocusState != FocusState.Unfocused;
        // Closed first, so the same message is announced again when another try fails.
        ReadErrorBar.IsOpen = false;
        // A closed InfoBar keeps its margin, so it is collapsed too.
        ReadErrorBar.Visibility = failure is null ? Visibility.Collapsed : Visibility.Visible;
        if (failure is null)
        {
            return;
        }

        ReadErrorBar.Title = failure.Kind switch
        {
            ObjectReadKind.Databases => Strings.Get("DatabasesReadFailed"),
            ObjectReadKind.Schema => Strings.Format("SchemaReadFailed", failure.Schema),
            _ => Strings.Get("ObjectsReadFailed"),
        };
        ReadErrorBar.Message = failure.Message;
        // Closed over no rows, it would leave a blank pane that says nothing.
        ReadErrorBar.IsClosable = failure.Kind != ObjectReadKind.Tree || Objects.Count > 0;
        ReadErrorBar.IsOpen = true;
        if (focused)
        {
            ObjectsTryAgainButton.Focus(FocusState.Programmatic);
        }
    }

    // New table shows where the engine makes one, and waits while the workspace is busy.
    internal void ShowEmpty()
    {
        var shows = _reads.IsEmpty && ListHeader.Visibility == Visibility.Collapsed;
        EmptyPanel.Visibility = shows ? Visibility.Visible : Visibility.Collapsed;
        if (shows)
        {
            ObjectsNewTableButton.Visibility = _session is { IsReadOnly: false, CatalogAbilities.CreateTable: true }
                ? Visibility.Visible
                : Visibility.Collapsed;
            ObjectsNewTableButton.IsEnabled = _commands.Abilities.CreateTable;
        }
    }

    private async void OnTryAgain(object sender, RoutedEventArgs e)
    {
        if (_reads.Failure is { } failure)
        {
            await failure.Retry().ConfigureAwait(true);
        }
    }

    private void OnReadErrorBarClosed(InfoBar sender, InfoBarClosedEventArgs args)
    {
        if (args.Reason == InfoBarCloseReason.CloseButton)
        {
            _reads.Dismiss();
        }
    }

    private void OnNewTable(object sender, RoutedEventArgs e) => _commands.NewTable(_onlySchema);
}
