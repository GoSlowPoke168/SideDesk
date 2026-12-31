using SideDesk.Core;
using SideDesk.Core.Linux;

public class LinuxPinsTests
{
    [Fact]
    public void Picks_one_program_of_each_kind_in_a_fixed_order()
    {
        LinuxApp firefox = new("Firefox ESR", "/usr/lib/firefox-esr/firefox-esr"), terminal = new("QTerminal", "qterminal"), xterm = new("XTerm", "xterm"), thunar = new("Thunar", "thunar --window");
        Assert.Equal([(LinuxPins.Kind.Terminal, terminal), (LinuxPins.Kind.Files, thunar), (LinuxPins.Kind.Browser, firefox)], LinuxPins.Of([firefox, xterm, thunar, terminal, new("Wireshark", "wireshark")]));
    }

    [Fact]
    public void A_program_that_runs_inside_a_terminal_is_not_the_terminal()
    {
        LinuxApp byobu = new("Byobu Terminal", $"xterm {LinuxPackages.Terminals["xterm"]} byobu"), xterm = new("XTerm", "xterm");
        Assert.Equal([(LinuxPins.Kind.Terminal, xterm)], LinuxPins.Of([byobu, xterm]));
        Assert.Empty(LinuxPins.Of([byobu]));
    }

    [Fact] public void Nothing_known_gives_no_icons() => Assert.Empty(LinuxPins.Of([new("Wireshark", "wireshark")]));
}
