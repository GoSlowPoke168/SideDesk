using System.Net;
using SideDesk.Core.Updates;

namespace SideDesk.Demo;

/// <summary>Stands in for GitHub, which the demo never asks.</summary>
sealed class DemoReleases(bool newer) : HttpMessageHandler
{
    const string Notes = """
        Updates now come to you. Your desktops, settings and connected tools stay as they are.

        ## New

        - **Updates from inside SideDesk.** Once a day it asks GitHub for the newest version.
        - **An installer.** No administrator approval, and it also updates the copy you have.
        - **Desktops that survive sleep.** Windows cuts them off when the PC sleeps; SideDesk connects again by itself.

        ## Fixed

        - **The New desktop menu opens where you click.** It used to open below the box.
        - **Less memory with many desktops open.** The picture cache is a sixth of its old size.

        ## Download
        """;

    protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancel)
    {
        var path = request.RequestUri!.AbsolutePath;
        if (path.EndsWith(Release.SetupName, StringComparison.Ordinal)) { await Task.Delay(400, cancel); return new(HttpStatusCode.OK) { Content = new StreamContent(new Slow()) { Headers = { ContentLength = Slow.Size } } }; }
        if (path.EndsWith("latest", StringComparison.Ordinal) && !newer) return new(HttpStatusCode.NotFound);
        var json = new System.Text.Json.Nodes.JsonObject
        {
            ["tag_name"] = "v1.1.0", ["html_url"] = $"https://github.com/{Updates.Repository}/releases", ["body"] = Notes,
            ["assets"] = new System.Text.Json.Nodes.JsonArray(new System.Text.Json.Nodes.JsonObject
            {
                ["name"] = Release.SetupName, ["browser_download_url"] = "https://example.com/" + Release.SetupName, ["digest"] = "sha256:" + Slow.Sha256,
            }),
        };
        return new(HttpStatusCode.OK) { Content = new StringContent(json.ToJsonString()) };
    }

    /// <summary>Zeros that take four seconds.</summary>
    sealed class Slow : Stream
    {
        public const int Size = 40 << 20;
        public static readonly string Sha256 = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(new byte[Size]));
        int _left = Size;

        public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancel = default)
        {
            var n = Math.Min(buffer.Length, _left);
            buffer.Span[..n].Clear();
            _left -= n;
            await Task.Delay(12, cancel);
            return n;
        }

        public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();
        public override bool CanRead => true;
        public override bool CanSeek => false;
        public override bool CanWrite => false;
        public override long Length => Size;
        public override long Position { get => Size - _left; set => throw new NotSupportedException(); }
        public override void Flush() { }
        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
        public override void SetLength(long value) => throw new NotSupportedException();
        public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    }
}
