using System.Collections.Concurrent;
using System.Text.Json;

using Bridge.Codecs;
using Bridge.Contracts;

namespace Bridge;

public sealed class BridgeRouter
{
    private readonly ConcurrentDictionary<string, RequestHandler> _requests = new(StringComparer.Ordinal);
    private readonly ConcurrentDictionary<string, StreamHandler> _streams = new(StringComparer.Ordinal);
    private readonly ConcurrentDictionary<string, NotificationHandler> _notifications = new(StringComparer.Ordinal);
    private readonly ConcurrentDictionary<string, CancellationTokenSource> _activeCalls = new(StringComparer.Ordinal);
    private readonly JsonSerializerOptions _jsonOptions = new(JsonSerializerDefaults.Web);

    public async ValueTask DispatchPayloadAsync(
        ReadOnlyMemory<byte> payload,
        IBridgeCodec codec,
        Func<ReadOnlyMemory<byte>, CancellationToken, ValueTask> sendAsync,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(codec);
        ArgumentNullException.ThrowIfNull(sendAsync);

        BridgeFrame frame;
        try
        {
            frame = codec.Decode(payload);
        }
        catch (Exception error) when (error is JsonException or InvalidDataException or MessagePack.MessagePackSerializationException)
        {
            var invalidFrame = ErrorFrame(null, "invalid_frame", "The bridge frame could not be decoded.");
            await sendAsync(codec.Encode(invalidFrame), cancellationToken).ConfigureAwait(false);
            return;
        }

        await DispatchAsync(
            frame,
            (response, token) => sendAsync(codec.Encode(response), token),
            cancellationToken).ConfigureAwait(false);
    }

    public void RegisterRequest(
        string method,
        Func<JsonElement, CancellationToken, ValueTask<JsonElement>> handler)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(method);
        ArgumentNullException.ThrowIfNull(handler);
        if (!_requests.TryAdd(method, new RequestHandler(handler)))
        {
            throw new InvalidOperationException($"A request handler is already registered for '{method}'.");
        }
    }

    public void RegisterStream(
        string method,
        Func<JsonElement, CancellationToken, IAsyncEnumerable<JsonElement>> handler)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(method);
        ArgumentNullException.ThrowIfNull(handler);
        if (!_streams.TryAdd(method, new StreamHandler(handler)))
        {
            throw new InvalidOperationException($"A stream handler is already registered for '{method}'.");
        }
    }

    public void RegisterNotification(
        string method,
        Func<JsonElement, CancellationToken, ValueTask> handler)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(method);
        ArgumentNullException.ThrowIfNull(handler);
        if (!_notifications.TryAdd(method, new NotificationHandler(handler)))
        {
            throw new InvalidOperationException($"A notification handler is already registered for '{method}'.");
        }
    }

    public async ValueTask DispatchAsync(
        BridgeFrame frame,
        Func<BridgeFrame, CancellationToken, ValueTask> sendAsync,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(frame);
        ArgumentNullException.ThrowIfNull(sendAsync);

        if (frame.Version != 0)
        {
            await SendErrorAsync(frame.Id, "invalid_frame", "Unsupported bridge frame version.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
            return;
        }

        switch (frame.Type)
        {
            case "request":
                await DispatchRequestAsync(frame, sendAsync, cancellationToken).ConfigureAwait(false);
                break;
            case "stream":
                await DispatchStreamAsync(frame, sendAsync, cancellationToken).ConfigureAwait(false);
                break;
            case "notification":
                await DispatchNotificationAsync(frame, cancellationToken).ConfigureAwait(false);
                break;
            case "cancel":
                Cancel(frame.Id);
                break;
            case "batch":
                await DispatchBatchAsync(frame, sendAsync, cancellationToken).ConfigureAwait(false);
                break;
            default:
                await SendErrorAsync(frame.Id, "invalid_frame", "Unknown bridge frame type.", sendAsync, cancellationToken)
                    .ConfigureAwait(false);
                break;
        }
    }

    public ValueTask PublishAsync(
        string method,
        JsonElement payload,
        Func<BridgeFrame, CancellationToken, ValueTask> sendAsync,
        CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(method);
        ArgumentNullException.ThrowIfNull(sendAsync);
        return sendAsync(new BridgeFrame
        {
            Type = "event",
            Method = method,
            Params = payload.Clone()
        }, cancellationToken);
    }

    private async ValueTask DispatchRequestAsync(
        BridgeFrame frame,
        Func<BridgeFrame, CancellationToken, ValueTask> sendAsync,
        CancellationToken cancellationToken)
    {
        if (string.IsNullOrWhiteSpace(frame.Id) || string.IsNullOrWhiteSpace(frame.Method))
        {
            await SendErrorAsync(frame.Id, "invalid_request", "Request id and method are required.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
            return;
        }

        if (!_requests.TryGetValue(frame.Method, out var route))
        {
            await SendErrorAsync(frame.Id, "method_not_found", "The requested method is not registered.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
            return;
        }

        using var callCancellation = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        if (!_activeCalls.TryAdd(frame.Id, callCancellation))
        {
            await SendErrorAsync(frame.Id, "duplicate_id", "The request id is already active.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
            return;
        }

        try
        {
            var result = await route.Handler(frame.Params ?? EmptyObject(), callCancellation.Token)
                .ConfigureAwait(false);
            await sendAsync(new BridgeFrame
            {
                Type = "response",
                Id = frame.Id,
                Result = result.Clone()
            }, cancellationToken).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (callCancellation.IsCancellationRequested)
        {
            await SendErrorAsync(frame.Id, "cancelled", "The request was cancelled.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
        }
        catch (Exception error)
        {
            await SendErrorAsync(frame.Id, "backend_error", error.Message, sendAsync, cancellationToken)
                .ConfigureAwait(false);
        }
        finally
        {
            _activeCalls.TryRemove(frame.Id, out _);
        }
    }

    private async ValueTask DispatchStreamAsync(
        BridgeFrame frame,
        Func<BridgeFrame, CancellationToken, ValueTask> sendAsync,
        CancellationToken cancellationToken)
    {
        if (string.IsNullOrWhiteSpace(frame.Id) || string.IsNullOrWhiteSpace(frame.Method))
        {
            await SendErrorAsync(frame.Id, "invalid_request", "Stream id and method are required.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
            return;
        }

        if (!_streams.TryGetValue(frame.Method, out var route))
        {
            await SendErrorAsync(frame.Id, "method_not_found", "The requested stream is not registered.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
            return;
        }

        using var callCancellation = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        if (!_activeCalls.TryAdd(frame.Id, callCancellation))
        {
            await SendErrorAsync(frame.Id, "duplicate_id", "The stream id is already active.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
            return;
        }

        try
        {
            var sequence = 0L;
            await foreach (var item in route.Handler(frame.Params ?? EmptyObject(), callCancellation.Token)
                .WithCancellation(callCancellation.Token)
                .ConfigureAwait(false))
            {
                await sendAsync(new BridgeFrame
                {
                    Type = "event",
                    Id = frame.Id,
                    Method = frame.Method,
                    Sequence = sequence++,
                    Params = item.Clone()
                }, callCancellation.Token).ConfigureAwait(false);
            }

            await sendAsync(new BridgeFrame { Type = "stream_end", Id = frame.Id }, cancellationToken)
                .ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (callCancellation.IsCancellationRequested)
        {
            await SendErrorAsync(frame.Id, "cancelled", "The stream was cancelled.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
        }
        catch (Exception error)
        {
            await SendErrorAsync(frame.Id, "backend_error", error.Message, sendAsync, cancellationToken)
                .ConfigureAwait(false);
        }
        finally
        {
            _activeCalls.TryRemove(frame.Id, out _);
        }
    }

    private async ValueTask DispatchNotificationAsync(BridgeFrame frame, CancellationToken cancellationToken)
    {
        if (string.IsNullOrWhiteSpace(frame.Method)
            || !_notifications.TryGetValue(frame.Method, out var route))
        {
            return;
        }

        await route.Handler(frame.Params ?? EmptyObject(), cancellationToken).ConfigureAwait(false);
    }

    private async ValueTask DispatchBatchAsync(
        BridgeFrame frame,
        Func<BridgeFrame, CancellationToken, ValueTask> sendAsync,
        CancellationToken cancellationToken)
    {
        if (frame.Params is not { ValueKind: JsonValueKind.Array } items)
        {
            await SendErrorAsync(frame.Id, "invalid_batch", "Batch params must be an array.", sendAsync, cancellationToken)
                .ConfigureAwait(false);
            return;
        }

        var responses = new List<BridgeFrame>();
        foreach (var item in items.EnumerateArray())
        {
            var request = item.Deserialize<BridgeFrame>(_jsonOptions);
            if (request is null || request.Type is not ("request" or "notification"))
            {
                responses.Add(ErrorFrame(null, "invalid_request", "Batch items must be requests or notifications."));
                continue;
            }

            var reply = await ProcessBatchItemAsync(request, cancellationToken).ConfigureAwait(false);
            if (reply is not null)
            {
                responses.Add(reply);
            }
        }

        var result = JsonSerializer.SerializeToElement(responses, _jsonOptions);
        await sendAsync(new BridgeFrame
        {
            Type = "batch_response",
            Id = frame.Id,
            Result = result
        }, cancellationToken).ConfigureAwait(false);
    }

    private async ValueTask<BridgeFrame?> ProcessBatchItemAsync(BridgeFrame frame, CancellationToken cancellationToken)
    {
        if (frame.Type == "notification")
        {
            await DispatchNotificationAsync(frame, cancellationToken).ConfigureAwait(false);
            return null;
        }
        if (string.IsNullOrWhiteSpace(frame.Id))
        {
            return ErrorFrame(null, "invalid_request", "Batch requests require an id.");
        }
        if (string.IsNullOrWhiteSpace(frame.Method) || !_requests.TryGetValue(frame.Method, out var route))
        {
            return ErrorFrame(frame.Id, "method_not_found", "The requested method is not registered.");
        }

        try
        {
            return new BridgeFrame
            {
                Type = "response",
                Id = frame.Id,
                Result = (await route.Handler(frame.Params ?? EmptyObject(), cancellationToken).ConfigureAwait(false)).Clone()
            };
        }
        catch (Exception error)
        {
            return ErrorFrame(frame.Id, "backend_error", error.Message);
        }
    }

    private void Cancel(string? id)
    {
        if (id is not null && _activeCalls.TryGetValue(id, out var cancellation))
        {
            cancellation.Cancel();
        }
    }

    private static JsonElement EmptyObject() => JsonSerializer.SerializeToElement(new { });

    private static BridgeFrame ErrorFrame(string? id, string code, string message) => new()
    {
        Type = "response",
        Id = id,
        Error = new BridgeError(code, message)
    };

    private static ValueTask SendErrorAsync(
        string? id,
        string code,
        string message,
        Func<BridgeFrame, CancellationToken, ValueTask> sendAsync,
        CancellationToken cancellationToken)
    {
        return sendAsync(ErrorFrame(id, code, message), cancellationToken);
    }

    private sealed record RequestHandler(Func<JsonElement, CancellationToken, ValueTask<JsonElement>> Handler);

    private sealed record StreamHandler(
        Func<JsonElement, CancellationToken, IAsyncEnumerable<JsonElement>> Handler);

    private sealed record NotificationHandler(Func<JsonElement, CancellationToken, ValueTask> Handler);
}
