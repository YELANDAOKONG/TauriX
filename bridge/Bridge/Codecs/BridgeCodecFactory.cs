namespace Bridge.Codecs;

public static class BridgeCodecFactory
{
    public static IBridgeCodec Create(BridgeCodecKind kind) => kind switch
    {
        BridgeCodecKind.Json => new JsonBridgeCodec(),
        BridgeCodecKind.MessagePack => new MessagePackBridgeCodec(),
        _ => throw new ArgumentOutOfRangeException(nameof(kind), kind, "Unsupported bridge codec.")
    };
}
