using System.Text.Json;

using Bridge.Contracts;

namespace Bridge.Codecs;

public sealed class JsonBridgeCodec : IBridgeCodec
{
    private static readonly JsonSerializerOptions SerializerOptions = new(JsonSerializerDefaults.Web);

    public BridgeCodecKind Kind => BridgeCodecKind.Json;

    public byte[] Encode(BridgeFrame frame) => JsonSerializer.SerializeToUtf8Bytes(frame, SerializerOptions);

    public BridgeFrame Decode(ReadOnlyMemory<byte> payload)
    {
        return JsonSerializer.Deserialize<BridgeFrame>(payload.Span, SerializerOptions)
            ?? throw new InvalidDataException("Bridge frame payload was empty.");
    }
}
