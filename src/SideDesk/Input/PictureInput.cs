using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using SideDesk.Core;
using SideDesk.Live;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;
using Windows.UI.Core;

namespace SideDesk.Input;

/// <summary>While the user has control, sends what they do over the picture to the agent's screen. Typing goes through a
/// text box that nobody sees. The emoji panel, dictation and languages like Japanese need one.</summary>
sealed class PictureInput
{
    readonly LiveView _view;
    readonly TextBox _box;
    readonly Action<UserInput> _send;
    readonly Action _handBack;
    readonly Func<bool> _windowActive;
    readonly Microsoft.UI.Dispatching.DispatcherQueueTimer _hold;
    InputMapper _mapper = InputMapper.ForWindows(Limits());
    /// <summary>What <see cref="InputMapper.CopiedOnDesk"/> was on each desktop, since a dialog turns the input off for a while.</summary>
    readonly Dictionary<string, uint?> _copied = [];
    string _at = "";
    string _pressed = "left";
    bool _on, _composing;

    public PictureInput(LiveView view, TextBox box, Action<UserInput> send, Action handBack, Func<bool> windowActive)
    {
        (_view, _box, _send, _handBack, _windowActive) = (view, box, send, handBack, windowActive);
        _hold = view.DispatcherQueue.CreateTimer();
        _hold.Interval = TimeSpan.FromMilliseconds(50);
        _hold.Tick += (_, _) => { if (_mapper.IsPressed) Send(_mapper.Tick()); else _hold.Stop(); };
        view.PointerPressed += OnPressed;
        view.PointerMoved += OnMoved;
        view.PointerReleased += OnReleased;
        // It also comes after each release, when the next press can still make it a double click.
        view.PointerCaptureLost += (_, _) => { if (_mapper.IsPressed) Release(); };
        view.PointerWheelChanged += OnWheel;
        box.PreviewKeyDown += OnKeyDown;
        box.PreviewKeyUp += (_, e) => e.Handled = _on && e.Key is VirtualKey.Menu or VirtualKey.F10;
        box.TextCompositionStarted += (_, _) => _composing = true;
        box.TextCompositionEnded += (_, _) => { _composing = false; box.DispatcherQueue.TryEnqueue(SendTyped); };
        // Not TextChanged: Windows does not raise that for a box that is never drawn.
        box.TextChanging += (_, _) => box.DispatcherQueue.TryEnqueue(SendTyped);
        box.Paste += (_, e) => { e.Handled = true; Paste(); };
        box.LostFocus += (_, _) => Release();
    }

    /// <summary>The desktop that gets the input from the next time it is turned on.</summary>
    public string Desk { get; set; } = "";

    public bool On
    {
        get => _on;
        set
        {
            if (value == _on) return;
            Release();
            if (_on) _copied[_at] = _mapper.CopiedOnDesk;
            _on = value;
            if (value)
            {
                _at = Desk;
                _mapper = InputMapper.ForWindows(Limits());
                _mapper.CopiedOnDesk = _copied.GetValueOrDefault(_at);
            }
            _box.Text = "";
            Focus();
        }
    }

    /// <summary>How often something has been copied on the desktop, with every new state of it.</summary>
    public void Copies(long count) { if (_on) _mapper.Copies(count); }

    /// <summary>Gives the keyboard to the picture. Focusing an element of a window in the background would bring that window
    /// to the front, over what the user is doing.</summary>
    public void Focus()
    {
        if (!_windowActive()) return;
        _box.IsTabStop = _on;
        if (_on) _box.Focus(FocusState.Programmatic);
    }

    public void Release() => Send(_mapper.Lose());

    void Send(params UserInput?[] inputs)
    {
        if (!_on) return;
        foreach (var input in inputs) if (input is not null) _send(input);
    }

    void OnPressed(object sender, PointerRoutedEventArgs e)
    {
        if (!_on) return;
        Focus();
        var point = e.GetCurrentPoint(_view);
        var p = point.Properties;
        // The desk has no Back and Forward buttons.
        if ((p.IsLeftButtonPressed ? "left" : p.IsRightButtonPressed ? "right" : p.IsMiddleButtonPressed ? "middle" : null) is not { } button) return;
        _mapper.Picture = Picture();
        if (_mapper.DeskPoint(point.Position.X, point.Position.Y) is null) return;
        e.Handled = true;
        SendTyped();
        _view.CapturePointer(e.Pointer);
        Send(_mapper.Down(point.Position.X, point.Position.Y, button, HeldBy(e.KeyModifiers), point.PointerDeviceType == PointerDeviceType.Touch));
        _pressed = button;
        _hold.Start();
        // The input method opens its list next to the text box, so the box goes where the user is typing.
        _box.Margin = new(Math.Clamp(point.Position.X, 0, _view.ActualWidth - _box.Width), Math.Clamp(point.Position.Y, 0, _view.ActualHeight - _box.Height), 0, 0);
    }

    void OnMoved(object sender, PointerRoutedEventArgs e)
    {
        if (!_on) return;
        var at = e.GetCurrentPoint(_view).Position;
        _mapper.Picture = Picture();
        Send(_mapper.Move(at.X, at.Y));
    }

    void OnReleased(object sender, PointerRoutedEventArgs e)
    {
        if (!_on) return;
        var at = e.GetCurrentPoint(_view).Position;
        Send(_mapper.Up(at.X, at.Y, _pressed));
        _view.ReleasePointerCapture(e.Pointer);
    }

    void OnWheel(object sender, PointerRoutedEventArgs e)
    {
        if (!_on) return;
        var point = e.GetCurrentPoint(_view);
        _mapper.Picture = Picture();
        if (_mapper.DeskPoint(point.Position.X, point.Position.Y) is null) return;
        e.Handled = true;
        Send(_mapper.Wheel(point.Position.X, point.Position.Y, point.Properties.MouseWheelDelta, point.Properties.IsHorizontalMouseWheel, HeldBy(e.KeyModifiers)));
    }

    void OnKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (!_on || _composing) return;
        SendTyped();
        var held = (Down(VirtualKey.Control) ? HeldKeys.Ctrl : 0) | (Down(VirtualKey.Shift) ? HeldKeys.Shift : 0) | (Down(VirtualKey.Menu) ? HeldKeys.Alt : 0)
            | (Down(VirtualKey.LeftWindows) || Down(VirtualKey.RightWindows) ? HeldKeys.Win : 0);
        var isAltGr = held.HasFlag(HeldKeys.Ctrl) && Down(VirtualKey.RightMenu);
        var (meaning, input) = _mapper.Key((int)e.Key, held, isAltGr, e.KeyStatus.WasKeyDown);
        e.Handled = meaning != KeyMeaning.Pass || e.Key == VirtualKey.Menu;
        Send(input);
        if (meaning == KeyMeaning.PasteOwn) Paste();
        if (meaning == KeyMeaning.HandBack) _handBack();
    }

    void SendTyped()
    {
        if (_composing || _box.Text.Length == 0) return;
        var text = _box.Text;
        _box.Text = "";
        Send(_mapper.Text(text));
    }

    async void Paste()
    {
        try
        {
            var content = Clipboard.GetContent();
            if (content.Contains(StandardDataFormats.Text) && await content.GetTextAsync() is { Length: > 0 } text) Send(new UserInput.Text(text));
        }
        catch (Exception e) when (e is System.Runtime.InteropServices.COMException or UnauthorizedAccessException)
        {
            // Another app has the clipboard open; the user can press Ctrl+V again.
        }
    }

    PicturePlace Picture()
    {
        var at = _view.Picture;
        return _view.Screen is { } screen ? new(at.X, at.Y, at.Width, at.Height, screen.Width, screen.Height) : default;
    }

    /// <summary>In the view's own unit, which is that of a screen without scaling.</summary>
    static InputLimits Limits()
    {
        double Metric(int index) => Native.GetSystemMetricsForDpi(index, 96);
        return new(Metric(68), Metric(69), Metric(36), Metric(37), TimeSpan.FromMilliseconds(Native.GetDoubleClickTime()));
    }

    static HeldKeys HeldBy(VirtualKeyModifiers m) =>
        (m.HasFlag(VirtualKeyModifiers.Control) ? HeldKeys.Ctrl : 0) | (m.HasFlag(VirtualKeyModifiers.Shift) ? HeldKeys.Shift : 0) | (m.HasFlag(VirtualKeyModifiers.Menu) ? HeldKeys.Alt : 0);

    static bool Down(VirtualKey key) => InputKeyboardSource.GetKeyStateForCurrentThread(key).HasFlag(CoreVirtualKeyStates.Down);
}
