using SideDesk.Core;
using SideDesk.Core.Linux;

namespace SideDesk.Tests.Linux;

public sealed class LinuxMenuTests
{
    static string File(string path, params string[] lines) => $"==> {path} <==\n[Desktop Entry]\nType=Application\n{string.Join('\n', lines)}\n\n";
    static string System(string id, params string[] lines) => File($"/usr/share/applications/{id}.desktop", lines);
    static IReadOnlyList<LinuxApp> Read(params string[] files) => LinuxMenu.Read("terminal xterm\n" + string.Concat(files) + "end\n");

    [Fact]
    public void Reads_names_and_commands_sorted_by_name() =>
        Assert.Equal([new("Atril", "atril"), new("firefox", "/usr/lib/firefox-esr/firefox-esr")], Read(
            System("firefox", "Name=firefox", "Name[de]=Feuerfuchs", "Exec=/usr/lib/firefox-esr/firefox-esr %u"),
            System("atril", "Name = Atril", "Exec = atril %U")));

    [InlineData("app %F --x", "app --x")]
    [InlineData("app --name %c %i", "app --name")]
    [InlineData("app \"%u\" -b", "app -b")]
    [InlineData("app --url=%u", "app --url=")]
    [InlineData("app 50%%", "app 50%")]
    [InlineData("app \"two words\" 'and more' \"\"", "app 'two words' 'and more' ''")]
    [InlineData("app \"a \\\\\"b\\\\\"\"", "app 'a \"b\"'")]
    [InlineData("app \"it's\"", "app 'it'\\''s'")]
    [InlineData("env A=b app", "env A=b app")]
    [InlineData("app http://x/?a=1&b=2;rm", "app 'http://x/?a=1&b=2;rm'")]
    [Theory]
    public void Takes_out_the_codes_and_quotes_for_sh(string exec, string command) =>
        Assert.Equal(command, Assert.Single(Read(System("a", "Name=A", "Exec=" + exec))).Command);

    [Fact]
    public void Leaves_out_what_a_menu_would_not_show() =>
        Assert.Empty(Read(
            System("a", "Name=A", "Exec=a", "NoDisplay=true"),
            System("b", "Name=B", "Exec=b", "Hidden=true"),
            System("c", "Name=C", "Exec=c", "OnlyShowIn=XFCE;"),
            System("d", "Name=D"),
            System("e", "Exec=e"),
            "==> /usr/share/applications/f.desktop <==\n[Desktop Entry]\nType=Link\nName=F\nExec=f\n"));

    [Fact]
    public void Leaves_out_a_program_that_is_not_there() =>
        Assert.Equal("B", Assert.Single(LinuxMenu.Read("absent eog\n" + System("a", "Name=A", "Exec=eog", "TryExec=eog") + System("b", "Name=B", "Exec=b", "TryExec=b"))).Name);

    [Fact]
    public void Ignores_the_extra_actions_of_an_entry() =>
        Assert.Equal([new("A", "a")], Read(System("a", "Name=A", "Exec=a", "[Desktop Action new]", "Name=New window", "Exec=a --new", "NoDisplay=true")));

    [Fact]
    public void The_users_own_entry_wins_and_can_hide_one() =>
        Assert.Equal([new("Mine", "mine")], Read(
            System("a", "Name=A", "Exec=a"), System("kde/b", "Name=B", "Exec=b"),
            File("/home/me/.local/share/applications/a.desktop", "Name=Mine", "Exec=mine"),
            File("/home/me/.local/share/applications/kde-b.desktop", "Hidden=true")));

    [Fact]
    public void Each_name_comes_once() => Assert.Single(Read(System("a", "Name=A", "Exec=a"), System("b", "Name=A", "Exec=b")));

    [Fact]
    public void Wraps_terminal_programs()
    {
        var htop = System("htop", "Name=Htop", "Exec=htop", "Terminal=true");
        Assert.Equal("xterm -fa Monospace -fs 11 -e htop", Assert.Single(Read(htop)).Command);
        Assert.Equal("gnome-terminal -- htop", Assert.Single(LinuxMenu.Read("terminal gnome-terminal\n" + htop)).Command);
        Assert.Empty(LinuxMenu.Read(htop));
    }

    [Fact]
    public async Task Asks_the_distro()
    {
        var pc = new FakeWsl().On("-d Ubuntu --exec sh", "terminal xterm\n" + System("a", "Name=A", "Exec=a") + "end\n");
        Assert.Equal([new("A", "a")], await pc.Setup.AppsAsync("Ubuntu"));
        var error = await Assert.ThrowsAsync<InvalidOperationException>(() => new FakeWsl().On("-d", "Wsl/Service/WSL_E_DISTRO_NOT_FOUND", -1).Setup.AppsAsync("gone"));
        Assert.Equal("gone is no longer on this PC.", error.Message);
    }
}
