using System.Runtime.CompilerServices;
using Microsoft.UI.Dispatching;

namespace TablePro.Graphics;

// A shutting-down queue still runs what it holds after XAML has cut its elements from their native objects, and a call
// on such an element faults inside Microsoft.UI.Xaml.dll, so UI work queued here is dropped once the shutdown starts.
public static class UiDispatch
{
    private static readonly ConditionalWeakTable<DispatcherQueue, Gate> s_gates = new();

    public static bool TryEnqueueUi(this DispatcherQueue queue, DispatcherQueueHandler work) =>
        queue.TryEnqueueUi(DispatcherQueuePriority.Normal, work);

    public static bool TryEnqueueUi(this DispatcherQueue queue, DispatcherQueuePriority priority, DispatcherQueueHandler work)
    {
        ArgumentNullException.ThrowIfNull(queue);
        ArgumentNullException.ThrowIfNull(work);
        var gate = s_gates.GetValue(queue, Watch);
        return !gate.IsShut && queue.TryEnqueue(priority, () =>
        {
            if (!gate.IsShut)
            {
                work();
            }
        });
    }

    // ShutdownStarting is raised on the queue's thread before FrameworkShutdownStarting, where XAML lets go of its elements.
    private static Gate Watch(DispatcherQueue queue)
    {
        var gate = new Gate();
        queue.ShutdownStarting += (_, _) => gate.Shut();
        return gate;
    }

    // Read on any thread that queues work, and written on the queue's own.
    private sealed class Gate
    {
        private volatile bool _shut;

        public bool IsShut => _shut;

        public void Shut() => _shut = true;
    }
}
