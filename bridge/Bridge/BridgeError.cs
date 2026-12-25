namespace Bridge;

public sealed record BridgeError(string Code, string Message, object? Data = null);
