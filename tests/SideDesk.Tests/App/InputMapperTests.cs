using SideDesk.Core;
using SideDesk.Core.Engine;
using SideDesk.Input;

public sealed class InputMapperTests
{
    private sealed class Clock : TimeProvider
    {
        public long Now;

        public override long TimestampFrequency => 1000;

        public override long GetTimestamp() => Now;
    }

    private readonly Clock clock = new();
    private uint clipboard = 1;
    private readonly InputMapper mapper;

    /// <summary>A desk that is shown at a third of its size, 100 to the right and 50 down. Windows' usual limits.</summary>
    public InputMapperTests() => mapper = new(
        new(4, 4, 4, 4, TimeSpan.FromMilliseconds(500)), () => clipboard, key => key switch { 0xBB => '+', 0xBA => 'Ü', 0x20 => ' ', 0x60 => '0', _ => '\0' }, clock)
    {
        Picture = new(100, 50, 480, 300, 1440, 900),
    };

    private UserInput[] Down(double x, double y, string button = "left", HeldKeys held = HeldKeys.None, bool isFinger = false) =>
        mapper.Down(x, y, button, held, isFinger);

    private UserInput[] After(int ms)
    {
        clock.Now += ms;
        return mapper.Tick();
    }

    /// <summary>A press and release of 80 ms.</summary>
    private UserInput[] Click(double x, double y, string button = "left")
    {
        var down = Down(x, y, button);
        return [.. down, .. After(80), .. mapper.Up(x, y, button)];
    }

    private static UserInput.Click Clicked(int x, int y, int count = 1, string button = "left", string? modifiers = null) => new(x, y, button, count, modifiers);

    private KeyPress Key(int key, HeldKeys held = HeldKeys.None, bool isAltGr = false, bool isRepeat = false) => mapper.Key(key, held, isAltGr, isRepeat);

    private static KeyPress Sent(string keys, bool isRepeat = false) => new(KeyMeaning.Send, new(keys, isRepeat));

    [Fact]
    public void APressThatEndsWhereItBeganIsAClickThere()
    {
        Assert.Empty(Down(200, 150, held: HeldKeys.Ctrl | HeldKeys.Shift));
        Assert.True(mapper.IsPressed);
        // A shaking hand moves nine pixels of the desk.
        Assert.Empty(mapper.Move(203, 148));
        Assert.Equal([Clicked(300, 300, modifiers: "ctrl+shift")], mapper.Up(203, 148, "left"));
        Assert.False(mapper.IsPressed);
        Assert.Empty(mapper.Up(203, 148, "left"));
    }

    [Fact]
    public void OneThatMovesIsADragFromWhereItBegan()
    {
        Down(200, 150, held: HeldKeys.Alt);
        Assert.Equal([new UserInput.Down(300, 300, "left", "alt"), new UserInput.Move(315, 300)], mapper.Move(205, 150));
        Assert.Empty(mapper.Move(205.1, 150));
        // Once it moves, back at the beginning counts too.
        Assert.Equal([new UserInput.Move(300, 300)], mapper.Move(200, 150));
        // It goes on beside the picture, along its edge.
        Assert.Equal([new UserInput.Move(0, 899)], mapper.Move(-500, 2000));
        Assert.Equal([new UserInput.Move(1439, 0), new UserInput.Up(1439, 0, "left")], mapper.Up(900, 0, "left"));
        Assert.Equal([Clicked(1200, 150)], Click(500, 100));
    }

    [Fact]
    public void AFastDragNeedsNoEventInBetween()
    {
        Down(200, 150, "right");
        Assert.Equal(
            [new UserInput.Down(300, 300, "right"), new UserInput.Move(600, 300), new UserInput.Up(600, 300, "right")], mapper.Up(300, 150, "right"));
    }

    [Fact]
    public void OneThatLastsTakesEffectWithoutMoving()
    {
        Down(200, 150);
        Assert.Empty(After(150));
        Assert.Equal([new UserInput.Down(300, 300, "left")], After(60));
        Assert.Empty(After(500));
        // The hand still shakes, which must not drag what lies there.
        Assert.Empty(mapper.Move(203, 150));
        Assert.Equal([new UserInput.Up(300, 300, "left")], mapper.Up(203, 150, "left"));
        Assert.Empty(After(500));
    }

    [Fact]
    public void ClicksOnOneSpotCountTogetherWhereTheFirstWas()
    {
        Assert.Equal([Clicked(300, 300)], Click(200, 150));
        clock.Now += 200;
        Assert.Equal([Clicked(300, 300, 2)], Click(203, 151));
        clock.Now += 200;
        UserInput[] another = [new UserInput.Down(300, 300, "left"), new UserInput.Up(300, 300, "left")];
        Assert.Equal(another, Click(198, 153));
        clock.Now += 200;
        Assert.Equal(another, Click(200, 150));
        // Another spot, another button, too late.
        Assert.Equal([Clicked(315, 300)], Click(205, 150));
        Assert.Equal([Clicked(315, 300, button: "right")], Click(205, 150, "right"));
        clock.Now += 500;
        Assert.Equal([Clicked(315, 300, button: "right")], Click(205, 150, "right"));
    }

    [Fact]
    public void ASlowSecondClickStillBelongsToTheFirst()
    {
        Click(200, 150);
        Down(202, 150);
        Assert.Empty(After(400));
        Assert.Equal([Clicked(300, 300, 2)], mapper.Up(202, 150, "left"));
        // Held on, it takes effect after all, and dragging goes on from the word that was hit.
        Click(400, 150);
        Down(402, 150);
        Assert.Equal([new UserInput.Down(900, 300, "left")], After(500));
        Assert.Equal([new UserInput.Move(930, 300)], mapper.Move(410, 150));
        mapper.Up(410, 150, "left");
        Assert.Equal([Clicked(930, 300)], Click(410, 150));
    }

    [Fact]
    public void AFingerRollsFartherThanAMouse()
    {
        Down(200, 150, isFinger: true);
        Assert.Empty(mapper.Move(209, 145));
        Assert.Equal([Clicked(300, 300)], mapper.Up(209, 145, "left"));
        Down(191, 150, isFinger: true);
        Assert.Equal([Clicked(300, 300, 2)], mapper.Up(191, 150, "left"));
        Down(200, 150, isFinger: true);
        Assert.Equal(2, mapper.Move(211, 150).Length);
    }

    [Fact]
    public void ALargerLimitOfTheUserCounts()
    {
        mapper.Limits = mapper.Limits with { DoubleClickWidth = 40, DragHeight = 12 };
        Click(200, 150);
        Assert.Equal([Clicked(300, 300, 2)], Click(219, 160));
    }

    [Fact]
    public void ASecondButtonEndsTheFirst()
    {
        Down(200, 150);
        mapper.Move(300, 150);
        Assert.Equal([new UserInput.Up(600, 300, "left")], Down(300, 150, "right"));
        Assert.Empty(mapper.Up(300, 150, "left"));
        Assert.Equal([Clicked(600, 300, button: "right")], mapper.Up(300, 150, "right"));
        Down(200, 150);
        Assert.Equal([Clicked(300, 300)], Down(200, 150, "middle"));
        // The buttons for back and forward leave everything as it is.
        Assert.Empty(Down(200, 150, "x1"));
        Assert.Single(mapper.Up(200, 150, "middle"));
    }

    [Fact]
    public void NoButtonStaysDownWhenControlIsLost()
    {
        Down(200, 150);
        Assert.Empty(mapper.Lose());
        Assert.Empty(mapper.Up(200, 150, "left"));
        Down(200, 150);
        mapper.Move(300, 150);
        Assert.Equal([new UserInput.Up(600, 300, "left")], mapper.Lose());
        Assert.False(mapper.IsPressed);
        Assert.Empty(mapper.Lose());
        Down(200, 150);
        After(300);
        Assert.Equal([new UserInput.Up(300, 300, "left")], mapper.Lose());
    }

    [Fact]
    public void ThePointerSaysEveryPixelOnce()
    {
        Assert.Equal([new UserInput.Move(300, 300)], mapper.Move(200, 150));
        Assert.Empty(mapper.Move(200.2, 150.2));
        Assert.Equal([new UserInput.Move(303, 300)], mapper.Move(201, 150));
        Assert.Empty(mapper.Move(20, 150));
        Assert.Equal([new UserInput.Move(303, 300)], mapper.Move(201, 150));
        Click(300, 150);
        Assert.Empty(mapper.Move(300, 150));
    }

    [Fact]
    public void AFewPixelsAroundThePictureAreItsEdge()
    {
        Assert.Equal((0, 0), mapper.DeskPoint(100, 50));
        Assert.Equal((0, 0), mapper.DeskPoint(95, 45));
        Assert.Equal((1439, 899), mapper.DeskPoint(585, 355));
        Assert.Null(mapper.DeskPoint(93, 100));
        Assert.Null(mapper.DeskPoint(587, 100));
        Assert.Empty(Down(93, 100));
        Assert.False(mapper.IsPressed);
        Assert.Null(mapper.Wheel(93, 100, 120, false, HeldKeys.None));
        mapper.Picture = default;
        Assert.Null(mapper.DeskPoint(0, 0));
    }

    [Fact]
    public void SmallTurnsOfTheWheelAddUp()
    {
        UserInput.Wheel? Turn(int delta, bool isSideways = false, HeldKeys held = HeldKeys.None) => mapper.Wheel(200, 150, delta, isSideways, held);
        Assert.Equal(new(300, 300, "up", 1), Turn(120));
        Assert.Equal(new(300, 300, "down", 3, "ctrl"), Turn(-360, held: HeldKeys.Ctrl));
        for (var n = 0; n < 3; n++)
            Assert.Null(Turn(-30));
        Assert.Equal("down", Turn(-40)?.Direction);
        // 110 are left over for up, and none of them against down.
        Assert.Null(Turn(110));
        Assert.Null(Turn(-60));
        Assert.Equal(1, Turn(-60)?.Amount);
        Assert.Null(Turn(100));
        Assert.Null(Turn(100, true));
        Assert.Equal("right", Turn(20, true)?.Direction);
        Assert.Equal("left", Turn(-120, true)?.Direction);
        Assert.Equal(100, Turn(120_000)?.Amount);
    }

    [Theory]
    [InlineData(0x0D, HeldKeys.None, "enter")]
    [InlineData(0x09, HeldKeys.Shift, "shift+tab")]
    [InlineData(0x25, HeldKeys.Ctrl | HeldKeys.Shift, "ctrl+shift+left")]
    [InlineData(0x70, HeldKeys.None, "f1")]
    [InlineData(0x87, HeldKeys.Alt, "alt+f24")]
    [InlineData('A', HeldKeys.Ctrl, "ctrl+a")]
    [InlineData('7', HeldKeys.Ctrl | HeldKeys.Alt, "ctrl+alt+7")]
    [InlineData(0xBB, HeldKeys.Ctrl, "ctrl+plus")]
    [InlineData(0xBA, HeldKeys.Alt, "alt+ü")]
    [InlineData(0x20, HeldKeys.Ctrl, "ctrl+space")]
    [InlineData(0x60, HeldKeys.Ctrl, "ctrl+0")]
    public void KeysThatWriteNothingGoAsChords(int key, HeldKeys held, string keys)
    {
        Assert.Equal(Sent(keys), Key(key, held));
        Assert.Equal(Sent(keys, true), Key(key, held, isRepeat: true));
    }

    [Theory]
    [InlineData('A', HeldKeys.None)]
    [InlineData('A', HeldKeys.Shift)]
    [InlineData(0x20, HeldKeys.Shift)]
    // Alt and the number pad, a modifier alone, and a key that an input method has taken.
    [InlineData(0x60, HeldKeys.Alt)]
    [InlineData(0x11, HeldKeys.Ctrl)]
    [InlineData(0xE5, HeldKeys.None)]
    [InlineData('D', HeldKeys.Win)]
    [InlineData(0x25, HeldKeys.Win | HeldKeys.Ctrl)]
    public void WhatWritesOrIsForWindowsPasses(int key, HeldKeys held) => Assert.Equal(KeyMeaning.Pass, Key(key, held).Meaning);

    [Fact]
    public void AltGrWrites()
    {
        Assert.Equal(KeyMeaning.Pass, Key('Q', HeldKeys.Ctrl | HeldKeys.Alt, isAltGr: true).Meaning);
        Assert.Equal(Sent("ctrl+alt+q"), Key('Q', HeldKeys.Ctrl | HeldKeys.Alt));
        Assert.Equal(KeyMeaning.HandBack, Key(0x24, HeldKeys.Ctrl | HeldKeys.Alt).Meaning);
    }

    [Theory]
    [InlineData('C', HeldKeys.Ctrl)]
    [InlineData('X', HeldKeys.Ctrl)]
    [InlineData(0x2D, HeldKeys.Ctrl)]
    [InlineData(0x2E, HeldKeys.Shift)]
    public void PastingTakesWhatWasCopiedLast(int copy, HeldKeys held)
    {
        Assert.Equal(KeyMeaning.PasteOwn, Key('V', HeldKeys.Ctrl).Meaning);
        Assert.Equal(KeyMeaning.Ignore, Key('V', HeldKeys.Ctrl, isRepeat: true).Meaning);
        Key(copy, held);
        Assert.Equal(Sent("ctrl+v"), Key('V', HeldKeys.Ctrl));
        Assert.Equal(Sent("shift+insert"), Key(0x2D, HeldKeys.Shift));
        // The user copies something on their own desktop.
        clipboard++;
        Assert.Equal(KeyMeaning.PasteOwn, Key(0x2D, HeldKeys.Shift).Meaning);
        Assert.Equal(KeyMeaning.PasteOwn, Key('V', HeldKeys.Ctrl | HeldKeys.Shift).Meaning);
        Assert.Equal(Sent("ctrl+alt+v"), Key('V', HeldKeys.Ctrl | HeldKeys.Alt));
    }

    [Fact]
    public void PastingTakesWhatAMenuThereCopied()
    {
        // What was copied before the user took over doesn't count.
        mapper.Copies(3);
        Assert.Equal(KeyMeaning.PasteOwn, Key('V', HeldKeys.Ctrl).Meaning);
        mapper.Copies(4);
        Assert.Equal(Sent("ctrl+v"), Key('V', HeldKeys.Ctrl));
        clipboard++;
        mapper.Copies(4);
        Assert.Equal(KeyMeaning.PasteOwn, Key('V', HeldKeys.Ctrl).Meaning);
    }

    [Fact]
    public void TextComesWithoutWhatKeysHaveSaid()
    {
        Assert.Equal(new("漢字é"), mapper.Text("漢字é"));
        Assert.Equal(new("ab"), mapper.Text("a\r\b\u001bb"));
        Assert.Null(mapper.Text("\r"));
        Assert.Null(mapper.Text(""));
        // An emoji in two halves, and a half that stays alone.
        Assert.Null(mapper.Text("\ud83d"));
        Assert.Equal(new("\ud83d\ude00"), mapper.Text("\ude00"));
        Assert.Null(mapper.Text("\ud83d"));
        Assert.Equal(new("x"), mapper.Text("x"));
    }

    [Fact]
    public void WindowsIsAskedForItsKeyboard() =>
        Assert.Equal(Sent("ctrl+space"), InputMapper.ForWindows(mapper.Limits).Key(0x20, HeldKeys.Ctrl, false, false));

    [Theory]
    [InlineData("", 4)]
    [InlineData("abcdefghij", 4, "abcd", "efgh", "ij")]
    // A thumb with a skin colour, a family, a letter with an accent of its own, and a line break.
    [InlineData("abc👍🏽d", 4, "abc", "👍🏽", "d")]
    [InlineData("ab👨‍👩‍👧cd", 8, "ab", "👨‍👩‍👧", "cd")]
    [InlineData("abce\u0301f", 4, "abc", "e\u0301f")]
    [InlineData("abc\r\nd", 4, "abc", "\r\nd")]
    [InlineData("a👍👍👍", 4, "a👍", "👍👍")]
    public void PiecesEndBetweenCharacters(string text, int most, params string[] pieces) => Assert.Equal(pieces, TextPieces.Cut(text, most));

    [Fact]
    public void EveryPieceIsShortAndNothingIsLost()
    {
        var text = string.Concat(Enumerable.Repeat("Grüße 👨‍👩‍👧\r\n", 5000)) + "e" + new string('\u0301', 5000) + string.Concat(Enumerable.Repeat("👍", 5000));
        var pieces = TextPieces.Cut(text).ToArray();
        Assert.Equal(text, string.Concat(pieces));
        Assert.All(pieces, piece => Assert.True(piece.Length is > 0 and <= 2000 && !char.IsHighSurrogate(piece[^1])));
    }
}
