using System.Globalization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The list in the tree's place: what a filter matches, or a folder too long for the tree.
public sealed partial class ObjectSidebar
{
    // Each keystroke scans the catalog on the thread pool and stops the scan it replaces.
    private async void OnFilterChanged(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs args) =>
        await FilterAsync(sender.Text).ConfigureAwait(true);

    private async Task FilterAsync(string text)
    {
        var generation = ++_filterGeneration;
        _filtering?.Cancel();
        _filtering = null;
        if (string.IsNullOrWhiteSpace(text))
        {
            ShowTree();
            return;
        }

        if (_session is not { } session)
        {
            return;
        }

        using var filtering = new CancellationTokenSource();
        _filtering = filtering;
        try
        {
            // A refresh during the read drops the catalog, so the one it reads next is the one to scan.
            Task<ObjectCatalog> reading;
            ObjectCatalog catalog;
            do
            {
                reading = _everyObject ??= ReadCatalogAsync(session);
                using var read = reading.IsCompleted ? null : _reads.Begin();
                catalog = await reading.ConfigureAwait(true);
                if (filtering.IsCancellationRequested || !ReferenceEquals(_session, session))
                {
                    return;
                }
            }
            while (!ReferenceEquals(reading, _everyObject));

            // Typing on while the catalog loads leaves only the newest text to show.
            if (generation != _filterGeneration)
            {
                return;
            }

            var showSchema = !SingleSchema;
            var token = filtering.Token;
            var nodes = await Task.Run(
                    () => catalog.Filter(text, token).Select(entry => EntryNode(entry, showSchema)).ToList(),
                    token)
                .ConfigureAwait(true);
            if (generation != _filterGeneration || token.IsCancellationRequested)
            {
                return;
            }

            _reads.Succeed(ObjectReadKind.Filter);
            ShowList(nodes, Strings.Format("FilterMatches", nodes.Count));
        }
        catch (OperationCanceledException) when (filtering.IsCancellationRequested)
        {
            // A newer keystroke took over the list.
        }
        catch (TableProException exception)
        {
            if (_everyObject is { IsFaulted: true })
            {
                _everyObject = null;
            }

            // Every keystroke waits on one read, so only the newest says it failed.
            if (generation != _filterGeneration || !Holds(session))
            {
                return;
            }

            _reads.Fail(new ObjectReadFailure(
                ObjectReadKind.Filter, null, Strings.Error(exception.Error), () => FilterAsync(ObjectFilter.Text)));
        }
        finally
        {
            if (ReferenceEquals(_filtering, filtering))
            {
                _filtering = null;
            }
        }
    }

    // One read for every keystroke that comes while it runs.
    private async Task<ObjectCatalog> ReadCatalogAsync(DatabaseSession session)
    {
        var scope = SingleSchema ? ObjectScope.DefaultSchema : ObjectScope.AllSchemas;
        var objects = _staleCatalog
            ? await session.RefreshObjectsAsync(scope).ConfigureAwait(true)
            : await session.GetObjectsAsync(scope).ConfigureAwait(true);
        var culture = CultureInfo.CurrentCulture;
        return await Task.Run(() => new ObjectCatalog(objects, culture)).ConfigureAwait(true);
    }

    private void ForgetCatalog() => _everyObject = null;

    private void OnBackToTree(object sender, RoutedEventArgs e)
    {
        ObjectFilter.Text = string.Empty;
        ShowTree();
        ObjectTree.Focus(FocusState.Keyboard);
    }

    private void ShowTree()
    {
        ObjectList.ItemsSource = null;
        ObjectList.Visibility = Visibility.Collapsed;
        ListHeader.Visibility = Visibility.Collapsed;
        NoMatchesText.Visibility = Visibility.Collapsed;
        ObjectTree.Visibility = Visibility.Visible;
        _reads.Succeed(ObjectReadKind.Filter);
        ShowEmpty();
    }

    private void ShowList(List<ObjectNode> nodes, string header)
    {
        foreach (var node in nodes)
        {
            MarkPending(node);
        }

        ObjectTree.Visibility = Visibility.Collapsed;
        ObjectList.ItemsSource = nodes;
        ObjectList.Visibility = nodes.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        SelectFollowedInList();
        NoMatchesText.Text = Strings.Get("NoMatches");
        NoMatchesText.Visibility = nodes.Count > 0 ? Visibility.Collapsed : Visibility.Visible;
        ListHeaderText.Text = header;
        ListHeader.Visibility = Visibility.Visible;
        ShowEmpty();
    }

    // The tree lists each database as a schema, so the pick opens that schema's row and brings it into view.
    internal void RevealSchema(string name)
    {
        if (ObjectFilter.Text.Length > 0)
        {
            ObjectFilter.Text = string.Empty;
        }

        ShowTree();
        var node = Objects.FirstOrDefault(each => each.Kind == ObjectNodeKind.Schema && each.Schema == name);
        if (node is null)
        {
            return;
        }

        _followed = null;
        ObjectTree.SelectedItem = node;
        ShowPath(PathOf(node));
        if (ObjectTree.ContainerFromItem(node) is TreeViewItem row)
        {
            row.IsExpanded = true;
            row.StartBringIntoView();
        }
    }
}
