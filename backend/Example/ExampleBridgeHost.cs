using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

using Bridge;
using Bridge.Codecs;

namespace Example;

public static class ExampleBridgeHost
{
    private static readonly object Gate = new();
    private static IBridgeCodec? _codec;
    private static nint _sendToHost;
    private static nint _context;
    private static BridgeRouter? _router;

    [UnmanagedCallersOnly(EntryPoint = "BridgeInitialize", CallConvs = [typeof(CallConvCdecl)])]
    public static unsafe int Initialize(int codecKind, nint sendToHost, nint context)
    {
        if (sendToHost == 0 || !Enum.IsDefined((BridgeCodecKind)codecKind))
        {
            return -1;
        }

        lock (Gate)
        {
            if (_router is not null)
            {
                return -1;
            }

            _sendToHost = sendToHost;
            _context = context;
            var codec = BridgeCodecFactory.Create((BridgeCodecKind)codecKind);
            _codec = codec;
            var router = new BridgeRouter();
            new ExampleModule(SendBytesAsync, codec).Register(router);
            _router = router;
        }

        return 0;
    }

    [UnmanagedCallersOnly(EntryPoint = "BridgeDispatch", CallConvs = [typeof(CallConvCdecl)])]
    public static unsafe int Dispatch(byte* payload, int payloadLength)
    {
        if (payload is null || payloadLength <= 0 || _router is null)
        {
            return -1;
        }

        var frame = new byte[payloadLength];
        new ReadOnlySpan<byte>(payload, payloadLength).CopyTo(frame);
        _ = Task.Run(() => DispatchFrameAsync(frame));
        return 0;
    }

    [UnmanagedCallersOnly(EntryPoint = "BridgeShutdown", CallConvs = [typeof(CallConvCdecl)])]
    public static int Shutdown()
    {
        lock (Gate)
        {
            _router = null;
            _codec = null;
            _sendToHost = 0;
            _context = 0;
        }

        return 0;
    }

    private static async Task DispatchFrameAsync(byte[] frame)
    {
        var router = _router;
        var codec = _codec;
        if (router is null || codec is null)
        {
            return;
        }

        try
        {
            await router.DispatchPayloadAsync(frame, codec, SendBytesAsync).ConfigureAwait(false);
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"Failed to dispatch bridge frame: {error}");
        }
    }

    private static unsafe ValueTask SendBytesAsync(ReadOnlyMemory<byte> payload, CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        lock (Gate)
        {
            if (_sendToHost == 0)
            {
                return ValueTask.FromException(new OperationCanceledException("The bridge host is shutting down."));
            }

            var sendToHost = (delegate* unmanaged[Cdecl]<nint, byte*, int, int>)_sendToHost;
            fixed (byte* bytes = payload.Span)
            {
                var status = sendToHost(_context, bytes, payload.Length);
                return status == 0
                    ? ValueTask.CompletedTask
                    : ValueTask.FromException(new IOException($"Tauri bridge callback failed with status {status}."));
            }
        }
    }
}
