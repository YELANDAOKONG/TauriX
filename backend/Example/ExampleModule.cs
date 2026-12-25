using System.Text.Json;

using Bridge;
using Bridge.Modules;

namespace Example;

public sealed class ExampleModule : IBridgeModule
{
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
