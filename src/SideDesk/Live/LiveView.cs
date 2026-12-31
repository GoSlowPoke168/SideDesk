using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using SideDesk.Core;
using Windows.Foundation;

namespace SideDesk.Live;

/// <summary>An agent's screen, live. Windows draws the picture itself, above all XAML in the same window.</summary>
public sealed partial class LiveView : Canvas
{
    const double RingWidth = 2;

    // Takes the pointer a little outside the picture too, where the edges of the agent's windows are easier to grab.
    readonly Border _around = new() { Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent), Visibility = Visibility.Collapsed };
    readonly Border _frame = new() { BorderThickness = new(1) };
    readonly Border _ring = new() { BorderThickness = new(RingWidth), Visibility = Visibility.Collapsed };
    readonly Image _still = new() { Stretch = Stretch.Fill, Visibility = Visibility.Collapsed };

    nint _window;
    PointerShape _shape;
    PointerOverlay? _pointer;
    Thumbnail? _current, _previous;
    PixelRect _from, _shown, _target;
    POINT _contentAt;
    PointerSpot? _spotFrom, _spot;
    double _moveStart, _fadeStart, _spotStart;
    bool _moving, _fading, _gliding, _smoothNext, _suspended, _hidden, _inControl, _ticking;

    public LiveView()
    {
        Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent);
        Children.Add(_around);
        Children.Add(_frame);
        Children.Add(_still);
        Children.Add(_ring);
        _frame.Style = (Style)Application.Current.Resources["PictureFrame"];
        _ring.Style = (Style)Application.Current.Resources["ControlRing"];
        LayoutUpdated += Follow;
    }

    /// <summary>The picture inside this control, in its own coordinates.</summary>
    public Rect Picture { get; private set; }

    /// <summary>Outlines the picture and leaves the pointer to the user's own.</summary>
    public bool InControl
    {
        get => _inControl;
        set { _inControl = value; if (!value) Shape = PointerShape.Arrow; _ring.Visibility = _around.Visibility = value ? Visibility.Visible : Visibility.Collapsed; PlacePointer(); }
    }

    /// <summary>What the user's pointer looks like over the picture while they have control.</summary>
    public PointerShape Shape
    {
        set { if (value != _shape) ProtectedCursor = PointerCursor.For(_shape = value); }
    }

    /// <summary>Set while the window is minimized or hidden.</summary>
    public bool Hidden
    {
        get => _hidden;
        set { if (value == _hidden) return; _hidden = value; Draw(); PlacePointer(); }
    }

    public void Attach(nint window)
    {
        _window = window;
        _pointer = new(window);
    }

    /// <summary>The size of the agent's screen in its own pixels.</summary>
    public (int Width, int Height)? Screen => _current is { Tile: var tile } ? (tile.Width, tile.Height) : null;

    public void Show(nint source, Tile tile, PointerSpot? pointer)
    {
        if (_current is null || _current.Source != source || _current.Tile != tile)
        {
            var next = Thumbnail.Create(_window, source, tile);
            _previous?.Dispose();
            _previous = _current?.Source == source && next is not null ? _current : null;
            if (_previous is null) _current?.Dispose();
            _current = next;
            _fading = _previous is not null && Motion.On && !_suspended;
            _fadeStart = Motion.Now;
            if (!_fading) EndFade();
            _spot = null;
        }
        MovePointer(pointer);
        Draw();
        Tick();
    }

    public void Clear()
    {
        EndFade();
        _current?.Dispose();
        _current = null;
        _spot = null;
        _pointer?.Hide();
        InControl = false;
        _still.Visibility = Visibility.Collapsed;
        _still.Source = null;
    }

    /// <summary>The next change of size or place glides instead of jumping.</summary>
    public void SmoothNext() => _smoothNext = Motion.On && _target.Width > 0;

    /// <summary>The picture grows from this place in the window when it is next laid out.</summary>
    public void GrowFrom(PixelRect place)
    {
        if (!Motion.On || place.Width == 0) return;
        (_shown, _target, _moving, _smoothNext) = (place, default, false, true);
    }

    /// <summary>Swaps the live picture for a still one, so that a dialog can be seen above it.</summary>
    public async Task SuspendAsync(byte[]? still)
    {
        if (still is not null)
        {
            var image = new BitmapImage();
            using var stream = new MemoryStream(still).AsRandomAccessStream();
            await image.SetSourceAsync(stream);
            _still.Source = image;
            _still.Visibility = Visibility.Visible;
            await NextFrameAsync();
        }
        _suspended = true;
        Draw();
    }

    public async Task ResumeAsync()
    {
        _suspended = false;
        Draw();
        await NextFrameAsync();
        _still.Visibility = Visibility.Collapsed;
        _still.Source = null;
    }

    public void PlacePointer()
    {
        if (_pointer is null) return;
        if (_spot is not { } to || _current is null || _suspended || _hidden || _inControl || _shown.Width == 0) { _pointer.Hide(); return; }
        var t = _gliding && _spotFrom is not null ? Motion.EaseOut(Progress(_spotStart)) : 1;
        var from = _spotFrom ?? to;
        var scale = _shown.Width / (double)_current.Tile.Width;
        var x = _contentAt.X + _shown.X + (from.X + (to.X - from.X) * t) * scale;
        var y = _contentAt.Y + _shown.Y + (from.Y + (to.Y - from.Y) * t) * scale;
        _pointer.Show((int)Math.Round(x), (int)Math.Round(y), (int)Math.Round(Math.Clamp(38 * _shown.Width / 1440.0, 16 * PixelScale, 32 * PixelScale)));
    }

    public void Detach()
    {
        LayoutUpdated -= Follow;
        Clear();
        _pointer?.Dispose();
        _pointer = null;
    }

    double PixelScale => XamlRoot?.RasterizationScale ?? 1;

    void MovePointer(PointerSpot? pointer)
    {
        if (pointer == _spot) return;
        _spotFrom = _spot;
        _spot = pointer;
        _spotStart = Motion.Now;
        _gliding = Motion.On && _spotFrom is not null && _spot is not null;
        PlacePointer();
    }

    void Follow(object? sender, object e)
    {
        if (XamlRoot is null || ActualWidth <= 0 || ActualHeight <= 0) return;
        var origin = TransformToVisual(null).TransformPoint(default);
        var next = Fit.Picture(origin.X, origin.Y, ActualWidth, ActualHeight, PixelScale);
        var contentAt = ContentOrigin(_window, XamlRoot);
        if (next == _target && contentAt == _contentAt) return;
        _contentAt = contentAt;
        _from = _shown;
        _target = next;
        if (_smoothNext) { _smoothNext = false; _moving = true; _moveStart = Motion.Now; Tick(); }
        else if (!_moving) Place(next);
    }

    /// <summary>Where XAML's content starts inside the window: one pixel down, except when maximized.</summary>
    internal static POINT ContentOrigin(nint handle, XamlRoot root)
    {
        var window = new POINT();
        Native.ClientToScreen(handle, ref window);
        var content = root.CoordinateConverter.ConvertLocalToScreen(new Point());
        return new() { X = content.X - window.X, Y = content.Y - window.Y };
    }

    void Place(PixelRect at)
    {
        _shown = at;
        var origin = TransformToVisual(null).TransformPoint(default);
        Picture = new(at.X / PixelScale - origin.X, at.Y / PixelScale - origin.Y, at.Width / PixelScale, at.Height / PixelScale);
        Set(_frame, Picture, 0);
        Set(_still, Picture, 0);
        Set(_ring, Picture, RingWidth);
        Set(_around, Picture, Input.InputMapper.Reach);
        Draw();
        PlacePointer();

        static void Set(FrameworkElement e, Rect r, double outset)
        {
            SetLeft(e, r.X - outset);
            SetTop(e, r.Y - outset);
            e.Width = r.Width + 2 * outset;
            e.Height = r.Height + 2 * outset;
        }
    }

    void Draw()
    {
        var visible = !_suspended && !_hidden;
        var at = _shown with { X = _shown.X + _contentAt.X, Y = _shown.Y + _contentAt.Y };
        _previous?.Place(at, 1, visible);
        if (_current?.Place(at, _fading ? Motion.EaseOut(Progress(_fadeStart)) : 1, visible) == false)
        {
            // Gone with its source window; the next Show registers the new one.
            _current.Dispose();
            _current = null;
        }
        if (!visible || _current is null) _pointer?.Hide();
    }

    void EndFade()
    {
        _fading = false;
        _previous?.Dispose();
        _previous = null;
    }

    static double Progress(double start) => Math.Min(1, (Motion.Now - start) / Motion.Duration.TotalMilliseconds);

    void Tick()
    {
        if (_ticking || !(_moving || _fading || _gliding)) return;
        _ticking = true;
        CompositionTarget.Rendering += OnFrame;
    }

    void OnFrame(object? sender, object e)
    {
        if (_moving)
        {
            var t = Progress(_moveStart);
            _moving = t < 1;
            Place(PixelRect.Between(_from, _target, Motion.EaseOut(t)));
        }
        if (_fading)
        {
            if (Progress(_fadeStart) >= 1) EndFade();
            Draw();
        }
        if (_gliding)
        {
            PlacePointer();
            _gliding = Progress(_spotStart) < 1;
        }
        if (_moving || _fading || _gliding) return;
        _ticking = false;
        CompositionTarget.Rendering -= OnFrame;
    }

    static Task NextFrameAsync()
    {
        var done = new TaskCompletionSource();
        var frames = 0;
        void Next(object? s, object e)
        {
            if (++frames < 2) return;
            CompositionTarget.Rendering -= Next;
            done.SetResult();
        }
        CompositionTarget.Rendering += Next;
        return done.Task;
    }
}
