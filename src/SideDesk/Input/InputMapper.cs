using System.Runtime.InteropServices;
using SideDesk.Core;

namespace SideDesk.Input;

/// <summary>The modifiers that are held, with the values of WPF's ModifierKeys.</summary>
[Flags]
public enum HeldKeys
{
    None = 0,
    Alt = 1,
    Ctrl = 2,
    Shift = 4,
    Win = 8,
}

/// <summary>What Windows says about hands, in the unit of the view: SM_CXDRAG, SM_CYDRAG, SM_CXDOUBLECLK, SM_CYDOUBLECLK and
/// GetDoubleClickTime. It has no number for how far a finger rolls while it taps.</summary>
public sealed record InputLimits(
    double DragWidth, double DragHeight, double DoubleClickWidth, double DoubleClickHeight, TimeSpan DoubleClickTime, double FingerSlack = 10);

/// <summary>Where the picture of the desk lies in the view, and how many pixels the desk has.</summary>
public readonly record struct PicturePlace(double Left, double Top, double Width, double Height, int DeskWidth, int DeskHeight);

public enum KeyMeaning
{
    /// <summary>Windows has to get the key: it isn't for the desk, or its text will follow.</summary>
    Pass,
    Send,
    /// <summary>The text of the user's own clipboard is to be sent.</summary>
    PasteOwn,
    HandBack,
    /// <summary>Nothing is to be done, also not by Windows.</summary>
    Ignore,
}

/// <param name="Input">What to send, only with <see cref="KeyMeaning.Send"/>.</param>
public readonly record struct KeyPress(KeyMeaning Meaning, UserInput.Key? Input = null);

/// <summary>Turns what the user does over the picture of a desk into input for it. Positions are those in the view.</summary>
/// <param name="clipboardNumber">Changes whenever something is copied on the user's side.</param>
/// <param name="characterOf">What a virtual key writes without modifiers, or 0.</param>
public sealed class InputMapper(InputLimits limits, Func<uint> clipboardNumber, Func<int, char> characterOf, TimeProvider? clock = null)
{
    /// <summary>Longer than a click usually takes, and short enough for a scroll arrow to feel direct.</summary>
    private static readonly TimeSpan Hold = TimeSpan.FromMilliseconds(200);
    /// <summary>The picture's edge reaches so far outward, since that of a window can be a single pixel.</summary>
    public const double Reach = 6;
    private const int Notch = 120;
    private const int MostNotches = 100;

    private sealed class Press
    {
        public required string Button;
        public required (double X, double Y) View;
        /// <summary>Where the first click on this spot was, in the view and on the desk.</summary>
        public required (double X, double Y) Spot;
        public required (int X, int Y) Desk;
        public required bool IsFinger;
        public required string? Modifiers;
        public required long Time;
        public int Count = 1;
        public bool IsLive, HasMoved;
    }

    private readonly TimeProvider clock = clock ?? TimeProvider.System;
    private Press? press;
    /// <summary>The last press, while another one can belong to it.</summary>
    private Press? last;
    /// <summary>Where the desk's pointer was sent last.</summary>
    private (int X, int Y)? sent;
    private int upward, rightward;

    private char half;
    private long? copies;

    public InputLimits Limits { get; set; } = limits;

    /// <summary>The number of the user's own clipboard when something was copied on the desk last.</summary>
    public uint? CopiedOnDesk { get; set; }

    public PicturePlace Picture { get; set; }

    /// <summary>Between a press and its release. Meanwhile <see cref="Tick"/> has to be called.</summary>
    public bool IsPressed => press is not null;

    /// <summary>With the clipboard and the keyboard of this session.</summary>
    public static InputMapper ForWindows(InputLimits limits) =>
        new(limits, GetClipboardSequenceNumber, key => (char)MapVirtualKey((uint)key, 2));

    /// <summary>The desk's pixel there. Null beside the picture, except while a button is down.</summary>
    public (int X, int Y)? DeskPoint(double x, double y)
    {
        var (left, top, width, height, deskWidth, deskHeight) = Picture;
        if (width <= 0 || height <= 0 || deskWidth <= 0 || deskHeight <= 0)
            return null;
        var isNear = x >= left - Reach && x < left + width + Reach && y >= top - Reach && y < top + height + Reach;
        if (!isNear && !IsPressed)
            return null;
        static int Pixel(double at, double size, int pixels) => (int)Math.Clamp(Math.Floor(at * pixels / size), 0, pixels - 1);
        return (Pixel(x - left, width, deskWidth), Pixel(y - top, height, deskHeight));
    }

    /// <param name="button">left, right or middle. Others do nothing.</param>
    public UserInput[] Down(double x, double y, string button, HeldKeys held, bool isFinger)
    {
        if (button is not ("left" or "right" or "middle"))
            return [];
        // The desk has one button at a time, so what was begun with another one ends here.
        UserInput[] ended = press is { } other ? End(other) : [];
        if (DeskPoint(x, y) is not { } desk)
            return ended;
        press = new()
        {
            Button = button, View = (x, y), Spot = (x, y), Desk = desk, IsFinger = isFinger, Modifiers = Names(held), Time = clock.GetTimestamp(),
        };
        if (last is { } first && first.Button == button && clock.GetElapsedTime(first.Time, press.Time) <= Limits.DoubleClickTime
            && IsStill(first.Spot, x, y, isFinger, Limits.DoubleClickWidth / 2, Limits.DoubleClickHeight / 2))
        {
            (press.Spot, press.Desk, press.Count) = (first.Spot, first.Desk, first.Count + 1);
        }
        last = press;
        return ended;
    }

    public UserInput[] Move(double x, double y)
    {
        if (DeskPoint(x, y) is not { } desk)
        {
            sent = null;
            return [];
        }
        if (press is { HasMoved: false } now)
        {
            if (IsStill(now.View, x, y, now.IsFinger, 0, 0))
                return [];
            now.HasMoved = true;
            last = null;
            return [.. BeLive(now), .. MoveTo(desk)];
        }
        return MoveTo(desk);
    }

    public UserInput[] Up(double x, double y, string button)
    {
        if (press is not { } now || now.Button != button)
            return [];
        // It can have moved since the last event.
        return [.. Move(x, y), .. End(now)];
    }

    /// <summary>Lets a press that lasts take effect. To be called about every 50 ms, or with every frame, while <see cref="IsPressed"/>.</summary>
    public UserInput[] Tick()
    {
        if (press is not { } now)
            return [];
        // A slow second click must still count together with the first, which it doesn't once it is live.
        var patience = now.Count == 2 ? Limits.DoubleClickTime : Hold;
        return clock.GetElapsedTime(now.Time) < patience ? [] : BeLive(now);
    }

    /// <summary>For when control, the focus or the capture of the pointer is lost. An unfinished click isn't done.</summary>
    public UserInput[] Lose()
    {
        var up = press is { IsLive: true } now ? End(now) : [];
        (press, last, sent) = (null, null, null);
        (upward, rightward, half) = (0, 0, '\0');
        return up;
    }

    /// <param name="delta">As Windows gives it: 120 for a notch, positive is up, or right when it is sideways.</param>
    public UserInput.Wheel? Wheel(double x, double y, int delta, bool isSideways, HeldKeys held)
    {
        if (DeskPoint(x, y) is not { } desk)
            return null;
        ref var sum = ref isSideways ? ref rightward : ref upward;
        // What is left of the other direction would swallow the beginning of this one.
        sum = Math.Sign(sum) == -Math.Sign(delta) ? delta : sum + delta;
        var notches = sum / Notch;
        sum %= Notch;
        if (notches == 0)
            return null;
        var direction = (isSideways, notches > 0) switch
        {
            (false, true) => "up",
            (false, false) => "down",
            (true, true) => "right",
            (true, false) => "left",
        };
        return new(desk.X, desk.Y, direction, Math.Min(Math.Abs(notches), MostNotches), Names(held));
    }

    /// <summary>Notices what was copied there with a menu or a page's button.</summary>
    /// <param name="count">The desk's number of copies, which only goes up.</param>
    public void Copies(long count)
    {
        if (count > copies)
            CopiedOnDesk = clipboardNumber();
        copies = count;
    }

    /// <param name="key">The virtual key.</param>
    /// <param name="isAltGr">Windows reports Ctrl and Alt for that key as well.</param>
    public KeyPress Key(int key, HeldKeys held, bool isAltGr, bool isRepeat)
    {
        var (ctrl, alt, shift) = (held.HasFlag(HeldKeys.Ctrl), held.HasFlag(HeldKeys.Alt), held.HasFlag(HeldKeys.Shift));
        // Shortcuts with the Windows key are for the user's own desktop.
        if (held.HasFlag(HeldKeys.Win))
            return default;
        var name = NameOf(key);
        if (name is null)
        {
            // Alt with digits of the number pad writes a character as well.
            var writes = isAltGr || !ctrl && (!alt || key is >= 0x60 and <= 0x69);
            name = writes ? null : CharacterOf(key);
            if (name is null)
                return default;
        }
        if (name == "home" && ctrl && alt)
            return new(KeyMeaning.HandBack);
        var pastes = name == "v" && ctrl && !alt || name == "insert" && shift && !ctrl && !alt;
        // One long text is enough, however long the key is held.
        if (pastes && CopiedOnDesk != clipboardNumber())
            return new(isRepeat ? KeyMeaning.Ignore : KeyMeaning.PasteOwn);
        if (name is "c" or "x" or "insert" && ctrl && !alt || name == "delete" && shift && !ctrl && !alt)
            CopiedOnDesk = clipboardNumber();
        return new(KeyMeaning.Send, new(Names(held) is { } names ? $"{names}+{name}" : name, isRepeat));
    }

    /// <summary>What the keyboard or an input method wrote. Null when there is nothing to send.</summary>
    public UserInput.Text? Text(string text)
    {
        // Some bring the two halves of an emoji one by one.
        if (half != '\0' && text.Length > 0 && char.IsLowSurrogate(text[0]))
            text = half + text;
        half = text.Length > 0 && char.IsHighSurrogate(text[^1]) ? text[^1] : '\0';
        if (half != '\0')
            text = text[..^1];
        // Enter, Tab, Backspace and Esc come as keys too.
        text = string.Concat(text.Where(c => !char.IsControl(c)));
        return text.Length > 0 ? new(text) : null;
    }

    private UserInput[] End(Press now)
    {
        // The engine keeps a click apart from those before it. After a double one, Windows has to count on, as for a real mouse.
        var down = now.Count > 2 ? BeLive(now) : [];
        var at = now.HasMoved && sent is { } moved ? moved : now.Desk;
        (press, sent) = (null, at);
        return now.IsLive
            ? [.. down, new UserInput.Up(at.X, at.Y, now.Button)]
            : [new UserInput.Click(at.X, at.Y, now.Button, now.Count, now.Modifiers)];
    }

    private UserInput[] BeLive(Press now)
    {
        if (now.IsLive)
            return [];
        now.IsLive = true;
        sent = now.Desk;
        return [new UserInput.Down(now.Desk.X, now.Desk.Y, now.Button, now.Modifiers)];
    }

    private UserInput[] MoveTo((int X, int Y) desk)
    {
        if (sent == desk)
            return [];
        sent = desk;
        return [new UserInput.Move(desk.X, desk.Y)];
    }

    /// <summary>Whether a hand that means to stay at a place can be here. At least as far as Windows doesn't speak of a drag.</summary>
    private bool IsStill((double X, double Y) place, double x, double y, bool isFinger, double width, double height)
    {
        var finger = isFinger ? Limits.FingerSlack : 0;
        return Math.Abs(x - place.X) <= Math.Max(finger, Math.Max(width, Limits.DragWidth))
            && Math.Abs(y - place.Y) <= Math.Max(finger, Math.Max(height, Limits.DragHeight));
    }

    /// <summary>Such as ctrl+shift. Null for none.</summary>
    private static string? Names(HeldKeys held)
    {
        (HeldKeys Key, string Name)[] all = [(HeldKeys.Ctrl, "ctrl"), (HeldKeys.Alt, "alt"), (HeldKeys.Shift, "shift")];
        var names = string.Join('+', all.Where(one => held.HasFlag(one.Key)).Select(one => one.Name));
        return names.Length > 0 ? names : null;
    }

    /// <summary>Of keys that don't write anything.</summary>
    private static string? NameOf(int key) => key switch
    {
        0x08 => "backspace",
        0x09 => "tab",
        0x0D => "enter",
        0x1B => "esc",
        0x21 => "pageup",
        0x22 => "pagedown",
        0x23 => "end",
        0x24 => "home",
        0x25 => "left",
        0x26 => "up",
        0x27 => "right",
        0x28 => "down",
        0x2D => "insert",
        0x2E => "delete",
        0x5D => "menu",
        >= 0x70 and <= 0x87 => $"f{key - 0x6F}",
        _ => null,
    };

    private string? CharacterOf(int key)
    {
        // These are the same on every keyboard, also on a Greek one.
        if (key is >= '0' and <= '9' or >= 'A' and <= 'Z')
            return char.ToLowerInvariant((char)key).ToString();
        return characterOf(key) switch
        {
            '+' => "plus",
            ' ' => "space",
            var c when char.IsControl(c) || char.IsWhiteSpace(c) => null,
            var c => char.ToLowerInvariant(c).ToString(),
        };
    }

    [DllImport("user32.dll")]
    private static extern uint GetClipboardSequenceNumber();

    [DllImport("user32.dll", EntryPoint = "MapVirtualKeyW")]
    private static extern uint MapVirtualKey(uint key, uint kind);
}
