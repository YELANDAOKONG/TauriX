using Bridge.Contracts;

namespace Bridge.Codecs;

public interface IBridgeCodec
{
    BridgeCodecKind Kind { get; }

    byte[] Encode(BridgeFrame frame);

    BridgeFrame Decode(ReadOnlyMemory<byte> payload);
}
