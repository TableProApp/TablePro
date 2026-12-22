using Microsoft.UI.Dispatching;
using TablePro.Graphics;

namespace TablePro.Editor.Tests;

// The app's queue shuts down as these do, on its own thread once its loop ends, and runs what it still holds after
// XAML has let go of its elements; the UI work among it would fault in Microsoft.UI.Xaml.dll there.
public sealed class UiDispatchTests
{
    [Fact]
    public void UiWorkQueuedOnItsQueuesThreadIsDroppedOnceTheQueueShutsDown() =>
        Assert.Equal(["other"], ShutDownHolding(watch: false, (queue, work) =>
            queue.TryEnqueueUi(DispatcherQueuePriority.Low, work)));

    // As a core thread queues a terminal's drain before the UI thread queued any UI work.
    [Fact]
    public void UiWorkQueuedFromAnotherThreadIsDroppedOnceAWatchedQueueShutsDown() =>
        Assert.Equal(["other"], ShutDownHolding(watch: true, (queue, work) =>
            WithoutPumping(Task.Run(() => queue.TryEnqueueUi(DispatcherQueuePriority.Low, work)))));

    [Fact]
    public async Task UiWorkQueuedFromAnotherThreadRunsWhileItsQueueIsOpen()
    {
        var controller = DispatcherQueueController.CreateOnDedicatedThread();
        var ran = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);

        Assert.True(controller.DispatcherQueue.TryEnqueueUi(() => ran.SetResult()));
        await ran.Task.WaitAsync(TimeSpan.FromSeconds(30), TestContext.Current.CancellationToken);
        await controller.ShutdownQueueAsync();
    }

    // A blocking wait on an STA thread pumps its messages, which runs the queue's loop and with it the work queued from
    // the other thread, before the shutdown starts. Thread.Sleep does not pump.
    private static bool WithoutPumping(Task<bool> task)
    {
        Assert.True(SpinWait.SpinUntil(() => task.IsCompleted, TimeSpan.FromSeconds(30)), "the work was not queued");
        return task.GetAwaiter().GetResult();
    }

    // The queue's loop never runs, so both items are still queued when the shutdown starts.
    private static List<string> ShutDownHolding(bool watch, Func<DispatcherQueue, DispatcherQueueHandler, bool> queueUi)
    {
        var ran = new List<string>();
        var queued = false;
        Exception? failure = null;
        var thread = new Thread(() =>
        {
            try
            {
                var controller = DispatcherQueueController.CreateOnCurrentThread();
                var queue = controller.DispatcherQueue;
                if (watch)
                {
                    queue.WatchShutdown();
                }

                queued = queueUi(queue, () => ran.Add("ui"))
                    && queue.TryEnqueue(DispatcherQueuePriority.Low, () => ran.Add("other"));
                controller.ShutdownQueue();
            }
            catch (Exception exception)
            {
                failure = exception;
            }
        })
        {
            IsBackground = true,
        };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();

        Assert.True(thread.Join(TimeSpan.FromSeconds(30)), "the queue did not shut down");
        Assert.Null(failure);
        Assert.True(queued);
        return ran;
    }
}
