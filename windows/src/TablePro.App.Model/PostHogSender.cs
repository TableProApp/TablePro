using System.Globalization;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json.Nodes;
using System.Threading.Channels;

namespace TablePro.App.Model;

// Sends each event as it comes, one at a time and once: one that fails is lost. Enqueue and SetOpen are for one thread.
internal sealed class PostHogSender
{
    private static readonly TimeSpan RequestLimit = TimeSpan.FromSeconds(5);

    private readonly string _key;
    private readonly Uri _endpoint;
    private readonly HttpMessageHandler? _handler;
    private readonly Channel<Pending> _queue = Channel.CreateUnbounded<Pending>(
        new UnboundedChannelOptions { SingleReader = true });

    private Task? _sending;
    // Moved each time sharing turns on, so an event queued before it went off stays unsent once it is on again.
    private long _lastTurn;
    // 0 while sharing is off; the loop checks each event against it as the event goes out.
    private long _turn;

    public PostHogSender(string key, Uri host, HttpMessageHandler? handler)
    {
        _key = key;
        _endpoint = new Uri(host, "/i/v0/e/");
        _handler = handler;
    }

    public void SetOpen(bool open) => Interlocked.Exchange(ref _turn, open ? ++_lastTurn : 0);

    public void Enqueue(string name, string distinctId, JsonObject properties, DateTimeOffset at)
    {
        var body = new JsonObject
        {
            ["api_key"] = _key,
            ["uuid"] = Guid.NewGuid().ToString("D"),
            ["event"] = name,
            ["distinct_id"] = distinctId,
            ["timestamp"] = at.UtcDateTime.ToString("O", CultureInfo.InvariantCulture),
            ["properties"] = properties,
        };
        if (_queue.Writer.TryWrite(new Pending(Interlocked.Read(ref _turn), body.ToJsonString())))
        {
            _sending ??= Task.Run(SendAllAsync);
        }
    }

    // What is still queued or on its way gets the limit, then the process ends it.
    public async ValueTask CloseAsync(TimeSpan limit)
    {
        _queue.Writer.TryComplete();
        if (_sending is not { } sending)
        {
            return;
        }

        try
        {
            await sending.WaitAsync(limit).ConfigureAwait(false);
        }
        catch (TimeoutException)
        {
            // Usage data never holds a quit longer.
        }
    }

    private async Task SendAllAsync()
    {
        using var client = _handler is null ? new HttpClient() : new HttpClient(_handler, disposeHandler: false);
        client.Timeout = RequestLimit;
        await foreach (var pending in _queue.Reader.ReadAllAsync().ConfigureAwait(false))
        {
            if (pending.Turn == 0 || pending.Turn != Interlocked.Read(ref _turn))
            {
                continue;
            }

            try
            {
                using var content = new StringContent(
                    pending.Body, Encoding.UTF8, new MediaTypeHeaderValue("application/json"));
                using var response = await client.PostAsync(_endpoint, content).ConfigureAwait(false);
            }
            catch (Exception exception) when (exception is HttpRequestException or OperationCanceledException)
            {
                // Offline, blocked or too slow: the event is lost, and nothing is told.
            }
        }
    }

    private readonly record struct Pending(long Turn, string Body);
}
