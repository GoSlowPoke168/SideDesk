using System.Net;
using System.Security.Cryptography;
using SideDesk.Core.Updates;

namespace SideDesk.Tests.Updating;

public sealed class UpdatesTests : IDisposable
{
    readonly string _folder = Directory.CreateTempSubdirectory("sidedesk-test-").FullName;
    readonly Net _net = new();
    DateTimeOffset _now = new(2027, 1, 1, 12, 0, 0, TimeSpan.Zero);
    static readonly byte[] Setup = [1, 2, 3, 4, 5];

    sealed class Net : HttpMessageHandler
    {
        public Dictionary<string, (HttpStatusCode Code, byte[] Body)> Answers { get; } = [];
        public List<HttpRequestMessage> Asked { get; } = [];
        public bool Down { get; set; }
        public bool Hangs { get; set; }
        protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancel)
        {
            cancel.ThrowIfCancellationRequested();
            Asked.Add(request);
            if (Hangs) await Task.Delay(TimeSpan.FromMinutes(1), cancel);
            if (Down) throw new HttpRequestException("no network");
            var (code, body) = Answers.GetValueOrDefault(request.RequestUri!.AbsolutePath.Split('/')[^1], (HttpStatusCode.NotFound, []));
            return new(code) { Content = new ByteArrayContent(body) };
        }
    }

    public void Dispose() => Directory.Delete(_folder, true);

    string Downloads => Path.Combine(_folder, "download");
    Updates At(string version) => new(_folder, Version.Parse(version), Downloads, _net, () => _now);

    void Publish(string tag, string? digest = null, string notes = "Better.") => _net.Answers["latest"] = _net.Answers[tag] = (HttpStatusCode.OK, System.Text.Encoding.UTF8.GetBytes($$"""
        {"tag_name":"{{tag}}","html_url":"https://example.com/{{tag}}","body":"{{notes}}","assets":[
          {"name":"Other.zip","browser_download_url":"https://example.com/Other.zip","digest":null},
          {"name":"SideDesk-Setup.exe","browser_download_url":"https://example.com/SideDesk-Setup.exe","digest":"sha256:{{digest ?? Convert.ToHexStringLower(SHA256.HashData(Setup))}}"}]}
        """));

    [Theory]
    [InlineData("v1.10.0", true)]
    [InlineData("v1.2.1", true)]
    [InlineData("2.0", true)]
    [InlineData("v1.2.0", false)]
    [InlineData("v1.2", false)]
    [InlineData("v1.1.9", false)]
    [InlineData("nightly", false)]
    public async Task Offers_only_a_newer_version(string tag, bool offered)
    {
        Publish(tag);
        var updates = At("1.2.0");
        await updates.CheckAsync();
        Assert.Equal(offered, updates.Found is not null);
        Assert.Null(updates.Problem);
    }

    [Fact]
    public async Task No_release_yet_is_not_an_error()
    {
        var updates = At("1.0.0");
        await updates.CheckAsync();
        Assert.Null(updates.Found);
        Assert.Null(updates.Problem);
        Assert.Equal(_now, updates.CheckedAt);
    }

    [Fact]
    public async Task Without_a_network_it_says_so_and_stays_due()
    {
        _net.Down = true;
        var updates = At("1.0.0");
        await updates.CheckAsync();
        Assert.NotNull(updates.Problem);
        Assert.True(updates.Due);
        Assert.False(updates.Checking);
    }

    [Fact]
    public async Task An_answer_from_GitHub_is_not_called_a_lost_connection()
    {
        _net.Answers["latest"] = (HttpStatusCode.Forbidden, []);
        var updates = At("1.0.0");
        await updates.CheckAsync();
        Assert.Equal("The update check failed. GitHub answered with error 403. Try again later.", updates.Problem);
    }

    [Fact]
    public async Task GitHub_gets_a_name_for_the_program_but_nothing_else()
    {
        await At("1.0.0").CheckAsync();
        Assert.Equal("SideDesk", _net.Asked.Single().Headers.UserAgent.ToString());
        Assert.Equal("https://api.github.com/repos/GoSlowPoke168/SideDesk/releases/latest", _net.Asked.Single().RequestUri!.ToString());
    }

    [Fact]
    public async Task Is_due_once_a_day_also_after_a_restart()
    {
        await At("1.0.0").CheckAsync();
        Assert.False(At("1.0.0").Due);
        _now += TimeSpan.FromHours(23);
        Assert.False(At("1.0.0").Due);
        _now += TimeSpan.FromHours(1);
        Assert.True(At("1.0.0").Due);
        At("1.0.0").Enabled = false;
        Assert.False(At("1.0.0").Due);
    }

    [Fact]
    public async Task An_update_that_waits_is_looked_up_again_at_the_next_start()
    {
        Publish("v1.1.0");
        var updates = At("1.0.0");
        await updates.CheckAsync();
        Assert.False(updates.Due);
        Assert.True(At("1.0.0").Due);
        Assert.False(At("1.1.0").Due);
    }

    [Fact]
    public async Task Downloads_what_matches_the_checksum()
    {
        Publish("v1.1.0");
        _net.Answers["SideDesk-Setup.exe"] = (HttpStatusCode.OK, Setup);
        var updates = At("1.0.0");
        await updates.CheckAsync();
        Assert.Equal(Setup, File.ReadAllBytes(await updates.DownloadAsync()));
    }

    [Fact]
    public async Task A_download_that_does_not_match_is_thrown_away()
    {
        Publish("v1.1.0", new string('0', 64));
        _net.Answers["SideDesk-Setup.exe"] = (HttpStatusCode.OK, Setup);
        var updates = At("1.0.0");
        await updates.CheckAsync();
        Assert.Contains("checksum", (await Assert.ThrowsAsync<InvalidOperationException>(() => updates.DownloadAsync())).Message);
        Assert.Empty(Directory.GetFiles(Downloads));
    }

    [Fact]
    public async Task A_cancelled_download_leaves_nothing_and_can_start_again()
    {
        Publish("v1.1.0");
        _net.Answers["SideDesk-Setup.exe"] = (HttpStatusCode.OK, Setup);
        var updates = At("1.0.0");
        await updates.CheckAsync();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => updates.DownloadAsync(cancel: new(true)));
        Assert.Empty(Directory.GetFiles(Downloads));
        Assert.True(File.Exists(await updates.DownloadAsync()));
    }

    [Fact]
    public async Task A_release_without_a_checksum_is_only_shown()
    {
        Publish("v1.1.0", "short");
        var updates = At("1.0.0");
        await updates.CheckAsync();
        Assert.False(updates.Found!.CanInstall);
        await Assert.ThrowsAsync<InvalidOperationException>(() => updates.DownloadAsync());
    }

    [Fact]
    public void A_first_install_has_no_news() => Assert.False(At("1.0.0").Start());

    [Fact]
    public async Task News_comes_after_an_update_until_it_was_seen()
    {
        At("1.0.0").Start();
        Publish("v1.1.0", notes: "Faster.");
        var old = At("1.0.0");
        await old.CheckAsync();
        old.Installing();
        _net.Down = true;

        Assert.True(At("1.1.0").Start());
        var updated = At("1.1.0");
        Assert.True(updated.Start());
        Assert.Null(updated.Problem);
        Assert.Equal("Faster.", await updated.OwnNotesAsync());
        updated.Saw();
        Assert.False(At("1.1.0").Start());
    }

    [Fact]
    public async Task News_of_a_version_installed_by_hand_comes_from_GitHub()
    {
        At("1.0.0").Start();
        Publish("v1.1.0", notes: "Faster.");
        var updated = At("1.1.0");
        Assert.True(updated.Start());
        Assert.Equal("Faster.", await updated.OwnNotesAsync());
    }

    [Fact]
    public async Task An_update_that_did_not_install_is_reported_once()
    {
        Publish("v1.1.0");
        var old = At("1.0.0");
        await old.CheckAsync();
        old.Installing();
        var again = At("1.0.0");
        again.Start();
        Assert.Contains("1.1.0", again.Problem);
        var later = At("1.0.0");
        later.Start();
        Assert.Null(later.Problem);
    }

    [Fact]
    public async Task A_network_that_never_answers_holds_nothing_up_for_long()
    {
        _net.Hangs = true;
        Assert.Equal("", await At("1.0.0").OwnNotesAsync().WaitAsync(TimeSpan.FromSeconds(20)));
    }

    [Fact]
    public void Settings_that_are_damaged_start_over()
    {
        File.WriteAllText(Path.Combine(_folder, "updates.json"), "{oops");
        Assert.True(At("1.0.0").Enabled);
    }

    [Fact]
    public void Notes_become_headings_and_short_items()
    {
        var lines = ReleaseNotes.Read("""
            A big update. Run the installer.

            ## New

            - **One-click updates.** Once a day SideDesk asks GitHub.
            - Plain item with `code` and a [link](https://example.com). More detail.

            ## Download

            - **SideDesk-Setup.exe**: installs it.
            """.ReplaceLineEndings("\r\n"));
        Assert.Equal([new(NoteKind.Text, "A big update."), new(NoteKind.Heading, "New"), new(NoteKind.Item, "One-click updates"), new(NoteKind.Item, "Plain item with code and a link")], lines);
    }
}
