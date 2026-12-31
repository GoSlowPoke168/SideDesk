using System.Net;
using System.Security.Cryptography;
using System.Text.Json;

namespace SideDesk.Core.Updates;

/// <summary>Finds newer versions on GitHub, once a day, and downloads one when the user asks for it.</summary>
/// <param name="folder">Where the user's choices are.</param>
/// <param name="own">The version that is running.</param>
/// <param name="downloads">A folder of its own, which is emptied.</param>
public sealed class Updates(string folder, Version own, string downloads, HttpMessageHandler? network = null, Func<DateTimeOffset>? clock = null)
{
    public const string Repository = "GoSlowPoke168/SideDesk";
    /// <summary>For tests: an address to use in place of GitHub's.</summary>
    public const string TestAddress = "SIDEDESK_TEST_UPDATE_URL";
    const long Largest = 1L << 30;

    /// <summary>What's new opens only after the answer.</summary>
    static readonly TimeSpan Patience = TimeSpan.FromSeconds(5);
    static readonly TimeSpan Between = TimeSpan.FromDays(1);
    readonly string _file = Path.Combine(folder, "updates.json");
    readonly string _releases = Environment.GetEnvironmentVariable(TestAddress) ?? $"https://api.github.com/repos/{Repository}/releases";
    readonly Func<DateTimeOffset> _now = clock ?? (() => DateTimeOffset.Now);
    readonly HttpClient _http = Client(network);
    readonly Kept _kept = Load(Path.Combine(folder, "updates.json"));

    /// <summary>What stays between starts.</summary>
    sealed class Kept
    {
        public bool Check { get; set; } = true;
        public DateTimeOffset? CheckedAt { get; set; }
        /// <summary>A newer version that was found and not installed yet.</summary>
        public string? Newest { get; set; }
        public string? Installing { get; set; }
        /// <summary>The last version whose news the user has seen.</summary>
        public string? Seen { get; set; }
        public string? NotesOf { get; set; }
        public string? Notes { get; set; }
    }

    public event Action? Changed;

    public Version Own => own;
    public Release? Found { get; private set; }
    public bool Checking { get; private set; }
    public DateTimeOffset? CheckedAt => _kept.CheckedAt;
    /// <summary>Why the last check or update did not work.</summary>
    public string? Problem { get; private set; }
    public string Page => $"https://github.com/{Repository}/releases/tag/v{own}";

    public bool Enabled
    {
        get => _kept.Check;
        set { if (value == _kept.Check) return; _kept.Check = value; Save(); Changed?.Invoke(); }
    }

    /// <summary>Once a day, or at the first look after a start while a newer version waits.</summary>
    public bool Due => _kept.Check && !Checking && (Found is null && Release.Number(_kept.Newest) > own || _kept.CheckedAt is not { } last || _now() - last >= Between || last > _now());

    /// <summary>Call once at the start. True when this version is new to the user.</summary>
    public bool Start()
    {
        try { if (Directory.Exists(downloads)) Directory.Delete(downloads, true); } catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        if (_kept.Installing is { } wanted)
        {
            if (Release.Number(wanted) > own) Problem = $"SideDesk {wanted} didn't install. You still have {own}.";
            _kept.Installing = null;
            Save();
        }
        if (Release.Number(_kept.Seen) is { } seen) return own > seen;
        Saw();
        return false;
    }

    /// <summary>The user has seen what is new in this version.</summary>
    public void Saw() { _kept.Seen = own.ToString(); Save(); }

    public async Task CheckAsync()
    {
        if (Checking) return;
        (Checking, Problem) = (true, null);
        Changed?.Invoke();
        try
        {
            var latest = await ReadAsync("latest");
            Found = latest?.Version > own ? latest : null;
            (_kept.CheckedAt, _kept.Newest) = (_now(), Found?.Version.ToString());
            Save();
        }
        catch (Exception e) when (IsNetwork(e)) { Problem = Why(e, "The update check failed."); }
        finally { Checking = false; Changed?.Invoke(); }
    }

    /// <summary>What changed in the version that is running; empty when that can't be found out.</summary>
    public async Task<string> OwnNotesAsync()
    {
        if (_kept.NotesOf == own.ToString()) return _kept.Notes ?? "";
        try
        {
            if (await ReadAsync($"tags/v{own}") is not { } release) return "";
            (_kept.NotesOf, _kept.Notes) = (own.ToString(), release.Notes);
            Save();
            return release.Notes;
        }
        catch (Exception e) when (IsNetwork(e)) { return ""; }
    }

    /// <summary>Downloads the installer that was found and compares it with GitHub's checksum. Returns where it is.</summary>
    public async Task<string> DownloadAsync(IProgress<double>? progress = null, CancellationToken cancel = default)
    {
        var release = Found is { CanInstall: true } found ? found : throw new InvalidOperationException("There is no update to download.");
        Directory.CreateDirectory(downloads);
        var file = Path.Combine(downloads, Release.SetupName);
        try
        {
            using var answer = await _http.GetAsync(release.Setup, HttpCompletionOption.ResponseHeadersRead, cancel);
            answer.EnsureSuccessStatusCode();
            var size = answer.Content.Headers.ContentLength;
            using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            await using (var from = await answer.Content.ReadAsStreamAsync(cancel))
            await using (var to = File.Create(file))
            {
                var block = new byte[1 << 17];
                long got = 0;
                for (int n; (n = await from.ReadAsync(block, cancel)) > 0;)
                {
                    if ((got += n) > Largest) throw new InvalidOperationException("The download is far too big, so it was stopped.");
                    hash.AppendData(block, 0, n);
                    await to.WriteAsync(block.AsMemory(0, n), cancel);
                    if (size > 0) progress?.Report((double)got / size.Value);
                }
            }
            if (!Convert.ToHexString(hash.GetHashAndReset()).Equals(release.Sha256, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("The download doesn't match GitHub's checksum, so it wasn't installed.");
            return file;
        }
        catch (Exception e)
        {
            try { File.Delete(file); } catch (Exception d) when (d is IOException or UnauthorizedAccessException) { }
            if (e is not OperationCanceledException && IsNetwork(e)) throw new InvalidOperationException(Why(e, "The download failed."), e);
            throw;
        }
    }

    /// <summary>Call right before the installer starts, so that the next start can tell how it went.</summary>
    public void Installing()
    {
        (_kept.Installing, _kept.NotesOf, _kept.Notes) = (Found!.Version.ToString(), Found.Version.ToString(), Found.Notes);
        Save();
    }

    /// <summary>Null when there is no such release.</summary>
    async Task<Release?> ReadAsync(string which)
    {
        using var late = new CancellationTokenSource(Patience);
        using var answer = await _http.GetAsync($"{_releases}/{which}", late.Token);
        if (answer.StatusCode == HttpStatusCode.NotFound) return null;
        answer.EnsureSuccessStatusCode();
        return Release.Parse(await answer.Content.ReadAsStringAsync());
    }

    // A timeout is a canceled task here.
    static bool IsNetwork(Exception e) => e is HttpRequestException or TaskCanceledException or IOException or JsonException;

    static string Why(Exception e, string what) => what + e switch
    {
        HttpRequestException { StatusCode: { } code } => $" GitHub answered with error {(int)code}. Try again later.",
        // Windows' two codes for a full disk.
        IOException when (e.HResult & 0xFFFF) is 112 or 39 => " The disk is full.",
        _ => " Check your internet connection.",
    };

    static HttpClient Client(HttpMessageHandler? network)
    {
        var http = network is null ? new HttpClient() : new HttpClient(network);
        http.DefaultRequestHeaders.UserAgent.ParseAdd("SideDesk");
        http.DefaultRequestHeaders.Accept.ParseAdd("application/vnd.github+json, */*");
        return http;
    }

    static Kept Load(string file)
    {
        try { return JsonSerializer.Deserialize<Kept>(File.ReadAllText(file)) ?? new(); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException) { return new(); }
    }

    void Save()
    {
        try { Directory.CreateDirectory(folder); File.WriteAllText(_file, JsonSerializer.Serialize(_kept)); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }
}
