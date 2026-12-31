using Microsoft.UI.Input;
using SideDesk.Core;

namespace SideDesk.Live;

static class PointerCursor
{
    static readonly Dictionary<PointerShape, InputCursor> Made = [];

    public static InputCursor For(PointerShape shape)
    {
        if (!Made.TryGetValue(shape, out var cursor)) Made[shape] = cursor = InputSystemCursor.Create(Kind(shape));
        return cursor;
    }

    static InputSystemCursorShape Kind(PointerShape shape) => shape switch
    {
        PointerShape.Text => InputSystemCursorShape.IBeam,
        PointerShape.Hand => InputSystemCursorShape.Hand,
        PointerShape.SizeWE => InputSystemCursorShape.SizeWestEast,
        PointerShape.SizeNS => InputSystemCursorShape.SizeNorthSouth,
        PointerShape.SizeNWSE => InputSystemCursorShape.SizeNorthwestSoutheast,
        PointerShape.SizeNESW => InputSystemCursorShape.SizeNortheastSouthwest,
        PointerShape.Move => InputSystemCursorShape.SizeAll,
        PointerShape.Wait => InputSystemCursorShape.Wait,
        PointerShape.Busy => InputSystemCursorShape.AppStarting,
        PointerShape.Cross => InputSystemCursorShape.Cross,
        PointerShape.No => InputSystemCursorShape.UniversalNo,
        PointerShape.Help => InputSystemCursorShape.Help,
        PointerShape.Up => InputSystemCursorShape.UpArrow,
        _ => InputSystemCursorShape.Arrow,
    };
}
