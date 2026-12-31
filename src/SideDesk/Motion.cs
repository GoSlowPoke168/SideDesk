using System.Diagnostics;
using System.Numerics;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Hosting;
using Windows.UI.ViewManagement;

namespace SideDesk;

static class Motion
{
    public static readonly TimeSpan Duration = TimeSpan.FromMilliseconds(167);
    static readonly UISettings Settings = new();

    /// <summary>Follows Windows' "Animation effects" setting.</summary>
    public static bool On => Settings.AnimationsEnabled;

    public static double Now => Stopwatch.GetElapsedTime(0).TotalMilliseconds;

    public static double EaseOut(double t) => 1 - Math.Pow(1 - Math.Clamp(t, 0, 1), 3);

    /// <summary>Fades an element in while it settles into place.</summary>
    public static void Enter(UIElement element, float fromX = 0, float fromY = 0)
    {
        if (!On) return;
        ElementCompositionPreview.SetIsTranslationEnabled(element, true);
        var visual = ElementCompositionPreview.GetElementVisual(element);
        var c = visual.Compositor;
        var ease = c.CreateCubicBezierEasingFunction(new Vector2(0.1f, 0.9f), new Vector2(0.2f, 1));
        var fade = c.CreateScalarKeyFrameAnimation();
        fade.InsertKeyFrame(0, 0);
        fade.InsertKeyFrame(1, 1, ease);
        fade.Duration = Duration;
        var slide = c.CreateVector3KeyFrameAnimation();
        slide.InsertKeyFrame(0, new Vector3(fromX, fromY, 0));
        slide.InsertKeyFrame(1, Vector3.Zero, ease);
        slide.Duration = Duration;
        visual.StartAnimation("Opacity", fade);
        visual.StartAnimation("Translation", slide);
    }
}
