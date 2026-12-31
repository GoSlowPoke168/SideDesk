using System.Runtime.InteropServices;
using Microsoft.UI.Input;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using SideDesk.Core;
using Windows.Foundation;
using Windows.Graphics;

namespace SideDesk;

/// <summary>A small picture of one agent's screen that stays above other windows.</summary>
public sealed partial class MiniWindow : Window
{
    const double BarHeight = 40, FirstWidth = 340, MinWidth = 260, DragThreshold = 6;
    const uint SizingMessage = 0x214, ButtonDownOnCaption = 0xA1;
    const nint Caption = 2;

    readonly Workspace _work;
    readonly WindowMemory _memory;
    readonly nint _handle;
    readonly SubclassProc _keepShape;
    readonly OverlappedPresenter _presenter;
    Point? _pressed;
    RectInt32 _freed;
    bool _first, _left;

    internal MiniWindow(Workspace work, WindowMemory memory, string key)
    {
        InitializeComponent();
        (_work, _memory, Key) = (work, memory, key);
        _handle = WinRT.Interop.WindowNative.GetWindowHandle(this);
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(Bar);
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Collapsed;
        AppWindow.IsShownInSwitchers = false;
        _presenter = (OverlappedPresenter)AppWindow.Presenter;
        _presenter.IsAlwaysOnTop = true;
        _presenter.IsMaximizable = _presenter.IsMinimizable = false;

        _keepShape = KeepShape;
        Native.SetWindowSubclass(_handle, _keepShape, 1, 0);
        Live.Attach(_handle);
        Bar.LayoutUpdated += FreeButtons;
        AppWindow.Changed += (_, e) => { if (e.DidPositionChange) Live.PlacePointer(); };
        AppWindow.Closing += (_, _) => Leave();
        _work.Changed += Render;
        Render();
    }

    public event Action? OpenWanted;

    /// <summary>The agent it shows has gone.</summary>
    public event Action? Missing;

    /// <summary>The agent it shows.</summary>
    public string Key { get; set; }

    public RectInt32 Place => new(AppWindow.Position.X, AppWindow.Position.Y, AppWindow.Size.Width, AppWindow.Size.Height);

    /// <summary>Appears without taking the keyboard from what the user is doing.</summary>
    /// <param name="beside">Its place next to others; null for the first one, which goes where the last one was.</param>
    public void Appear(RectInt32? beside)
    {
        _first = beside is null;
        var scale = Scale;
        _presenter.PreferredMinimumWidth = (int)(MinWidth * scale);
        var (frameX, frameY) = Frame();
        if ((beside ?? _memory.Read()) is { } place)
        {
            AppWindow.MoveAndResize(place);
            // On a screen with other scaling, Windows has just changed the size to match.
            AppWindow.MoveAndResize(place);
            _presenter.PreferredMinimumWidth = (int)(MinWidth * Scale);
        }
        else
        {
            var area = DisplayArea.Primary.WorkArea;
            var width = (int)(FirstWidth * scale);
            var margin = (int)(24 * scale);
            AppWindow.MoveAndResize(new RectInt32(area.X + area.Width - width - frameX - margin, area.Y + margin, width + frameX, HeightFor(width) + frameY));
        }
        AppWindow.Show(false);
        _work.Engine.SetViewing(_handle, true);
    }

    AgentView? Agent() => _work.Agents.FirstOrDefault(a => a.Key == Key);

    void Render()
    {
        var agent = Agent();
        if (agent is null) { Missing?.Invoke(); if (_left) return; agent = Agent(); }
        Nobody.Visibility = agent is null ? Visibility.Visible : Visibility.Collapsed;
        Nobody.Text = _work.Snapshot.State switch
        {
            _ when _work.Snapshot.Systems.Any(s => s.State == DesktopState.On) => "No agents yet",
            DesktopState.WaitingForPassword => "Windows is asking you to sign in",
            DesktopState.Starting => "The desktop is starting",
            DesktopState.Failed => "The desktop isn't running",
            _ => "The desktops are off",
        };
        Dot.Visibility = agent is null ? Visibility.Collapsed : Visibility.Visible;
        Mark.Show(agent?.Tool, agent?.Name ?? "SideDesk");
        ToolTipService.SetToolTip(Mark, agent?.Name);
        Action.Text = agent?.State switch { null => "", AgentState.NeedsYou => "Needs you", _ when agent.Own => agent.Headline, AgentState.You => "You're in control", _ => agent.Detail };
        if (agent is null) { Live.Clear(); return; }
        Dot.Show(agent.State);
        Live.Show(_work.Snapshot.SourceOf(agent), agent.Tile, agent.State == AgentState.You ? null : agent.Pointer);
    }

    void Leave()
    {
        _left = true;
        if (_first) _memory.Write(Place);
        _work.Changed -= Render;
        Bar.LayoutUpdated -= FreeButtons;
        _work.Engine.SetViewing(_handle, false);
        Live.Detach();
    }

    void OnOpen(object sender, RoutedEventArgs e) => OpenWanted?.Invoke();

    void OnClose(object sender, RoutedEventArgs e) => Dismiss();

    public void Dismiss()
    {
        if (_left) return;
        Leave();
        Close();
    }

    // ---- a click on the picture opens the main window, a drag moves the mini view ----

    void OnPressed(object sender, PointerRoutedEventArgs e)
    {
        var point = e.GetCurrentPoint(Live);
        if (!point.Properties.IsLeftButtonPressed) return;
        _pressed = point.Position;
        Live.CapturePointer(e.Pointer);
    }

    void OnMoved(object sender, PointerRoutedEventArgs e)
    {
        var at = e.GetCurrentPoint(Live).Position;
        if (_pressed is not { } from || Math.Max(Math.Abs(at.X - from.X), Math.Abs(at.Y - from.Y)) < DragThreshold) return;
        _pressed = null;
        Live.ReleasePointerCapture(e.Pointer);
        Native.ReleaseCapture();
        Native.SendMessage(_handle, ButtonDownOnCaption, Caption, 0);
    }

    void OnReleased(object sender, PointerRoutedEventArgs e)
    {
        if (_pressed is null) return;
        _pressed = null;
        OpenWanted?.Invoke();
    }

    // ---- shape ----

    double Scale => Native.GetDpiForWindow(_handle) / 96.0;

    int HeightFor(int width) => (int)Math.Round(BarHeight * Scale) + (int)Math.Round(width / 1.6);

    (int X, int Y) Frame()
    {
        Native.GetWindowRect(_handle, out var outer);
        Native.GetClientRect(_handle, out var inner);
        return (outer.Right - outer.Left - inner.Right, outer.Bottom - outer.Top - inner.Bottom);
    }

    nint KeepShape(nint window, uint message, nint wParam, nint lParam, nuint id, nuint data)
    {
        if (message != SizingMessage) return Native.DefSubclassProc(window, message, wParam, lParam);
        var r = Marshal.PtrToStructure<RECT>(lParam);
        var (frameX, frameY) = Frame();
        // Dragging the top or bottom edge sets the width from the height; every other edge the other way round.
        var upright = wParam is 3 or 6;
        if (upright) r.Right = r.Left + Math.Max((int)(MinWidth * Scale), frameX + (int)Math.Round((r.Bottom - r.Top - frameY - BarHeight * Scale) * 1.6));
        if (!upright || r.Right - r.Left == (int)(MinWidth * Scale))
        {
            var height = frameY + HeightFor(r.Right - r.Left - frameX);
            if (wParam is 3 or 4 or 5) r.Top = r.Bottom - height; else r.Bottom = r.Top + height;
        }
        Marshal.StructureToPtr(r, lParam, false);
        return 1;
    }

    void FreeButtons(object? sender, object e)
    {
        if (Root.XamlRoot is null) return;
        var scale = Root.XamlRoot.RasterizationScale;
        var at = Buttons.TransformToVisual(null).TransformPoint(default);
        var area = new RectInt32((int)(at.X * scale), (int)(at.Y * scale), (int)(Buttons.ActualWidth * scale), (int)(Buttons.ActualHeight * scale));
        if (area == _freed) return;
        _freed = area;
        InputNonClientPointerSource.GetForWindowId(AppWindow.Id).SetRegionRects(NonClientRegionKind.Passthrough, [area]);
    }
}
