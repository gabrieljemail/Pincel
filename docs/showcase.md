# Showcase app

`PincelShowcase` is one window that exercises the desktop features so they can be tried by hand. The source is
`src/showcase/main.cpp`.

```powershell
ninja
.\build\PincelShowcase.exe                       # looks for Inter.ttc in your Downloads folder
.\build\PincelShowcase.exe C:\Fonts\Inter.ttc    # or give a path
```

Without an `Inter.ttc` it uses the built-in font, which has only regular and bold, and says so on the page. Two readout
lines at the top show the scale, texture size, logical size, snap and shortcut settings, and the cursor the canvas wants.

## Sections

| Section | Try | Expect |
| --- | --- | --- |
| **Controls** | `UI scale -` / `+`; `Snap to whole scale` at 1.5x | The layout keeps its proportions and only changes sharpness; snapping drops to 1x with more room. Moving the window to another monitor changes the scale readout. |
| | `Smooth wheel` | On: a mouse wheel eases and a touchpad moves exactly. Off: wheel notches jump. |
| **State styles** | Hover and press the buttons | The first two grow a 1px border to 3px and the label does **not** move. The second uses the older `border_width:hover` spelling and darkens when pressed. The third changes padding and corner radius on hover, so it does move things. |
| **Font weights** | Read the nine lines | Each weight, 100-900, is a different face, plus two italic lines. |
| **Cursors** | Hover each box | The arrow changes to match the label, and the readout follows. The nested box shows inheritance and the deepest-wins rule. |
| **Text editing shortcuts** | Click in the box and use the keys listed on the page | Standard: Ctrl+A/C/V, Ctrl+Left/Right, Home/End. Switch `Shortcuts` to Mac and Ctrl stops working, while Alt+Left/Right moves by word. Turn on `Ctrl acts as Cmd` to try Cmd+C/V and Cmd+Left/Right on a keyboard with no Cmd key. |
| **Pixel font** | Toggle `Mono as a 10px pixel font`, ideally with snap on at 1.5x or 2x | The Mono lines become hard-edged blocks at 10, 20 and 30px. |

## Notes

- The shortcut and cursor behavior of a real Mac is not covered by running it on Windows; `Ctrl acts as Cmd` exercises the same
  code paths.
- GLFW has no grab-hand or busy cursor, so `grab` shows the move cursor.
- The notes app, `PincelExample`, is unchanged.
