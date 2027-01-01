# Phase 6b, macOS: libraries, the platform layer and the tests

For 6b-8, `desktop_accessibility` queries native children and presses a named button. Selection and the outline are also checked in the shell tree. A key before the first query builds zero nodes. After activation one displayed frame builds the visible tree and passes only changed nodes to the adapter. Level 1 replays old actions after a discard question or redirect replaces a button. `desktop_remote_image` uses two loopback HTTP listeners. HTTPS policy is checked without a TLS connection. `desktop_drop` calls the destination directly with a private pasteboard. `desktop_finder` calls the delegate. `python3 -I scripts/desktop-bundle.py --test` builds in a temporary directory, verifies signatures and checks the sibling choice without starting the application. These checks leave actual speech, drag delivery, Launch Services and a visible launch to a real session.

The offscreen text pictures put the two draft halves, an input refusal and an earlier text beside two separate inventory views from a real host refusal and an interrupted tree operation. The refusal test presses Dismiss and verifies that the corresponding draft remains. The 6b-7 harness starts a second copy of the hidden test process for lock exclusion and crash recovery. It waits for a refused commit to appear in a published backup before killing that copy. A new hidden application reads and copies it without a store, layout or host. The two halves and crashes around a backup replacement are tested separately at level 1. The three-window idle check starts after the tree snapshots and outstanding inventory requests have arrived. A shown window is still needed for key-window changes, the folder panel, placement, the Finder and wake notifications.

- **Status:** accepted on 2026-12-27 with [`6b.md`](6b.md) (D152). See its status for the implementation. Where the two differ, `6b.md` counts.
- **How a claim is marked.** **[read]**: in the source or the registry data of the version named. **[tried]**: seen in the [probe](../../experiments/desktop-shell-probe/README.md) on macOS 27.3. **[inferred]**: a conclusion that nothing here shows.

## Libraries

**Result: AppKit directly through `objc2-app-kit`; Core Animation layers over `IOSurface`; `deve-render` with tiny-skia for every pixel; AccessKit for the tree, with `accesskit_macos` on our own view.** On macOS there is no winit, softbuffer, muda, arboard or rfd. ADR 0020 is amended for this ([D152](6b.md#what-the-owner-decided)).

### Window and text input

| | AppKit through `objc2-app-kit` 0.3.2 | winit 0.30.13 | winit 0.31.0-beta.5 |
|---|---|---|---|
| Released, licence | 2025-10, MIT, Zlib or Apache-2.0 [read] | 2026-03, Apache-2.0 [read] | 2026-12, Apache-2.0, a beta [read] |
| Upkeep in 2026 | No release: it is generated from Apple's headers. Its base `objc2` had 3 [read] | 4 releases [read] | 0.31 is a beta since 2025-11, 5 so far [read] |
| Size of the source | Generated bindings, a feature per class; about 1,900 lines of our own [inferred] | 59,252 lines for all platforms [read] | Split into crates per platform [read] |
| Composition in the text | Every call reaches our view | `Preedit` and `Commit` events [read] | The same [read] |
| Replace a range: accent menu, corrections | `replacementRange` is ours to use [tried, by direct calls] | Ignored [read] | Ignored [read] |
| The text around the caret, for an input method that asks | Ours to answer | `selectedRange` is "not found", the substring is `None` [read] | The same [read] |
| Text without a key: Character Viewer, dictation | `insertText:` like any other | Lost: it commits only if a composition is marked [read] | A commit of its own [read] |
| Candidate window at the caret | `firstRectForCharacterRange:` for the range asked for | One area, whatever the range [read] | The same [read] |
| Menu bar, panels, pasteboard, sleep | The same library | None beyond a default menu [read] | None [read] |

**Why not winit with a view of our own for text.** AppKit talks to the first responder. In winit that is winit's own view, and each click makes it first responder again [inferred from its source]. The other way is to change the methods of winit's class at run time, which breaks with its updates.

**What winit would save** is the window, its events and the scale: perhaps 500 to 700 of the 1,900 lines [inferred]. The rest of this file calls AppKit in both cases.

**What the direct way costs.** We follow changes of macOS ourselves, and the calls are `unsafe`. Windows and Linux need a platform module of their own, where winit and softbuffer remain the plan. A text service on Windows has the same question of ownership, and that is for its own spec.

### Drawing surface

| | Layers over `IOSurface` | softbuffer 0.4.8 | wgpu 31.0.1 |
|---|---|---|---|
| Licence | System; bindings as above | MIT or Apache-2.0 [read] | MIT or Apache-2.0 [read] |
| Upkeep in 2026 | As above | No release since 0.4.8 of 2025-12 [read] | 10 releases, most of them breaking [read] |
| Memory per frame | Two surfaces that stay | A new zeroed buffer for the whole window each frame [read] | Not looked at |
| Damage | One panel at a time (below) | Ignored on macOS, `age()` is 0 [read] | Ours to do |
| Byte order | `RGBA` as tiny-skia writes it, no copy [tried] | `0RGB` words: convert each pixel [read] | Any |
| Evidence | StickyMD: p99 9.5 to 10.8 ms while typing 100 KiB in a virtual machine [read] | Its synchronous commit was about two thirds of StickyMD's draw samples [read] | A GPU build of the UI spike used 382 MB, 257 MB of it for graphics [read] |

The StickyMD numbers are in the [evidence of the desktop probe](../research/2026-12-17-desktop-probe/step1-stickymd-evidence.md), the GPU build in the [UI spike](../../experiments/ui-spike/results/RESULTS.md). softbuffer's unreleased main branch reuses its buffers [read].

### Accessibility

**AccessKit** 0.25.2 (MIT or Apache-2.0, 4,568 lines) is a tree of plain data and works on all three desktops [read]. So the shell builds one tree, and tests read it on every system. `accesskit_macos` 0.27.3 (2,959 lines) gives it to VoiceOver through an adapter on our view [tried with 0.27.2].

- **What it lacks:** it does not report the selection of an item in a list box [read, a known issue]. The tree of files therefore uses the roles of an outline, to be checked with VoiceOver.
- **It brings `objc2` 0.5 beside our 0.6** [read]. Both work in one process [tried]. An update of the crate removes it.
- **The alternative** is the NSAccessibility protocol by hand: no second `objc2`, but one more tree per platform and no test on Linux.

### The rest, and what each adopted crate costs

| Need | Choice | Why not the crate |
|---|---|---|
| Menu bar | `NSMenu` | muda 0.22.3 is 0.x with frequent breaking versions and brings its own event channel [read] |
| Clipboard | `NSPasteboard` | arboard 3.7.0 would do for text, but drag and drop needs the pasteboard types anyway |
| Open panel | `NSOpenPanel` | rfd 0.18.0 wraps this one call |
| Find fonts | Core Text by name, mapped with `memmap2` [tried] | fontdb's way to the system's fonts, `load_system_fonts`, reads every font folder [read in 0.23.0] |
| Fetch a web image after the gesture | `NSURLSession`, ephemeral: no cookies, no cache ([below](#web-images)) | An HTTP and TLS library would be the largest dependency of the program |
| Decode images | `image` with PNG, JPEG, GIF and WebP only | Written in Rust, one code for all platforms. Its limit on memory is no hard one for some formats [read], so the size is checked from the header first. Apple's decoder would be a second path per platform |

| Adopted | Version | Licence | Package, releases in 2026 [read] | In | Windows and Linux |
|---|---|---|---|---|---|
| `objc2` | 0.6.5 | MIT | 276 kB, 3 | `macos` | not used |
| `objc2-app-kit`, `-foundation`, `-quartz-core`, `-io-surface`, `-core-text` | 0.3.2 | MIT, some also Zlib or Apache-2.0 | 531 and 345 kB for the first two, none | `macos` | not used |
| `accesskit` | 0.25.2 | MIT or Apache-2.0 | 41 kB, 7 | `deve-shell` | the same |
| `accesskit_macos` | 0.27.3 | MIT or Apache-2.0 | 32 kB, 12 | `macos` | `accesskit_windows`, `accesskit_unix` |
| `memmap2` | 0.9.12 | MIT or Apache-2.0 | 39 kB, 3 | `macos`, as mapping is `unsafe` | the same |
| `image` | 0.25.10 | MIT or Apache-2.0 | 303 kB, 1 | `deve-shell` | the same |
| `tiny-skia` | as in `deve-render` | BSD-3-Clause | in the program already | `deve-shell` | the same |
| `libtest-mimic` | 0.8.2 | MIT or Apache-2.0 | tests only | tests of `apps/deve` | the same |

What each adds to the program's size was not measured. Windows and Linux would add winit, softbuffer and `arboard`, which is a direction and no decision.

## The platform layer

Everything here is in the module `macos` of `apps/deve-desktop`. It decides nothing about the notebook.

### Window

- **`NSWindow` with a transparent title bar and full-size content** (D124). The traffic lights stay the system's. The shell keeps their place free. The free area of the top row moves the window (`performWindowDragWithEvent:` [read]), and a double click there follows the system's setting.
- **One `NSView` per window** is first responder, drop target and accessibility root. It holds no text and no state of the interface.
- **Size and scale** arrive as one event with points and scale. At another scale every panel is drawn again.
- **Minimising and covering** a window tells the shell that it is hidden. Its surfaces go, its documents stay.
- **Closing asks the shell.** `windowShouldClose:` answers no, and the window closes when the shell says so, by the [rule for leaving](6b.md#leaving-a-document). Quitting answers `NSTerminateLater`, and then yes or no [read: the header]. Our timer and wake-up have to run in the run loop's mode of that time too [inferred].

### Panels and pixels

- **Each panel of the shell is a `CALayer`** with its frame in points. The platform gives the shell a surface, and the shell draws the panel into it.
- **The view is flipped,** so y grows downwards. In such a tree of layers the first row of a surface is at the top [tried].
- **Two surfaces per panel.** A surface that the window server still reads (`isInUse` [read]; that it tells this reliably is [inferred]) is not written.
- **Rows are padded to 16 pixels,** because `raster::Target` has no stride. `contentsRect` hides the padding [tried].
- **A side that follows the window grows in steps of 64 points,** so that a live resize does not allocate at every pixel. The part not used is hidden in the same way.
- **Surfaces carry the sRGB colour space.** Without it a wide display would show other colours [inferred].
- **Layer changes run without implicit animations,** in the transaction of AppKit's display cycle. That one cycle calls `updateLayer` only once is [inferred].

### Text input

**Each document and each field has an input context of its own,** and the view's `inputContext` gives the one with the focus. The client of a context is a small object that knows its `TargetId` and implements `NSTextInputClient` [read: the header allows any]. So a late call reaches the target for which it was meant, or finds it gone. That late calls keep to their context is [inferred]. If the traces of 6b-3 show one at the new target, then after a switch the view takes text only once a key of its own has come.

| Call | Goes to |
|---|---|
| `insertText:replacementRange:` | `insert(text, range?)` |
| `setMarkedText:selectedRange:replacementRange:` | `mark(text, selected, range?)` |
| `unmarkText`, `markedRange`, `hasMarkedText`, `selectedRange` | `unmark()`, `marked()`, `selection()` |
| `attributedSubstringForProposedRange:actualRange:` | `text(range)`, without attributes |
| `firstRectForCharacterRange:actualRange:` | `rect(range)`, turned into screen points |
| `characterIndexForPoint:` | `at(point)` |
| `doCommandBySelector:` | A table from selectors to commands. So the system's own editing keys work, those that a user changed included |

- **Ranges are UTF-16 offsets,** as Windows uses too. What a composition is bound to is in [`6b.md`](6b.md#composition).
- **Order for a key:** the menu bar first, by AppKit; then the input context; then `doCommandBySelector:`. While a composition is marked, no binding of ours sees a key.
- **After a change that no input method made,** the view calls `invalidateCharacterCoordinates`. When the shell has ended a composition, it calls `discardMarkedText`. What input methods do then was recorded, see below.
- **Recorded on 2027-01-02** with Simplified Pinyin on macOS 27.2, in a field and in the document, 14 cases each:
  - It gives the whole marked text with every key, with the caret in it, and never a range to replace. After its first mark it asks for the rectangle and the text of that mark, and for nothing around it.
  - Escape is an empty mark without an insert. Return inserts the letters without the blanks between syllables. A digit or Space inserts the candidate.
  - After `discardMarkedText` the next key begins anew. No late commit came after a click elsewhere, a change of tab or a quit, and what was marked stood in the text as it was.
  - Changes of others before, after or inside the range did not disturb it. In a pause it went on, and its commit was kept as refused text.
  - **Open for 6b-6:** where somebody else typed inside the range that a composition replaces, the commit removed their character too, like a selection does.
  - Not recorded: choosing a candidate with the pointer, the Character Viewer, a held key for accents, input methods that are not Apple's.
- **The accent menu stays on.** StickyMD had to turn it off, because the ranges were dropped.
- **A recorder** in builds with the feature `trace` writes each of these calls and our answer to a file. It is off in a release. It writes only what is typed into its own test document.

### Clipboard, drop, menu

- **Copy** writes plain Markdown source and tells the shell whether the pasteboard took it. Paste reads plain text.
- **Drop:** a folder on the window or the Dock icon opens it as a repository. Anything else is refused while the pointer is over it: Markdown files until Phase 3, images until the ledger takes them (D125, not before Phase 4).
- **Menu bar:** made from the command catalogue of the shell. An item sends the ID of a command and nothing else, so it meets the [gate](6b.md#the-gate).

### Web images

- **`http` needs `NSAllowsArbitraryLoads` in `Info.plist`,** since macOS blocks it otherwise [read: Apple's documentation]. The narrower keys do not fit, since nobody knows the hosts before. `https` keeps the ordinary check of the certificate and loses Apple's stricter one. The desktop makes no other web request.
- **Redirects** come to our delegate, which can refuse them [read: the header]. The rule is in [`6b.md`](6b.md#fonts-and-images).
- **For a host in the local network** macOS can ask the reader, with the reason in `NSLocalNetworkUsageDescription` [read: the same].

### Accessibility

- The adapter gets a tree only after a screen reader asked for one. Then it gets changes only.
- **The document is one text area** with a run for each displayed line (`Layout::lines`). A formula is a run with its TeX source as label. Lines outside the view are not in the tree: scrolling brings them.
- **Every control** has a role, a name from the catalogue of texts and its actions. Tests find controls by role and name, so a control without them cannot be tested. An action that changes text meets the gate.

## Tests

**Result: three levels. The first runs on Linux and in CI, the second on a Mac without a visible window, the third in a virtual machine.** No level sends input to the host's desktop.

| Level | What runs | How input goes in | What is checked |
|---|---|---|---|
| **1** | `deve-shell` with a real `deve` host, no window system | Events of the shell | Effects, accessibility tree, panels, what the host holds afterwards |
| **2** | The whole application in the process of the test, policy `Prohibited`, its window never shown. It starts the real `deve` program as a child. Only a test that stops a host at one point runs it in process | `window.sendEvent` for pointer and scroll, `performKeyEquivalent:`, direct calls of `NSTextInputClient` | The tree through NSAccessibility, bytes of the surfaces, what the host holds, timers, processor time |
| **3** | The packaged application in the macOS machine of the [UI spike](../../experiments/ui-spike/macos/README.md) | Events posted inside the guest | Screenshots, the accessibility API from another process, real Pinyin |

- **What counts for the matrix is levels 2 and 3:** surface `desktop`. Level 1 has the many cases, and runs in CI as ordinary tests without rows. CI has no macOS runner, so level 2 runs where the full gates run.
- **A window that is never shown counts as hidden,** and a hidden window has no surfaces. So the platform layer has one function that takes "visible, in front, scale" from the window's delegate. A test calls it, and then calls the function that `updateLayer` calls. That AppKit calls both at the right time is shown at level 3 only. To make surfaces busy, a test uses `incrementUseCount` [read: the header].
- **Level 2 never hands a key to the input context.** With an input method selected that could open its window on the desktop. A dead key does not compose there anyway [tried]. So a test calls `insertText:`, `setMarkedText:` and `doCommandBySelector:` itself.
- **Level 2 uses a pasteboard of its own name,** never the general one.
- **AppKit wants the main thread,** which Rust's test harness does not give. So the target of level 2 has `harness = false` and `libtest-mimic` with one thread, which lists its tests for nextest, and none on Linux. `accesskit_macos` is tested in this way [read, its dependency].
- **Pictures are compared only at level 1,** with the fonts that `deve-render` has built in, so an update of macOS changes nothing. With system fonts the tests check facts, such as no missing glyph for Chinese.
- **Level 3 is started by a person.** The connection worked only from Terminal.app, because of the Local Network permission. A script does the rest. **Whether posted keys reach the Pinyin input method was prepared there and never run.** If they do not, the proof of F6 with Pinyin is by hand.
- **The tests with a host** live in `apps/deve/tests`, beside `editor_adapter_*`, since Cargo gives the path of `deve` only to tests of its own package.

For 6b-4, the hidden application uses the responder's binding and drag methods directly for new shortcuts and drag sequences. It does not activate a system input context. Its accessible tree is inspected before the adapter. It drops and reopens the application after a lost answer. The corresponding level 1 test kills isolated clients before sending, in transit and after commit. Neither level establishes delivery by the window server, system IME behaviour or VoiceOver output.

### Rows

They enter `flows.toml` and `row-ids.txt` as `planned` in the first part (D146), and each becomes `required` with its own. Surface `desktop`, lane `macos` and kind `gate`, unless the row says otherwise. The two `client_tree_*` rows start as required on the shared client's IPC surface. They leave the desktop checks to 6b-4. `F` is the [flow](6b.md#the-first-version).

| Row | F | Promise | Due |
|---|---|---|---|
| `desktop_dependency_boundary` (`external`, `pr`, like `client_dependency_boundary`) | | The dependencies of `deve-shell`, on all targets, name no `objc2`, `winit`, `deve-core`, `deve-ledger`, `deve-crdt` or `redb`. | 6b-1 |
| `desktop_open_document` | F1 | The application starts the `deve` program if no host runs, joins a host that the CLI started, and shows the document. | 6b-1 |
| `desktop_opening` | F1 | An opening says what it waits for and can be cancelled, and a host that cannot start is not tried without end. | 6b-1 |
| `desktop_idle` | | Ten seconds after the last input, with no work left, the application has no timer and uses no processor time. | 6b-1 |
| `desktop_last_frame` | F4 | The last change is drawn, also if both surfaces were busy or a preview was put off. | 6b-2 |
| `desktop_typing` | F4 | Typed and undone text reaches the host, and a change by another client appears while the caret keeps its place. | 6b-2 |
| `desktop_clipboard` | F4 | Copy gives the Markdown source, cut removes the text only once the clipboard has it, and paste inserts plain text. | 6b-2 |
| `desktop_modes` | F5 | Live, source and split edit one text, and a preview changes nothing. | 6b-2 |
| `desktop_read_only` | F4 | Without an author, in a preview or while paused, no key, paste, cut, undo, menu item or input method changes the text, and the window says why. | 6b-2 |
| `desktop_saved` | F4 | The window says "saved" only when the host has settled every edit, a deletion included. | 6b-2 |
| `desktop_leave` | F9 | Closing or quitting right after a key has the text in the document if the host answers within a second, and otherwise ends without waiting longer and keeps every character. If the disk refuses, the document stays open and says so. | 6b-2 |
| `desktop_text_client_trace` | F6 | Replaying a recorded trace of an input method in a field gives the text and the answers of the trace. | 6b-3 |
| `client_tree_follows` (`ipc`, `pr`) | F2 | Two clients and the CLI change the tree at the same time, and at rest each client's tree is that of view.get, the trash included. | 6b-4 |
| `client_tree_command_once` (`ipc`, `pr`) | F2 | A command of the tree whose answer was lost, because the host or the client was killed, has one effect, and the client tells its end after it is back. | 6b-4 |
| `desktop_tree` | F2 | Create, rename, move, delete and put back work from the tree, and changes by others appear in it. | 6b-4 |
| `desktop_tree_resend` | F2 | A command of the tree whose answer was lost in a crash has one effect after the restart, whatever others did meanwhile, and the reader sees its end. | 6b-4 |
| `desktop_tabs` | F3 | With never more than four subscriptions, a tab that gave up its place loses no text and comes back with its mode, place and selection, also after changes by others. | 6b-4 |
| `desktop_outline` | F7 | The outline has every heading, shows the current one, and a choice moves the text there. | 6b-5 |
| `desktop_commands` | F12 | Each command works from the palette, its shortcut and the menu bar, and is disabled where it cannot work. | 6b-5 |
| `desktop_theme` | F11 | A change of the system's appearance redraws every panel and changes no text. | 6b-5 |
| `desktop_link` | F8 | A click with ⌘ on a link opens that address or document, and a plain click only moves the caret. The address takes precedence until Command is released. Covered links cannot open. | 6b-5 |
| `desktop_composition_trace` | F6 | Replaying a recorded trace in live mode shows the composition in the text, and only its commit reaches the host. | 6b-6 |
| `desktop_composition_bound` | F6 | A composition ends once, in the document and at the place where it began, after changes by others, a change of tab or a late call. | 6b-6 |
| `desktop_vm_pinyin` (`external`) | F6 | Pinyin composes inside the text in live mode, and its candidate window stands at the caret. | 6b-6 |
| `desktop_connection` | F10 | While the host is away the text stays readable and says so, and what was typed arrives after it is back. A stalled connection does not delay another repository. | 6b-7 |
| `desktop_drafts` | F9 | Refused text and text left by a crash is found with a broken layout file and without a host. Each part is put back, copied or discarded by itself, with a warning if it may be in the document. A click series acts once. The discard question follows the full text. A failed copy is reported beside its text. Reading survives an unrelated refresh. A changed list or layout cancels confirmation. Return twice keeps the text. | 6b-7 |
| `desktop_layout` | F1 | The next start opens the same windows, tabs and modes, and a broken layout file loses only the layout. A newer layout opens the start page and is left untouched. | 6b-7 |
| `desktop_one_process` | F1 | A second process on the same state directory says that Deve is running and ends with code 1. | 6b-7 |
| `desktop_version` | F1 | A host of another protocol version gives a message that says what to do, and no text is lost. Retry keeps the window appearance. | 6b-7 |
| `desktop_remote_image` | F8 | Opening a document makes no request. A click on "load" asks only the host that was shown, over `http` and `https`, and a redirect to another host waits for another click. Load requires an uncut host and port. An image failure explains whether another try is possible. | 6b-8 |
| `desktop_drop` | F1 | A folder dropped on the window opens as a repository, and anything else is refused before the drop. Two folders are refused together. | 6b-8 |
| `desktop_accessibility` | F13 | The accessibility interface reads the text, the selection and each control, can press every button, and changes only what a key could. Only controls in the active layer answer. A stale action cannot target a replacement. | 6b-8 |
| `desktop_vm_window` (`external`) | F1 | In a real session the window opens, resizes, goes full screen, takes a key, a scroll and a drop, shows the last of many quick edits, and a second start brings it to the front. | 6b-8 |
| `desktop_latency` (`external`) | F4 | p99 from event to present is at most 16.7 ms for typing and scrolling at 100,000 characters in live, source and pages. | 6a-gate |

**Level 1 has the cases behind these rows,** each with a control: a key and a close at once; a host that answers after two seconds, where a close and a quit with four documents end after one; a connection lost inside that second, which ends the wait at once; a key inside it, which changes nothing; a commit in a pause and then a crash, after which the text is there once; a disk that refuses; a broken layout, no host and a late commit together; a crash before and after a tree command is sent; `😀ab` with a composition over `a` while others type before it and the tab changes; two edits of a formula within 40 ms.

### Only a person can check

Level 3 in the virtual machine also checks that ⌘Q and logout in a shown window get the deferred termination reply, including refusal on a failed backup.

1. The look and the feel of composition with an input method that is not Apple's.
2. What VoiceOver says, and whether it helps.
3. The trackpad: momentum, and scrolling by single points.
4. Colours and sharpness on real displays, also when a window moves between two scales.
