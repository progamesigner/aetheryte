using System.Text.Json;

namespace Aetheryte.Windows;

internal sealed record WorldStatus(string Name, int Status, bool CanCreate);

internal sealed record Banner(Uri Image, string? Link);

internal sealed record NewsItem(string Title, string Date, string Category, string? Link, bool Pinned);

internal sealed record NewsFeed(IReadOnlyList<Banner> Banners, IReadOnlyList<NewsItem> Items);

/// <summary>Parses the core's feed replies; null means the feed failed and its UI hides.</summary>
internal static class Feeds
{
    public const string Request = """{"region":"taiwan"}""";

    /// <summary>Only https leaves the launcher, for feed links and the page's open_url alike.</summary>
    /// <summary>How old the world list is; blank while no list was ever loaded.</summary>
    public static string UpdatedText(DateTime fetched, DateTime now)
    {
        if (fetched == default) return "";
        var minutes = (int)(now - fetched).TotalMinutes;
        return minutes < 1 ? Words.T("worlds.updated_now")
            : minutes < 60 ? Words.T("worlds.updated_minutes", ("n", $"{minutes}"))
            : Words.T("worlds.updated_hours", ("n", $"{minutes / 60}"));
    }

    public static Uri? ExternalUri(string? url) =>
        Uri.TryCreate(url, UriKind.Absolute, out var uri) && uri.Scheme == Uri.UriSchemeHttps ? uri : null;

    public static IReadOnlyList<WorldStatus>? Worlds(string reply) => Result(reply, result =>
    {
        if (result.ValueKind != JsonValueKind.Array) return null;
        var worlds = new List<WorldStatus>();
        foreach (var world in result.EnumerateArray())
        {
            var name = Json.String(world, "name");
            if (name is null) continue;
            var status = world.TryGetProperty("status", out var s) && s.TryGetInt32(out var value) ? value : -1;
            var canCreate = world.TryGetProperty("can_create", out var c) && c.ValueKind == JsonValueKind.True;
            worlds.Add(new WorldStatus(name, status, canCreate));
        }
        return worlds;
    });

    public static NewsFeed? News(string reply) => Result(reply, result =>
    {
        var banners = new List<Banner>();
        if (result.TryGetProperty("banners", out var list) && list.ValueKind == JsonValueKind.Array)
        {
            foreach (var banner in list.EnumerateArray())
            {
                if (ExternalUri(Json.String(banner, "image")) is { } image) banners.Add(new Banner(image, Json.String(banner, "link")));
            }
        }
        var items = new List<NewsItem>();
        if (result.TryGetProperty("items", out var entries) && entries.ValueKind == JsonValueKind.Array)
        {
            foreach (var item in entries.EnumerateArray())
            {
                items.Add(new NewsItem(
                    Json.String(item, "title") ?? "",
                    Json.String(item, "date") ?? "",
                    Json.String(item, "category") ?? "other",
                    Json.String(item, "link"),
                    item.TryGetProperty("pinned", out var pinned) && pinned.ValueKind == JsonValueKind.True));
            }
        }
        return new NewsFeed(banners, items);
    });

    /// <summary>member, store, upgrade and news, keeping only https links.</summary>
    public static IReadOnlyDictionary<string, string>? Links(string reply) => Result(reply, result =>
    {
        if (result.ValueKind != JsonValueKind.Object) return null;
        var links = new Dictionary<string, string>();
        foreach (var key in new[] { "member", "store", "upgrade", "news" })
        {
            var url = Json.String(result, key);
            if (ExternalUri(url) is not null) links[key] = url!;
        }
        return links;
    });

    private static T? Result<T>(string reply, Func<JsonElement, T?> parse) where T : class
    {
        try
        {
            using var doc = JsonDocument.Parse(reply);
            var root = doc.RootElement;
            return Json.IsOk(root) && root.TryGetProperty("result", out var result) && result.ValueKind != JsonValueKind.Null
                ? parse(result)
                : null;
        }
        catch (JsonException)
        {
            return null;
        }
    }
}
