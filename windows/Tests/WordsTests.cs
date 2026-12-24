using System.Runtime.CompilerServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Xunit;

namespace Aetheryte.Windows.Tests;

/// <summary>Answers from the core's own text files, in Chinese unless a test picks another language.</summary>
internal static class TestWords
{
    [ModuleInitializer]
    internal static void Start() => Words.Start(new MemorySettings(), Core, "zh-TW");

    public static string Core(string request)
    {
        var ask = JsonNode.Parse(request)!;
        var saved = (string)ask["saved"]!;
        var system = ((string)ask["system"]!).Split('-')[0];
        var tag = saved.Length > 0 ? saved : system switch { "zh" => "zh-TW", "ja" => "ja", _ => "en" };
        var file = JsonNode.Parse(File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "text", $"{tag}.json")))!.AsObject();
        var texts = new JsonObject();
        foreach (var (key, text) in file)
        {
            texts[key.EndsWith(".win") ? key[..^4] : key] = (string)text!;
        }
        return new JsonObject
        {
            ["ok"] = true,
            ["result"] = new JsonObject
            {
                ["language"] = tag,
                ["texts"] = texts,
                ["languages"] = new JsonArray(
                    new JsonObject { ["tag"] = "zh-TW", ["name"] = "繁體中文" }, new JsonObject { ["tag"] = "en", ["name"] = "English" },
                    new JsonObject { ["tag"] = "ja", ["name"] = "日本語" }),
            },
        }.ToJsonString();
    }
}

/// <summary>Alone, because every other test reads the same words.</summary>
[CollectionDefinition("Words", DisableParallelization = true)]
public sealed class WordsCollection;

[Collection("Words")]
public sealed class WordsTests : IDisposable
{
    public void Dispose() => TestWords.Start();

    [Theory]
    [InlineData("zh-TW", "zh-TW")]
    [InlineData("ja-JP", "ja")]
    [InlineData("ko-KR", "en")]
    [InlineData("", "en")]
    public void FollowsTheSystemUntilALanguageIsPicked(string system, string language)
    {
        Words.Start(new MemorySettings(), TestWords.Core, system);
        Assert.Equal(language, Words.Language);
        Assert.Equal("", Words.Saved);
        Assert.Equal(["繁體中文", "English", "日本語"], Words.Languages.Select(l => l.Name));
    }

    [Fact]
    public void APickAppliesAtOnceAndIsKept()
    {
        var settings = new MemorySettings();
        Words.Start(settings, TestWords.Core, "zh-TW");
        var changes = 0;
        void Count() => changes++;
        Words.Changed += Count;
        Words.Pick("en");
        Assert.Equal("Start Game", Words.T("login.start"));
        Words.Start(settings, TestWords.Core, "zh-TW");
        Assert.Equal("en", Words.Language);
        Words.Pick("");
        Words.Changed -= Count;
        Assert.Equal("啟動遊戲", Words.T("login.start"));
        Assert.Null(settings.GetString(Words.Key));
        Assert.Equal(2, changes);
    }

    [Fact]
    public void AnErrorOnScreenFollowsTheLanguage()
    {
        using var reply = JsonDocument.Parse(
            """{"error":{"key":"patch.failed","args":{"error":{"key":"error.disk_space","args":{"need":"3.0","free":"{need}"}}}}}""");
        var error = Json.Error(reply.RootElement);
        Assert.Equal("遊戲更新失敗：磁碟空間不足：更新約需 3.0 GB，但遊戲資料夾所在的磁碟只剩 {need} GB。", error.Shown);
        Words.Pick("en");
        Assert.Equal(
            "Game update failed: Not enough disk space. The update needs about 3.0 GB, but the game folder’s disk has {need} GB left.",
            error.Shown);
        using var said = JsonDocument.Parse("""{"error":"wrong code"}""");
        Assert.Equal("wrong code", Json.Error(said.RootElement).Shown);
        using var silent = JsonDocument.Parse("{}");
        Assert.Equal("Login failed", Json.Error(silent.RootElement, "login.failed").Shown);
    }

    [Fact]
    public void SentencesTakeASpaceOnlyAfterAFullStop()
    {
        Assert.Equal("One. Two.", Words.Sentences("One.", "Two."));
        Assert.Equal("一。二。", Words.Sentences("一。", "二。"));
    }
}
