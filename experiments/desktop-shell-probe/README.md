# Desktop shell probe

A throw-away probe for [`docs/work/6b.md`](../../docs/work/6b.md). It answers five questions that reading the sources of the libraries did not settle. It shows no window, sends no event to the system and measures no time.

```bash
cd experiments/desktop-shell-probe
cargo run --locked -- all page.png
```

One probe runs alone by its name: `input`, `access`, `surface`, `fonts` or `wake`. The application's activation policy is `Prohibited`, so it has no Dock icon and cannot become active.

**Run on 2026-12-27:** macOS 27.3, Apple silicon, debug build; `objc2` 0.6.5, `objc2-app-kit` 0.3.2, `accesskit` 0.25.2, `accesskit_macos` 0.27.2, all from `Cargo.lock`.

## Results

| Probe | Question | Observed |
|---|---|---|
| `input` | Do events made in this process reach a text view in a window that is never shown? | Yes. `window.sendEvent` reaches `keyDown:`. With a plain keyboard layout selected, `interpretKeyEvents` calls `insertText:` for a letter, and `moveLeft:` and `insertNewline:` for those keys. A menu item's ⌘Z runs through `performKeyEquivalent:` |
| `input` | Does a dead key compose there? | **No.** ⌥E gives an empty `insertText:`, and the next E stays a plain `e`. So this way does not test what composes |
| `access` | Does AccessKit work on a view of our own, and can its tree be read back without another process? | Yes. A text area of 6 UTF-16 units gives its selection and the strings and frames of ranges, also for `你好😀` and `e` with a combining accent. Pressing the button reaches our handler. Bounds go in as pixels and come back in points: a width of 32 reads as 16 at scale 2. `accessibilityValue` of the text area is `None`, since the probe sets no value on its node |
| `surface` | Does Core Animation show an `IOSurface` in the byte order of tiny-skia, with padded rows? | Yes. Pixel format `RGBA`, rows of 448 bytes for 100 visible pixels, `contentsRect` hides the padding. The root layer has `geometryFlipped`, as under a flipped view. There the first row in memory is at the top. Half opaque red, premultiplied, over white gives `[255, 127, 127, 255]` |
| `fonts` | Does Core Text give files that `deve-render` accepts? | Yes, for the system font, PingFang SC, Menlo and Apple Color Emoji, all as mapped files. `CTFontManagerCreateFontDescriptorsFromURL` also counts the named instances of a variable font (369 for `SFNS.ttf`), so a position in it is a face index only in a collection (`ttcf`) |
| `wake` | Can the main thread wait for a document of `deve-client` with a waker of its own, without a runtime? | Yes, for `Document::start`: a call on another thread wakes it |

## What this does not show

- **No input method took part.** The probe calls `setMarkedText:` and `insertText:replacementRange:` itself. This shows that the view can be called so, and not what an input method calls. If an input method is selected, `keyDown:` does not hand the key on, since that could open its window on the desktop. So the lines after `keyDown` depend on the selected input source.
- **No window server composed the picture.** `CARenderer` drew the layers into a texture. Colour spaces and real displays are untested.
- **No other process read the accessibility tree,** and VoiceOver did not run.
- **`Document::next` was not waited for.** It borrows the document while it waits, so a loop that also sends cannot keep it.
