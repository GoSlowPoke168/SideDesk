using System.Text.Json.Nodes;

namespace SideDesk.Core.Updates;

/// <param name="Setup">Where the installer is; null when the release has none.</param>
/// <param name="Sha256">What GitHub says the installer's checksum is.</param>
public sealed record Release(Version Version, string Page, string Notes, string? Setup, string? Sha256)
{
    public const string SetupName = "SideDesk-Setup.exe";

    public bool CanInstall => Setup is not null && Sha256 is not null;

    /// <summary>GitHub's description of a release; null when its tag is not a version.</summary>
    public static Release? Parse(string json)
    {
        var root = JsonNode.Parse(json)!.AsObject();
        if (Number((string?)root["tag_name"]) is not { } version) return null;
        var setup = (root["assets"] as JsonArray)?.FirstOrDefault(a => (string?)a!["name"] == SetupName);
        var digest = (string?)setup?["digest"];
        return new(version, (string?)root["html_url"] ?? "", (string?)root["body"] ?? "", (string?)setup?["browser_download_url"],
            digest is { Length: 71 } && digest.StartsWith("sha256:", StringComparison.Ordinal) ? digest[7..] : null);
    }

    /// <summary>"v1.2" and "1.2.0" are the same version.</summary>
    public static Version? Number(string? tag)
    {
        tag = tag?.TrimStart('v', 'V');
        if (!Version.TryParse(tag, out var v)) return null;
        return new(v.Major, v.Minor, Math.Max(0, v.Build));
    }
}
