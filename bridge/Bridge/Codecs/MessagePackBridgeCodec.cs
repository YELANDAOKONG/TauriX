using System.Text.Json;

using MessagePack;

using Bridge.Contracts;

namespace Bridge.Codecs;

public sealed class MessagePackBridgeCodec : IBridgeCodec
{
    private static readonly JsonSerializerOptions SerializerOptions = new(JsonSerializerDefaults.Web);

    public BridgeCodecKind Kind => BridgeCodecKind.MessagePack;

    public byte[] Encode(BridgeFrame frame)
    {
        var json = JsonSerializer.Serialize(frame, SerializerOptions);
        return MessagePackSerializer.ConvertFromJson(json);
    }

    public BridgeFrame Decode(ReadOnlyMemory<byte> payload)
    {
        var json = MessagePackSerializer.ConvertToJson(payload.Span);
        return JsonSerializer.Deserialize<BridgeFrame>(json, SerializerOptions)
            ?? throw new InvalidDataException("Bridge frame payload was empty.");
    }
}
