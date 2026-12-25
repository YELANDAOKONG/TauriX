namespace Bridge;

public interface IBridgeCodec
{
    BridgeCodecKind Kind { get; }

    byte[] Encode(BridgeFrame frame);

    BridgeFrame Decode(ReadOnlyMemory<byte> payload);
}
