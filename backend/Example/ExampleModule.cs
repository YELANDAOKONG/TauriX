using System.Text.Json;

using Bridge;
using Bridge.Codecs;
using Bridge.Contracts;
using Bridge.Modules;

namespace Example;

public sealed class ExampleModule : IBridgeModule
{
    private readonly Func<ReadOnlyMemory<byte>, CancellationToken, ValueTask> _sendAsync;
    private readonly IBridgeCodec _codec;
    private int _counter;

    public ExampleModule(
        Func<ReadOnlyMemory<byte>, CancellationToken, ValueTask> sendAsync,
        IBridgeCodec codec)
    {
        ArgumentNullException.ThrowIfNull(sendAsync);
        ArgumentNullException.ThrowIfNull(codec);
        _sendAsync = sendAsync;
        _codec = codec;
    }

    public void Register(BridgeRouter router)
    {
        router.RegisterRequest("example.message", (parameters, _) =>
        {
            var message = parameters.TryGetProperty("msg", out var value)
                ? value.GetString()
                : null;
            return ValueTask.FromResult(JsonSerializer.SerializeToElement(new
            {
                message = Example.Message(message)
            }));
        });

        router.RegisterStream("example.progress", StreamProgressAsync);
        router.RegisterNotification("example.counter.increment", async (_, cancellationToken) =>
        {
            var counter = Interlocked.Increment(ref _counter);
            var payload = JsonSerializer.SerializeToElement(new { value = counter });
            await router.PublishAsync("example.counter.changed", payload, SendFrameAsync, cancellationToken)
                .ConfigureAwait(false);
        });
    }

    private ValueTask SendFrameAsync(BridgeFrame frame, CancellationToken cancellationToken)
    {
        return _sendAsync(_codec.Encode(frame), cancellationToken);
    }

    private static async IAsyncEnumerable<JsonElement> StreamProgressAsync(
        JsonElement parameters,
        [System.Runtime.CompilerServices.EnumeratorCancellation] CancellationToken cancellationToken)
    {
        var steps = parameters.TryGetProperty("steps", out var value) && value.TryGetInt32(out var count)
            ? Math.Clamp(count, 1, 100)
            : 5;

        for (var step = 1; step <= steps; step++)
        {
            await Task.Delay(TimeSpan.FromMilliseconds(25), cancellationToken).ConfigureAwait(false);
            yield return JsonSerializer.SerializeToElement(new
            {
                completed = step,
                total = steps
            });
        }
    }
}
