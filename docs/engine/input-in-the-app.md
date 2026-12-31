# From the user's hand to a desk

The app shows a desk as a picture that can be scaled to any size. While the user has control, `InputMapper` turns what they do over it into `UserInput`, which the app sends as `workplace.input`. It is a plain C# class without any UI types, in the namespace `SideDesk.Input`, tested by itself.

## What it is given

`PictureInput` calls it with pointer events (position in the view, the pixel of the desk below it, button, modifiers, whether it is a finger), wheel events (Windows' delta, sideways or not), key events (virtual key, modifiers, AltGr, repeat) and text from the text input system. It also asks: is a button down, does this shortcut copy, where on the desk is this point.

## What it makes

```csharp
public abstract record UserInput
{
    public sealed record Down(int X, int Y, string Button, string? Modifiers = null) : UserInput;
    public sealed record Move(int X, int Y) : UserInput;
    public sealed record Up(int X, int Y, string Button) : UserInput;
    public sealed record Click(int X, int Y, string Button, int Count, string? Modifiers) : UserInput;
    public sealed record Wheel(int X, int Y, string Direction, int Amount, string? Modifiers = null) : UserInput;
    public sealed record Key(string Keys, bool IsRepeat = false) : UserInput;
    public sealed record Text(string Value) : UserInput;
}
```

- `Click` is over in one step; between `Down` and `Up` the desk keeps its turn at the real mouse, and agents wait. So a press that ends where it began should become a `Click`, and one that moves or lasts must become a live drag soon enough to feel direct (selecting text, a scroll bar's arrow that repeats while held, resizing).
- A hand shakes, a finger more than a mouse. Windows has numbers for that (`SM_CXDRAG`, `SM_CXDOUBLECLK`, `GetDoubleClickTime`); they are in pixels of the *view*, while the picture is often scaled down, so a small movement there is a large one on the desk. A double click must work for somebody who isn't perfectly still, and must land on what the first click hit. A third click on the same spot selects a paragraph in many programs.
- When control or the pointer is lost, no button stays down on the desk. Moves arrive much more often than the desk needs: the same pixel twice says nothing.
- A touchpad sends many small wheel deltas that must add up to whole notches, without a leftover that works against a change of direction.
- Keys that make a character go as text, so that every layout, AltGr and input methods for Chinese, Japanese and Korean work as they do locally. Everything else goes as a chord with the names in `desktops.md`. Ctrl+V pastes the *user's* clipboard, unless the last thing copied was copied on the desk: `copies` in `workplace.layers` has gone up since, whether by a shortcut, a menu or a page's button. Ctrl+Alt+Home hands control back. Modifiers alone say nothing.
- The window edge of a maximized program is one pixel wide. A few pixels around the picture count as its edge, so that it can be reached, and a drag goes on wherever the pointer is.

## Long texts

A pasted text can be long. The app sends it in pieces of at most 500 characters (`char`), one after another, so that handing back works in between. A piece never ends inside a character, also not one that is made of several code points, such as an emoji with a skin colour. This is a small function of its own, used where the app turns `UserInput.Text` into messages.
