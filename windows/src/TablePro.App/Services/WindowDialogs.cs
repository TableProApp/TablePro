using System.Runtime.InteropServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace TablePro.App.Services;

// WinUI opens one ContentDialog per thread, even across windows, and throws on a second, so a second is declined.
internal static class WindowDialogs
{
    private static readonly Dictionary<XamlRoot, ContentDialog> OpenRoots = [];
    // Answered dialogs still playing their closing transition, and questions asked during one.
    private static int _closing;
    private static int _waiting;
    private static TaskCompletionSource? _changed;
    private static ContentDialog? _dismissed;

    // An answered dialog no longer counts as open, though it still plays its closing transition.
    public static bool IsOpen(XamlRoot? root) => root is not null && OpenRoots.ContainsKey(root);

    // For a window's Closed: WinUI drops the root's dialogs next, and a Hide after that ends the app (0xc0000005).
    public static void Dismiss(XamlRoot? root)
    {
        if (root is not null && OpenRoots.TryGetValue(root, out var dialog))
        {
            _dismissed = dialog;
            dialog.Hide();
            _dismissed = null;
        }
    }

    // A dialog nobody asked for just then waits for the window and any open dialog; a cancel while it waits gives None.
    public static async Task<ContentDialogResult> ShowWhenFreeAsync(
        ContentDialog dialog, FrameworkElement owner, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(dialog);
        ArgumentNullException.ThrowIfNull(owner);
        try
        {
            while (true)
            {
                cancellationToken.ThrowIfCancellationRequested();
                if (owner.XamlRoot is null || !owner.IsLoaded)
                {
                    await LoadedAsync(owner).WaitAsync(cancellationToken).ConfigureAwait(true);
                }
                else if (OpenRoots.Count > 0 || _closing > 0 || _waiting > 0)
                {
                    await ChangedAsync().WaitAsync(cancellationToken).ConfigureAwait(true);
                }
                else
                {
                    return await ShowNowAsync(dialog, owner).ConfigureAwait(true);
                }
            }
        }
        catch (OperationCanceledException)
        {
            return ContentDialogResult.None;
        }
    }

    public static bool IsFree => OpenRoots.Count == 0 && _closing == 0 && _waiting == 0;

    // Once no dialog is open, closing or waiting, as a question nobody asked for just then waits.
    public static async Task WhenFreeAsync()
    {
        while (!IsFree)
        {
            await ChangedAsync().ConfigureAwait(true);
        }
    }

    private static Task LoadedAsync(FrameworkElement owner)
    {
        var loaded = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        void OnLoaded(object sender, RoutedEventArgs args)
        {
            owner.Loaded -= OnLoaded;
            loaded.TrySetResult();
        }

        owner.Loaded += OnLoaded;
        return loaded.Task;
    }

    // A question asked during the last answer's closing transition, as a click right after Cancel, waits its turn.
    public static async Task<ContentDialogResult> ShowAsync(
        ContentDialog dialog, FrameworkElement owner, CancellationToken cancellationToken = default)
    {
        if (OpenRoots.Count == 0 && _closing > 0)
        {
            _waiting++;
            try
            {
                while (OpenRoots.Count > 0 || _closing > 0)
                {
                    await ChangedAsync().WaitAsync(cancellationToken).ConfigureAwait(true);
                }
            }
            catch (OperationCanceledException)
            {
                return ContentDialogResult.None;
            }
            finally
            {
                _waiting--;
                Changed();
            }
        }

        return cancellationToken.IsCancellationRequested
            ? ContentDialogResult.None
            : await ShowNowAsync(dialog, owner).ConfigureAwait(true);
    }

    private static async Task<ContentDialogResult> ShowNowAsync(ContentDialog dialog, FrameworkElement owner)
    {
        if (owner.XamlRoot is not { } root || OpenRoots.Count > 0)
        {
            return ContentDialogResult.None;
        }

        OpenRoots.Add(root, dialog);
        // A cancel changes nothing, so its caller goes on during the closing transition; an answer that acts waits.
        TaskCompletionSource<ContentDialogResult> cancelled = new(TaskCreationOptions.RunContinuationsAsynchronously);
        var shown = ShowUntilClosedAsync(dialog, owner, root, cancelled);
        return await (await Task.WhenAny(shown, cancelled.Task).ConfigureAwait(true)).ConfigureAwait(true);
    }

    private static async Task<ContentDialogResult> ShowUntilClosedAsync(
        ContentDialog dialog,
        FrameworkElement owner,
        XamlRoot root,
        TaskCompletionSource<ContentDialogResult> cancelled)
    {
        var answered = false;
        void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
        {
            // Runs after the dialog's own handler, which may refuse while its work runs; its window goes all the same.
            if (ReferenceEquals(_dismissed, dialog))
            {
                args.Cancel = false;
            }

            if (!args.Cancel && !answered)
            {
                answered = true;
                _closing++;
                OpenRoots.Remove(root);
                Changed();
                if (args.Result == ContentDialogResult.None)
                {
                    cancelled.TrySetResult(ContentDialogResult.None);
                }
            }
        }

        // Moving the owner, as a tab to another window, leaves its prompt behind.
        void OnUnloaded(object sender, RoutedEventArgs args) => dialog.Hide();
        dialog.Closing += OnClosing;
        owner.Unloaded += OnUnloaded;
        try
        {
            dialog.XamlRoot = root;
            return await dialog.ShowAsync();
        }
        catch (COMException)
        {
            // A dialog this class did not open holds the thread.
            return ContentDialogResult.None;
        }
        finally
        {
            dialog.Closing -= OnClosing;
            owner.Unloaded -= OnUnloaded;
            if (answered)
            {
                _closing--;
            }
            else
            {
                OpenRoots.Remove(root);
            }

            Changed();
        }
    }

    private static Task ChangedAsync() =>
        (_changed ??= new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously)).Task;

    private static void Changed()
    {
        if (_changed is { } changed)
        {
            _changed = null;
            changed.TrySetResult();
        }
    }
}
