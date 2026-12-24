using System.Buffers;
using System.Text;
using System.Text.Json;

namespace Aetheryte.Windows;

/// <summary>Writer and reader helpers; no reflection, so NativeAOT and trimming stay safe.</summary>
internal static class Json
{
    public static string Object(Action<Utf8JsonWriter> writeProps)
    {
        var buf = new ArrayBufferWriter<byte>();
        using (var w = new Utf8JsonWriter(buf))
        {
            w.WriteStartObject();
            writeProps(w);
            w.WriteEndObject();
        }
        return Encoding.UTF8.GetString(buf.WrittenSpan);
    }

    public static bool IsOk(JsonElement root) =>
        root.TryGetProperty("ok", out var ok) && ok.ValueKind == JsonValueKind.True;

    public static Message Error(JsonElement root, string otherwise = "common.unknown_error") =>
        (root.TryGetProperty("error", out var error) ? Message.Read(error) : null) ?? Message.Key(otherwise);

    public static string? String(JsonElement element, string name) =>
        element.ValueKind == JsonValueKind.Object && element.TryGetProperty(name, out var value)
            && value.ValueKind == JsonValueKind.String
            ? value.GetString()
            : null;

    public static long Long(JsonElement element, string name) =>
        element.TryGetProperty(name, out var value) && value.TryGetInt64(out var number) ? number : 0;
}
