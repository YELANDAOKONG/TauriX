using System.Runtime.CompilerServices;
using System.Text;

namespace Example;

public static class Example
{
    public static int Initialize()
    {
        Console.WriteLine("Example .NET library loaded in-process.");
        return 0;
    }

    [System.Runtime.InteropServices.UnmanagedCallersOnly(
        EntryPoint = "InitializeNative",
        CallConvs = [typeof(CallConvCdecl)])]
    public static int InitializeNative() => Initialize();

    public static string Message(string? msg) => $"Hello, {msg}";

    [System.Runtime.InteropServices.UnmanagedCallersOnly(
        EntryPoint = "MessageNative",
        CallConvs = [typeof(CallConvCdecl)])]
    public static unsafe int MessageNative(byte* message, int messageLength, byte* output, int outputCapacity)
    {
        var value = message is null
            ? null
            : Encoding.UTF8.GetString(new ReadOnlySpan<byte>(message, messageLength));
        var response = Message(value);
        var requiredLength = Encoding.UTF8.GetByteCount(response);
        if (output is null || outputCapacity == 0)
        {
            return requiredLength;
        }

        return Encoding.UTF8.GetBytes(response, new Span<byte>(output, outputCapacity));
    }
}
