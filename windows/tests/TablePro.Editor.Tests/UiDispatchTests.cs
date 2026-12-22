using Microsoft.UI.Dispatching;
using TablePro.Graphics;

namespace TablePro.Editor.Tests;

// The app's queue shuts down as this one does, on its own thread once its loop ends, and runs what it still holds after
// XAML has let go of its elements; the UI work among it would fault in Microsoft.UI.Xaml.dll there.
public sealed class UiDispatchTests
{
    [Fact]
    public void UiWorkStillQueuedWhenItsQueueShutsDownNeverRuns()
    {
        var ran = new List<string>();
        var queuedBefore = false;
        var queuedAfter = true;
        Exception? failure = null;
        var thread = new Thread(() =>
        {
            try
            {
                var controller = DispatcherQueueController.CreateOnCurrentThread();
                var queue = controller.DispatcherQueue;
                queuedBefore = queue.TryEnqueueUi(DispatcherQueuePriority.Low, () => ran.Add("ui"))
                    && queue.TryEnqueue(DispatcherQueuePriority.Low, () => ran.Add("other"));
                controller.ShutdownQueue();
                queuedAfter = queue.TryEnqueueUi(() => ran.Add("late"));
            }
            catch (Exception exception)
            {
                failure = exception;
            }
        });
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();

        Assert.True(thread.Join(TimeSpan.FromSeconds(30)), "the queue did not shut down");
        Assert.Null(failure);
        Assert.True(queuedBefore);
        Assert.False(queuedAfter);
        Assert.Equal(["other"], ran);
    }
}
