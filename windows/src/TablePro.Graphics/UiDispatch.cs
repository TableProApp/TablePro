using Microsoft.UI.Dispatching;

namespace TablePro.Graphics;

// A shutting-down queue still runs what it holds after XAML has cut its elements from their native objects, and a call
// on such an element faults inside Microsoft.UI.Xaml.dll, so UI work queued here is dropped once the shutdown starts.
public static class UiDispatch
{
    // Per thread, since a queue runs its work and raises ShutdownStarting on its own thread alone.
    [ThreadStatic]
    private static bool s_watched;

    [ThreadStatic]
    private static bool s_shuttingDown;

    public static bool TryEnqueueUi(this DispatcherQueue queue, DispatcherQueueHandler work) =>
        queue.Enqueue(DispatcherQueuePriority.Normal, work, null);

    public static bool TryEnqueueUi(
        this DispatcherQueue queue, DispatcherQueuePriority priority, DispatcherQueueHandler work) =>
        queue.Enqueue(priority, work, null);

    // Where a caller waits on what the work answers, dropped runs in its place, so the caller still gets an answer.
    public static bool TryEnqueueUi(
        this DispatcherQueue queue, DispatcherQueueHandler work, DispatcherQueueHandler dropped)
    {
        ArgumentNullException.ThrowIfNull(dropped);
        return queue.Enqueue(DispatcherQueuePriority.Normal, work, dropped);
    }

    private static bool Enqueue(
        this DispatcherQueue queue, DispatcherQueuePriority priority, DispatcherQueueHandler work,
        DispatcherQueueHandler? dropped)
    {
        ArgumentNullException.ThrowIfNull(queue);
        ArgumentNullException.ThrowIfNull(work);
        if (queue.HasThreadAccess)
        {
            queue.WatchShutdown();
            if (s_shuttingDown)
            {
                return false;
            }
        }

        return queue.TryEnqueue(priority, () =>
        {
            queue.WatchShutdown();
            if (!s_shuttingDown)
            {
                work();
            }
            else
            {
                dropped?.Invoke();
            }
        });
    }

    // On the queue's thread, as it starts: work queued from another thread before any queued here still sees the
    // shutdown. ShutdownStarting comes before FrameworkShutdownStarting, where XAML lets go of its elements.
    public static void WatchShutdown(this DispatcherQueue queue)
    {
        ArgumentNullException.ThrowIfNull(queue);
        if (!queue.HasThreadAccess)
        {
            throw new InvalidOperationException("A queue is watched from its own thread.");
        }

        if (!s_watched)
        {
            s_watched = true;
            queue.ShutdownStarting += (_, _) => s_shuttingDown = true;
        }
    }
}
