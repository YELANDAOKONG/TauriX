using System.Text.Json;

namespace Bridge.Contracts;

public sealed record BridgeFrame
{
    public int Version { get; init; } = 0;

    public required string Type { get; init; }

    public string? Id { get; init; }

    public string? Method { get; init; }

    public JsonElement? Params { get; init; }

    public JsonElement? Result { get; init; }

    public BridgeError? Error { get; init; }

    public long? Sequence { get; init; }
}
