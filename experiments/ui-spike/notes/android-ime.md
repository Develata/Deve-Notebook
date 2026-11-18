# CJK soft-keyboard / IME on Android for winit-based Rust UI stacks (as of 2026-11-18)

Research notes for the native-client stack decision (self-drawn winit+softbuffer+tiny-skia+cosmic-text vs Dioxus Native / Blitz).
Label convention: **[V]** verified against source/issue text I read directly; **[I]** inferred from verified facts; **[U]** unverified (not checked, or only a third-party claim).
Nothing here was run on a device. No Gboard/Pinyin behaviour was tested by me.

## Summary (6 lines)

1. winit (0.30.13 and 0.31.0-beta.4, latest tags) on Android can show/hide the soft keyboard but **never emits `Ime::Preedit`/`Ime::Commit`**; the android-activity `InputEvent::TextEvent` is dropped with a `warn!`. CJK input through stock winit on Android does not work. [V]
2. Open, unmerged upstream PRs (winit #4736, #4837, #4451/#4459) add Ime events, but only for the **GameActivity + GameTextInput** backend; `NativeActivity` has no text-input path at all (`set_text_input_state` is a no-op). None has had a maintainer review. [V]
3. Blitz / Dioxus Native (0.8 alpha line; 0.7.x pins winit 0.30 and declares no Android) builds for Android with `NativeActivity`, but its text input gets only ASCII-ish key events from the soft keyboard; no CJK composition today. Several IME PRs for Blitz (Sep-Nov 2026, four authors) are open and unmerged. [V]
4. Rust projects that have a working IME path on Android all bypass winit's `Ime` layer: **Slint** (own android-activity backend + embedded Java `InputConnection`; its README claims Chinese/Japanese composition, untested by me) and **Makepad** (own Activity + `BaseInputConnection` subclass over JNI; bridge exists, I found no CJK evidence). A third-party PoC (`android-ime-rs`) packages the same idea as an embedded dex for egui. [V for code existence; U for CJK quality]
5. Minimum viable path for a self-drawn editor: either (A) GameActivity + GameTextInput, polling `AndroidApp::text_input_state()` next to stock winit (no fork needed, see Q4; AGDK/Gradle cost, thread-safety and UB caveats), or (B) own the `View`/`InputConnection` in a small Java layer (embedded dex), with a Java-side `Editable` as the IME-facing source of truth mirrored to Rust over JNI. Estimate: A about 1 week to a demo, B 2-3 weeks to a Gboard/Sogou-tested state (my estimates, [I]).
6. Desktop is fine but not perfect: Windows = IMM32 (works; TSF missing, #4843); Wayland = text-input-v3 (works); X11 = XIM only (IBus/Fcitx5 caveats, #4839, #4777, #4525). Android quality (Gboard/Sogou call patterns, never observed by me) is the real risk, not desktop.

**Update 2026-11-18: see the final section "All-Rust Android feasibility" (bottom). Verdict there: no hand-written Java and no JDK/Gradle needed; the Android IME bridge can be about 2.6 KB of Rust-generated dex (or a zero-bytecode hidden-EditText spike), verified only up to dexdump/d8 level, never run on a device.**

## Per-platform verdict

| Platform | winit stock | Verdict for "CJK composition in a self-drawn editor" |
|---|---|---|
| Windows | IMM32 `Ime::Preedit/Commit` [V] | **Works with caveats** (no TSF; candidate window cannot follow scrolling, #4843; `KeyboardInput` still emitted during composition #4508; the surrogate-pair cursor-offset fix #4772 merged 2026-10-21 and is in v0.31.0-beta.4, so it is not in 0.30.x [V]) |
| macOS | NSTextInputClient [I] (not researched here; see #4524, #4526) | works with caveats (not in scope of this note) |
| Linux Wayland | zwp_text_input_v3 [V] | **Works** (compositor/IME dependent; surrounding-text/delete-surrounding is optional per IME) |
| Linux X11 | XIM only [V] | **Works with caveats** (ibus commit lost in one report #4839; Fcitx5 key-release leak #4525; cursor-area move garbles forwarded-key engines #4777) |
| Android, stock winit 0.30.13 / 0.31.0-beta.4 | show/hide keyboard only; no Ime events [V] | **Needs custom bridge** (CJK cannot ride KeyEvents, see Q4). With GameActivity a **no-fork bridge** exists: poll `AndroidApp::text_input_state()` yourself (Q4 option A) |
| Android, winit + unmerged PR #4736/#4837 (GameActivity only) | Ime events from GameTextInput snapshots [V that PRs exist] | **Unknown / works-with-caveats at best**: tested only on emulator with a test keyboard (4837) or a short video (4736); no Gboard Pinyin evidence; requires GameActivity (Gradle/AAR) |
| Android, Blitz / Dioxus Native today | NativeActivity, ASCII-ish key events | **Needs custom bridge** (no CJK) |
| Android, Slint (non-winit) | own `InputConnection` in embedded dex | **Works per vendor README** (explicit Chinese/Japanese composition claim), untested by me [V code, U quality] |
| Android, Makepad (non-winit) | own `InputConnection` over a Java `Editable` | **Unknown** (bridge exists and handles composing text; I found no CJK evidence) [V code, U quality] |

Source snapshot used (cloned into the scratchpad, read-only): winit master `f0abec90` (2026-11-13), tags v0.30.13 (2026-03-02), v0.31.0-beta.4 (2026-10-24); android-activity main `b4ddf05` = 0.6.1 (changelog dated 2026-03-30); blitz main `da2f95b` (2026-11-18; the nearest tag v0.3.0-beta.4 is 2026-10-16); dioxus `97adf79` (2026-11-11; tags v0.7.10 2026-07-30, v0.8.0-alpha.3 2026-10-16); egui `9c20804`, bevy `46479b9`, slint `c205e2f`, iced `e5c350f`, freya `3b5d0d6`, makepad `506ec05` (2026-10-31).
There is **no stable winit 0.31.0 tag** as of this snapshot. [V]

---

## Q1. winit's Android backend: soft keyboard and Ime events

### What the code does [V]

**0.31 line (master and v0.31.0-beta.4)** — crate `winit-android`:
- `winit-android/src/event_loop.rs` L997-1021, `request_ime_update` (same line numbers at v0.31.0-beta.4 and master `f0abec90`):
  - `ImeRequest::Enable` -> stores capabilities, calls `self.app.show_soft_input(true)`; a second `Enable` returns `ImeRequestError::AlreadyEnabled` (so the keyboard cannot be re-summoned after the user dismisses it while the field stays focused; this is exactly what Blitz PR #1633 works around).
  - `ImeRequest::Update` -> only checks "enabled", does nothing else. `ImeRequest::Disable` -> `hide_soft_input(true)`.
  - `set_ime_cursor_area` (L995) and `set_ime_purpose` (L1027) are empty bodies.
  - On every poll batch the loop drains `input_events_iter()` (L272-281), then runs `about_to_wait` (L312). A GameTextInput change calls `notifyInput` natively (android-activity #186 quotes the glue code), so winit does wake up on soft-keyboard text [I]; it just throws the event away (L507).
- `InputEvent` handling (L320-507): only `MotionEvent` and `KeyEvent` are handled. Everything else (including `InputEvent::TextEvent` / `TextAction`) hits `_ => warn!("Unknown android_activity input event {event:?}")` at L507.
- `KeyEvent` path (L456-505) derives `logical_key`/`text` from `KeyCharacterMap` and the keycode (`logical_key.to_text()` at L482 in beta.4 and at L451 of `src/platform_impl/android/mod.rs` in v0.30.13 [V by grep]). That cannot carry CJK (see Q4 for why).
- `rg "Ime::"` over `winit-android/src` returns nothing: the backend never constructs an `Ime` event.

**0.30.13** (`src/platform_impl/android/mod.rs` at tag): `set_ime_allowed(bool)` (L918) -> `show_soft_input(true)` / `hide_soft_input(true)`; `set_ime_cursor_area` (L916) and `set_ime_purpose` are no-ops; same `Unknown android_activity input event` fallthrough (L477). [V]

Docs: `winit-core/src/window.rs` marks `set_ime_cursor_area`/IME purpose etc. as unsupported on Android. The IME API shape in 0.31 (`Window::request_ime_update`, `ImeCapabilities`, `ImeSurroundingText`, `Ime::DeleteSurrounding`) was added 2025-06-28..2025-08-02 (commits `08907148`, `e7a6034b`, `d7fdfb1b`), first shipped in v0.31.0-beta.1. [V]

### Which android-activity backend [V]

- `winit-android/Cargo.toml` features `game-activity` and `native-activity` map to android-activity features; winit 0.30 pairs with `android-activity = 0.6`; the winit crate docs state the activity version must match (`winit-android/src/lib.rs` L1-60). You must pick exactly one.
- android-activity 0.6.1, `src/lib.rs` L1071-1111 exposes `show_soft_input`, `hide_soft_input`, `text_input_state`, `set_text_input_state`, `set_ime_editor_info`.
  - **GameActivity**: all of the above are real. `game_activity/mod.rs` L1086-1097 emits `InputEvent::TextEvent(TextInputState)` (snapshot of the whole GameTextInput buffer: text, selection span, optional composing region; offsets are UTF-16 indices from Java, see PR #4837) and `InputEvent::TextAction` (editor action key, new in 0.6.1 via android-activity PR #216, merged 2026-02-17).
  - **NativeActivity**: `native_activity/mod.rs` L435-455: `text_input_state()` returns empty, `set_text_input_state` is `// NOP: Unsupported`, `set_ime_editor_info` also a no-op. `show_soft_input`/`hide_soft_input` are real since 0.6.x via JNI `InputMethodManager.showSoftInput(decorView, flags)` (android-activity PR #178 "JNI based show_soft_input", merged 2026-03-19; changelog L121).
- GameActivity needs the AndroidX `games-activity` AAR (4.4.0 for android-activity 0.6.1: "Note: this release is no longer compatible with GameActivity 2.0.2", CHANGELOG L61-89) and thus Gradle/Java in the build. NativeActivity needs no Java but, per the issues below, can't host a usable IME.

### Known NativeActivity problem [V from issues, mechanism I]

`InputMethodManager: Ignoring showSoftInput() as view=...NativeContentView is not served` (winit #4126; android-activity #44). The `NativeContentView` is not an editable view with focus, so IMM refuses to serve it. A workaround is a Kotlin subclass of `NativeActivity` that finds the SurfaceView and `requestFocus()`es it (android-activity PR #178 comment 2572817579; Blitz `apps/browser/MainActivity.kt`, commits `842be46b` 2026-01-23, `c34f70c6` 2026-03-21). With that workaround Blitz gets "basic text input... no IME at all, but you can type and the 'done' key works" (nicoburns, winit PR #4451 comment 2026-01-24). Even with focus fixed, text arrives only as key events.
A new open android-activity PR #255 (2026-10-24, Hawaii-005) argues that a bare NativeActivity has no editable view, so `showSoftInput()` on the decor view is unreliable and typed text never arrives; it adds an opt-in `imeShow()/imeHide()` hook so the app's own Activity can host an `EditText`. [V that the PR says this; U as to whether maintainers agree; the PR author says the IME path was not re-verified on a device.]

### Tracking issues / PRs [V, all fetched]

| Item | State (2026-11-18) | Notes |
|---|---|---|
| winit #1497 Tracking issue for IME / composition | closed 2025-09-06 (kchibisov: meta issue no longer useful) | Android box never ticked |
| winit #2305 Support `ReceivedCharacter` on Android | open since 2022 | early analysis by rib: Android IMEs track surrounding text + selection + compose region; winit tracks one preedit |
| winit #1823 SoftInput (Software Keyboard) support | open | show/hide request |
| winit #2293 Evolution of the Android backend, #4231 android-view | open | android-view (mwcampbell) is a Rust-on-`View` design aimed at text input; repo last pushed 2025-07-23 [V], "WIP"; MarijnS95/madsmtm see a rewrite as prerequisite |
| winit #2993 "Add android ime support" (lucasmerlin) | closed **unmerged** 2024-07-15 [V via PR API] | superseded; lucasmerlin's egui/winit forks used it (egui #3196) |
| winit #4451 "Add basic IME support for Android" (rib, base `v0.30.x`) | open, created 2025-12-23, last update 2026-03-18 | GameActivity only; treats whole GameTextInput buffer as preedit |
| winit #4459 forward-port to master (nicoburns) | open, created 2026-01-04 | 47 lines |
| winit #4736 "android: report GameTextInput edits as IME events" (SergioRibera, +503 lines, new `winit-android/src/ime.rs`) | open; created 2026-10-05, updated 2026-10-26 | diffing of snapshots into `DeleteSurrounding`+`Commit`, `Preedit` from composing region; loads `ImeSurroundingText` into GameTextInput; known limits: no `requestCursorUpdates`, caret moves from the app restart the input connection; keyboard-initiated caret moves (space-bar drag) not reported |
| winit #4837 "Forward GameActivity software keyboard text as Android IME events" (petralithic, +140) | open, created 2026-11-12 | tested on API 36 emulator with "a test keyboard" composing `東京 🦀`; UTF-16 -> UTF-8 conversion; surrounding sync "a separate step" |
| winit #4673 (mudbungie, 2026-08-24; redraw on GameTextInput commit), #4801 (SergioRibera, 2026-10-26; action key as Return) | open | small follow-ups; #4673's author also wrote android-activity #252 |
| winit #3787 "Android: Show keyboard with WindowInsetsController" | open | alternative way to show keyboard on NativeActivity |
| android-activity #254/#252 (null `text_UTF8` before first state -> UB / debug abort with `from_raw_parts`) | open 2026-08/10 | bites any GameActivity app that polls `text_input_state()` early, e.g. egui debug builds (#252 report) and Bevy 0.19 |

Maintainer posture [I]: the review and inline-comment endpoints returned nothing for #4736/#4837/#4451, i.e. no winit maintainer review on any of them. rib's design objections are on record (#4451 comments, 2026-01-07/08): the 0.31 API cannot express app-side changes to surrounding text except deletion, which makes Android harder to support, and winit's "commit" does not line up with Android's editor-action concept. nicoburns (Blitz maintainer) there suggests exposing the platform interface (`InputConnection`) directly rather than abstracting (#4451, 2026-01-07). Treat winit-native Android CJK as **not landing before 0.31 stable** [I].

Official GameTextInput docs ([developer.android.com/games/agdk/add-support-for-text-input](https://developer.android.com/games/agdk/add-support-for-text-input)): the library is described as not aimed at full text-editor apps, while still offering selection and composing-region support for typical game use, and IME features such as spell-checking, completions and multi-key characters. [V]

---

## Q2. What real projects do

| Project | Windowing | Android IME approach | Status / caveats |
|---|---|---|---|
| **egui / eframe** (0.37, `egui-winit` on winit **0.30.13** [V]) | winit 0.30 | Only forwards whatever winit gives. `egui-winit/src/lib.rs` handles `Ime::Preedit/Commit` (L787-823) and calls `set_ime_allowed` (L1273), but winit 0.30 Android never sends them. Features `android-game-activity` / `android-native-activity` just pass through to winit. | Open: #5590 "Keyboard not opening under Android" (NativeActivity), #2893 "IME support for mobile" (Chinese-speaking users report the keyboard does not even pop up), #3890. #5759 "Fix text input on Android" (merged, 2025-03) = key-event path only [I from title/date]. Third-party PoC `MatrixDev/android-ime-rs` (see Q4) demonstrates egui + real IME. No upstream CJK on Android [V]. |
| **Bevy** (0.20-dev, `bevy_winit` -> winit **0.30** [V]) | winit 0.30 | Forwards `Ime::*` (`bevy_winit/src/state.rs` L395-409) and sets `set_ime_allowed` (`system.rs` L526) but gets nothing on Android. Issue #13822 "I hope to support iOS and Android input methods" (open): top comment (2026-07-15, Farori) says root cause is winit and shows a workaround for the community crate `bevy_ui_text_input` that reads `android-activity` GameActivity text snapshots directly, dedups with `enqueue_text_diff`, and "a rare duplicate can still slip through". That PR (ickshonpe/bevy_ui_text_input #49, created 2026-03-03) was **closed unmerged** on 2026-10-05 [V via PR API]. | Bevy's own `EditableText` (parley-based) has no Android IME [V per that issue]. Separately, a Bevy 0.19 user reports the android-activity #252 debug-build abort (comment on android-activity PR #252, rysb-dev, 2026-09-04). |
| **Slint** (1.x, `internal/backends/android-activity`) | **not winit**: own backend on android-activity 0.5/0.6 (`aa-05`/`aa-06`), NativeActivity and GameActivity both selectable [V] | NativeActivity path (`#[cfg(feature="native-activity")]`): Java helper `SlintAndroidJavaHelper.java` (1154 lines) compiled with `android_build` Dexer in `build.rs`, embedded via `include_bytes!` as `classes.dex`, loaded with `InMemoryDexClassLoader` (`javahelper.rs` L36, L308); adds a `SlintInputView` via `activity.addContentView` (Java L879-886) with `onCheckIsTextEditor()==true`, `onCreateInputConnection`, a `SlintEditable` (SpannableStringBuilder with batch-edit tracking, composing span handled via `setComposingRegion`), `setComposingText`, `deleteSurroundingText`, `CursorAnchorInfo`, `getExtractedText` returning real text so "suggestions and gesture typing" stay on. Updates flow to Rust via JNI `updateText(text, cursor, anchor, preeditStart, preeditEnd)`. GameActivity path uses android-activity's `set_text_input_state` with `compose_region` (`androidwindowadapter.rs` L173-208). | README of the crate (marked internal): lists IME composition for Chinese and Japanese, predictive text, autocorrect, selection handles, cut/copy/paste menu. [V as a vendor claim; U on real-device CJK quality]. Licence of the Java helper: GPL-3.0 OR Slint Royalty-free-2.0 OR commercial -> cannot be copied into an arbitrary-licence project; read for design only. |
| **Makepad** (not winit) | own platform layer; `tools/cargo_makepad/src/android/java/dev/makepad/android/` | Custom `MakepadActivity` (not NativeActivity) with a `MakepadSurface` whose `onCreateInputConnection` (`MakepadActivity.java` L648-721) maps input modes to `inputType` flags; `MakepadInputConnection extends BaseInputConnection` (861 lines) over a **shared Java `Editable`** owned by the surface; overrides `setComposingText`/`commitText`/`finishComposingText`, batch edits, `getSurroundingText` with surrogate-pair adjustment, `getExtractedText`, cursor updates, echo prevention (`mLastSentText`). Java->Rust: `MakepadNative.onImeTextStateChanged(fullText, selStart, selEnd, composeStart, composeEnd)` and `onImeEditorAction(int)` (`MakepadNative.java` L69-79; Rust `platform/hal/src/backend/android/jni.rs` L278-282). Rust side text widget tracks `composition_start/end` and draws a composition underline (`widgets/core/src/text_input.rs` L416, L988-993). | Root `LICENSE` is MIT (Makepad B.V.) [V]. **I found no CJK-specific evidence** in the repo (grep for gboard/pinyin hits only an unrelated translator app), so the CJK status is unknown [U]. Shows the "Java Editable is source of truth, Rust is a mirror" architecture. |
| **Dioxus mobile** (`dioxus-mobile`/desktop via wry) | system WebView | Not a self-drawn UI: IME is the WebView's own `<input>`/`contenteditable`, i.e. Android's real `EditText`-like path. [I - standard WebView behaviour, not tested] | Not an option here ("no WebView"), but it is the reference behaviour users compare against. |
| **Dioxus Native / Blitz** | winit **0.31.0-beta.4** (blitz main) / beta.3 (dioxus 0.8.0-alpha.3 workspace pin) [V] | See Q3. | No CJK on Android today. |
| **Freya** (0.6.0-alpha.1; `winit = 0.30.13`) | winit 0.30 | `crates/freya-android/src/keyboard.rs` calls `InputMethodManager.showSoftInput` / `hideSoftInputFromWindow` via JNI (the "show keyboard when an IME-role node is focused" logic in `lib.rs` L118-129); `freya-winit/src/renderer.rs` handles `WindowEvent::Ime(Commit/Preedit)` (L1025-1033) but winit 0.30 Android never emits them. Open issues: #2494 "Better keyboard management for Android", #2565 (popup vs keyboard); open PR #2516 "Adapt android to winit 0.31.0-beta.4". | So Freya on Android = show keyboard + key events only [I]. |
| **iced** (0.15-dev, forked winit rev `48116469`) | winit fork | Upstream iced: issue #302 "Mobile support" open; a maintainer comment is cited by users as "no interest in maintaining Android or iOS support in iced" (quoted second-hand from Santuzius, 2026-10-29 [U]). Third-party `Santuzius/iced_android` (last push 2026-10-31, 4 stars): `IcedActivity` (a `NativeActivity` subclass in Java) + iced fork + android-activity fork; README: soft keyboard with predictions, autocorrect, swipe typing and capitalisation, surrounding text passed to the keyboard; the word being typed goes straight into the text. | No CJK claim; composition handling unclear [U]. Fork-of-a-fork maintenance risk. |

Cross-project pattern [I]: every project that actually shows working composition on Android ends up with **a Java `View` + `InputConnection` that it controls** (Slint, Makepad, android-ime-rs, iced_android, GameTextInput's own Java `InputConnection`). Nobody ships it via stock winit.

Caveats seen repeatedly in the sources [V unless noted]:
- **Offsets**: Android uses UTF-16 code-unit indices; winit uses UTF-8 byte offsets (rib in #4451; PR #4837 converts; Makepad adjusts for surrogate pairs; Slint passes byte offsets for preedit, see `props.preedit_offset` use in `androidwindowadapter.rs` L190-205 [I that it treats them consistently]).
- **Selection vs compose region vs surrounding text** are three separate things in Android; winit 0.30 has only a preedit span; 0.31 adds surrounding text but has no way to set the selection or arbitrary surrounding edits (rib, #4451).
- **App-initiated state pushes restart the IME connection** in GameTextInput (#4736 description): replacing its buffer restarts the connection, after which the keyboard forgets the word being composed and its shift state. Echoing an edit back must therefore be skipped when the buffers are already equal.
- **Cursor moves by tap while composing** can duplicate the preedit (nicoburns, #4451 bug list: "tapping to move cursor while typing causes the preedit to be duplicated").
- **Duplicate GameTextInput callbacks** on some devices: `'a'` then `'aa'` (android-activity #186, closed 2025-08-11, plausible AGDK lib double-load; also Bevy crate dedup).
- **"Done"/action key** semantic mismatch with winit `Commit` (rib; android-activity PR #216 added `TextInputAction` events to address it; winit #4801 maps it to Return).
- **Hide/show**: keyboard dismissed with Back while field remains focused cannot be re-summoned unless the app toggles IME off/on (winit `AlreadyEnabled`; Bevy workaround; Blitz #1633).
- **Autocorrect/prediction** need `getTextBeforeCursor`/`getSurroundingText`; returning null from `getExtractedText` makes some IMEs "turn off suggestions and gesture typing" (comment in Slint's Java helper, L~435) [V as a code comment].

---

## Q3. Blitz / Dioxus Native on Android

### Support claims [V]
- `DioxusLabs/blitz` main `da2f95b` (2026-11-18): CI builds `aarch64-linux-android` (`.github/workflows/ci.yml` L157-164, `cargo build --all`); README L23 links runnable Browser UI builds "(Windows / macOS / Linux / Android)"; `examples/counter` and `todomvc` have `[lib] crate-type=["cdylib"]`, `android-activity = { version = "0.6.0", features = ["native-activity"] }`, and a `MainActivity.kt.hbs` that extends **`android.app.NativeActivity`** (GameActivity line is commented out). `blitz-shell`/`dioxus-native` depend on `android-activity 0.6` with no backend feature chosen (the app chooses). Mobile support landed in Blitz PR #323 (merged 2026-01-23), whose checklist ticks "Soft keyboard (Android)" referencing android-activity #178 and winit #4451, and leaves "Safe area (Android)" unticked.
- Dioxus monorepo, `Cargo.toml` pins by tag [V via `git show`]: **v0.7.10** (2026-07-30) -> `blitz-shell = "0.2"`, `winit = "0.30.11"`, and `packages/native/Cargo.toml` has **no Android section** at all; **v0.8.0-alpha.3** (2026-10-16, on crates.io the same day) -> `blitz-shell = "=0.3.0-beta.4"`, `winit` workspace pin `=0.31.0-beta.3` (master `97adf79`, 2026-11-11, still `=0.31.0-beta.3`), and `packages/native/Cargo.toml` L126-127 has `android-activity = { version = "0.6", default-features = false }`. The README labels the renderer "Experimental". **Published crate**: crates.io `dioxus-native` versions (0.8.0-alpha.3, 0.7.10, ...) track the monorepo's version numbers, so the monorepo's `packages/native` is the published one [V via crates.io API]; the copy in the blitz repo (`packages/dioxus-native`, version 0.7.0) is a dev copy [I]. So: dioxus 0.7.x = Blitz 0.2 on winit 0.30 = no Android support declared and no `Ime` events; 0.8 alpha = Blitz 0.3 beta on winit 0.31 beta = Android compiles, soft keyboard shows, IME events still absent. Blitz itself: v0.3.0-beta.4 published 2026-10-16. `dx serve --platform android` is advertised for Dioxus generally (README L141), which is the WebView renderer by default [I]. A meta-issue "Android and IOS build" (dioxus #5794) and "Enable GameActivity" (dioxus PR #5162, open since 2026-01) exist.
- Blitz repo also carries an "Android NativeActivity accessibility and button clicks" PR #1539 and "Android safe area insets" PR #370 (both open) - Android is a work in progress, not a polished target [V that they are open].

### Text input / IME code [V]
- `packages/blitz-shell/src/lib.rs` L125-143: `set_ime_enabled(true)` -> `window.request_ime_update(ImeRequest::Enable(ImeEnableRequest::new(ImeCapabilities::new(), ImeRequestData::default())))`; `set_ime_cursor_area` -> `ImeRequest::Update(...with_cursor_area)`. Both are fire-and-forget (`let _ =`), so on Android they resolve to winit's `show_soft_input` and nothing else.
- `packages/blitz-shell/src/convert_events.rs` L28-34 + `window.rs` L653: maps `winit::event::Ime::{Enabled, Disabled, Preedit, Commit, DeleteSurrounding}` to `BlitzImeEvent`; `blitz-dom/src/node/text.rs` L802-835 applies them to a Parley `PlainEditor` driver (`set_compose`, `insert_or_replace_selection`); **`DeleteSurrounding` is a `TODO`** (the arm ignores both counts). So even if winit delivered Android Ime events, backspace/auto-correct replacement would be dropped until Blitz PR #1590 lands.
- Because winit-android never emits `Ime::*` (Q1), Blitz on Android receives only `KeyboardInput`. Result: ASCII typing and Done work (after the focus workaround in `apps/browser/MainActivity.kt`), CJK composition does not [I from V parts].
- Open Blitz IME PRs [V via PR API: author, created, all `merged=false`]: #1590 "Apply IME DeleteSurrounding requests" (petralithic, 2026-11-15; says Android via GameActivity depends on winit #4837; "Not verified on a device"), #1633 "Show the soft keyboard again when tapping the focused text input" (petralithic, 2026-11-17), #1513 "Underline an IME's composition" (krazyjakee, 2026-11-10), #1086 "Fire composition events from IME input" and #1084 "Re-send IME state for inputs focussed before the window is created" (seunghan91, 2026-10-07), #843/#844 IME enable/cursor-area fixes (nicoburns, 2026-09-08). None merged. (The 2026-11-16 dates in search results were bulk `updated_at`, not creation dates.)
- Blitz also ships `packages/parley_code_editor` with a winit IME example (`examples/editor.rs` L24, L144-148), desktop only [V].

### Verdict for Q3 [I]
Dioxus Native/Blitz lists Android as a build target only from the 0.8 alpha line (NativeActivity, CI-built, demo apps), and Blitz's lead maintainer knows the IME gap (nicoburns on winit #4451: on beta.2 + GameActivity the keyboard appeared but no text events arrived; on 2026-01-24 he describes basic typing working "with no IME at all" through a custom NativeActivity and asks whether no IME beats a half-baked one). CJK input is **not** supported on Android in 0.7.x or 0.8-alpha. The path to it is: (winit #4736/#4837 or a custom bridge) + GameActivity + Blitz #1590/#1513/#1086 + Parley preedit rendering.

---

## Q4. Minimum viable path for a self-drawn editor (cosmic-text-based)

### Why you cannot stay on key events
- [V, AOSP source] `BaseInputConnection.sendCurrentText()` (`core/java/android/view/inputmethod/BaseInputConnection.java` L831-868, fetched from android.googlesource.com main): in fallback mode, text that does not map to a single key is sent as `new KeyEvent(uptimeMillis, text, VIRTUAL_KEYBOARD, 0)`, a KeyEvent that carries a characters string.
- [V, source] The native side has no field for it: `GameActivityKeyEvent` (`android-activity/src/game_activity/ffi_aarch64.rs` L2270-2282) holds deviceId, source, action, eventTime, downTime, flags, metaState, modifiers, repeatCount, keyCode, scanCode only. [I] that NDK `AKeyEvent` (the NativeActivity path) has no characters accessor either, and [I] that NativeActivity's view really takes the BaseInputConnection fallback path; I did not trace either on a device.
- [V] `MatrixDev/android-ime-rs` README reaches the same conclusion: key events cannot carry non-Latin text or suggestions, so a Java `InputConnection` is unavoidable.
- Pinyin typically composes (preedit letters or candidates) before commit; it requires `setComposingText`/`commitText`/`finishComposingText` on a real `InputConnection`. [I; Gboard's exact call pattern not verified by me]

### Option A - stay on winit, use GameActivity + GameTextInput (android-activity 0.6.x)
- Rust API [V]: `AndroidApp::text_input_state()`, `set_text_input_state()`, `set_ime_editor_info()` (android-activity `src/lib.rs` L1071-1111 at v0.6.1) + `InputEvent::TextEvent`/`TextAction`.
- **No-fork route [V code, I that it works end to end]**: winit swallows the `TextEvent`, but `AndroidApp::text_input_state()` is a non-consuming read (`game_activity/mod.rs` L239-300, L745-747: with `take=false` it always calls `GameActivity_getTextInputState` and returns the *current* buffer, independent of the `textInputState` flag that winit's `input_events_iter` clears at L1088). The Bevy-crate workaround (`bevy_ui_text_input` #49) and the android-activity #252 reporter both poll it next to stock winit. Keep a clone of `AndroidApp` (winit exposes it via `EventLoopBuilderExtAndroid::with_android_app` / `ActiveEventLoopExtAndroid::android_app`), and on each `about_to_wait` (which winit does run after every poll batch that handled input, L312) compare the snapshot with your last-seen state and diff it into your editor; push state back with `set_text_input_state` only when the app changed text (to avoid the IME restart). Caveats: (i) winit logs a `warn!` per keystroke (L507); (ii) `about_to_wait` is the only hook, no dedicated wake-up/redraw (#4673 asks for a redraw on commit); (iii) `GameActivity_getTextInputState` is not thread-safe (code comment, issuetracker 294112477), so only call it from the glue thread; (iv) null-buffer UB/abort before the first state (#252/#254, open; debug builds); (v) the same snapshot-diffing problems #4736 solves (UTF-16 offsets, replace-vs-insert, composing region).
- Alternative: carry winit PR #4736/#4837 as a patch to get `Ime` events instead (fork maintenance, unmerged, unreviewed).
- Build cost: Gradle + `androidx.games:games-activity:4.4.0` AAR, Java toolchain; not "pure cargo".
- Semantics you must implement: a model of (text, selection, composing region) in UTF-16/UTF-8 conversions; diff snapshots into edits; avoid echo-resets that restart the IME connection (#4736).
- Known gaps: no `CursorAnchorInfo` (`requestCursorUpdates` not implemented -> candidate/handles positioning, [V per #4736]), keyboard-driven caret moves not reported, android-activity null-pointer UB before first state (#252/#254, open), duplicate callbacks on one device (#186).
- Pros: least Java; follows what upstream will converge on. Cons: depends on unmerged PRs; "not meant for fully-fledged text editor apps" (official wording).
- Effort [I]: about 3-5 days to a demo with the no-fork polling route (or the same with a patched winit), +1-2 weeks hardening on 3-4 real keyboards (Gboard, Sogou, Samsung, Baidu). Gboard's call pattern against GameTextInput's own `InputConnection` is still unobserved by me.

### Option B - own `View` + `InputConnection` in Java, bridged over JNI (Slint / Makepad pattern) - recommended for correctness
Architecture (observed in Slint and Makepad) [V]:
1. A small Java class (~800-1100 lines in the two references) `extends View/SurfaceView`, `onCheckIsTextEditor() = true`, `onCreateInputConnection(EditorInfo)` setting `inputType` (multi-line text, no password/URI), `imeOptions = IME_FLAG_NO_EXTRACT_UI | IME_FLAG_NO_FULLSCREEN` (+ `IME_ACTION_NONE` for a Markdown editor).
2. A Java-side `Editable` (Slint: `SlintEditable`, Makepad: shared `Editable`) as the **IME-facing source of truth**. `InputConnection` calls arrive on the UI thread and must be answered synchronously (`getTextBeforeCursor`, `getSurroundingText`, `getExtractedText`), so the Rust editor cannot be queried live. Keep composing spans in the Editable (`setComposingRegion`).
3. Batch-edit nesting (`beginBatchEdit/endBatchEdit`): notify Rust once at the outermost end.
4. JNI up: `onImeTextStateChanged(text, selStart, selEnd, composeStart, composeEnd)` (Makepad) / `updateText(...)` (Slint). JNI down: set the Editable from Rust when the user taps/moves the caret or the app changes the buffer; skip if equal (echo guard, Makepad `mLastSentText`); call `InputMethodManager.updateSelection` / `restartInput` only when the app actually changed text.
5. Windowing: a `NativeActivity` subclass is enough if the view is added via `addContentView` (Slint) and must be focusable; or keep `android-activity` and run the Java view alongside winit's surface. With android-activity 0.6.1 you get `AndroidApp::run_on_java_main_thread` (added 0.6.1, PR #232) and the optional `android_on_create` hook (PR #239) which make it easier to install the view from Rust before `android_main` [V].
6. Shipping the Java without Gradle: compile the Java with `javac` + `d8` in `build.rs` and embed `classes.dex` via `include_bytes!`, load with `InMemoryDexClassLoader` (Slint does exactly this: `build.rs` Dexer, `javahelper.rs` L36/L308; `android-ime-rs` does the same). This keeps the "pure cargo" flow but still needs Android SDK build-tools (`d8`) at build time.
7. Rust side: convert UTF-16 indices to the editor's offsets; render preedit with underline; position candidate window via `CursorAnchorInfo` (Slint builds one in Java, L379-387) so Gboard's inline suggestions follow the caret.

Effort [I]: 1 week for a Slint/Makepad-style core (Java ~700-900 lines, Rust JNI ~300-500 lines) if you read those designs; 2-3 weeks to reach "daily-driver" with: backspace re-composition, selection handles/magnifier, hardware keyboard + IME mix, split-screen/insets, IME restart on focus change, surrogates/emoji, voice input, clipboard menu. Plan a real-device test matrix (Gboard Pinyin 9-key/26-key, Sogou, Samsung Keyboard, a Japanese IME).
Licence: Makepad (MIT) and `android-ime-rs` (MIT/Apache) are reusable with attribution; Slint's Java is GPL/commercial/royalty-free-licence only - design reference only.

### Option C - hide an invisible native `EditText` and mirror it
Classic fallback (Flutter-era, browsers' hidden `<textarea>`; winit's FEATURES discussion in #1823 mentions "winit will implement a fallback using a hidden text input" [V as a quote by torokati44, 2024-10-09]). Least custom `InputConnection` code, worst fidelity: selection/caret/handles are double-owned, and any Rust-side edit must be pushed back through `setText`. I would not choose it for a Markdown editor [I].

### Interaction with cosmic-text [V/I]
- `cosmic-text` (0.19.0, 2026-04-22) editors (`src/edit/{editor.rs,mod.rs,syntect.rs,vi.rs}`) contain **no** preedit/composition/IME concept (rg for preedit/compos/ime over editor.rs and mod.rs: 0 hits) [V]. You must keep the preedit span outside the cosmic-text buffer or inject it as a styled run and remove it on commit/cancel. Blitz uses Parley's `PlainEditor` driver `set_compose` instead [V], which is a reason to evaluate Parley for the editor widget.
- Self-drawn path (a) therefore owns: preedit rendering + underline, caret/selection mapping, UTF-16<->UTF-8 mapping, candidate-window anchoring, and the Android bridge.

### Pitfalls checklist (cross-checked across the sources above)
UTF-16 vs UTF-8; surrogate pairs (emoji split by `deleteSurroundingText`); IME restart on app-pushed state; composing region replaced by app echo; stale echo (`'a'` then `'aa'`); keyboard dismiss/show with focus unchanged; `IME_ACTION` vs newline in multi-line; password/URI input types turn off suggestions; `getExtractedText == null` disables gesture typing; null `text_UTF8` pre-first-state (GameActivity); `InputConnection` callbacks run on UI thread while app logic runs on the glue thread; Android 15+ edge-to-edge / `windowSoftInputMode=adjustResize` interplay with insets (Makepad's `MakepadActivity.java` has extensive inset/IME-animation handling, L100-240; Blitz PR #370 and android-activity PR #257 on insets are open).

---

## Q5. Linux and Windows (winit 0.30.13 / 0.31 master)

**Windows - IMM32 [V]**: `winit-win32/src/ime.rs` uses `ImmGetContext`, `ImmGetCompositionStringW`, `ImmSetCompositionWindow`, `ImmSetCandidateWindow`, `ImmAssociateContextEx` (L10-11, L25, L76-100); events emitted in `event_loop.rs` L1659-1702. Issues: #4843 "Support TSF" (open 2026-11-17: IMM32 cannot move the open candidate window on scroll without new composition text; TSF's `OnLayoutChange` can), #4508 `KeyboardInput` still emitted while IME allowed (madsmtm: "should be treated as a bug"; workaround: filter `NamedKey::Process`), #4746 caret end when `GCS_CURSORPOS` not reported (PR open), #4798 lock release before IMM calls (PR open), #4772 UTF-16 cursor offsets around surrogates (**merged** 2026-10-21, commit `52985f20`, contained in v0.31.0-beta.4 [V via ancestry check], so 0.30.x users lack it), #2569 `set_ime_position` after toggling `ime_allowed` (open, MS Japanese IME), #2780 Sogou window placement (open). Verdict: usable for Pinyin/Microsoft IME; third-party IMEs and scrolling candidate placement have rough edges. Chromium-class behaviour needs TSF (not planned in winit, only an issue).

**Linux Wayland - text-input-v3 [V]**: `winit-wayland/src/seat/text_input/mod.rs` (zwp_text_input_manager_v3 / zwp_text_input_v3). Works with IBus/Fcitx5 via compositor. Issues: #4510 Wayland `Commit` not emitted for digits/symbols under IBus Hangul (an issue, closed as completed 2026-03-29; fix commit not traced), #4747 PR (merged 2026-10-12) only destroys the text input when the seat is removed, #4412 "New IME API is too restrictive" (open; cursor area must be supplied up front; dhardy/dcz-self discussion; 2026-04-29). `Ime::DeleteSurrounding` needs surrounding text to be provided, per kchibisov (#1497). Verdict: works; the best-behaved desktop path.

**Linux X11 - XIM only [V]**: `winit-x11/src/ime/{inner,input_method,context}.rs` use `XOpenIM`/`XCreateIC`. Issues: #4839 (open 2026-11-16, winit 0.30.13, ibus 1.5 + libpinyin: synthetic keycode-0 KeyPress -> `Xutf8LookupString` empty, CJK commit never reaches the app; single report, uninvestigated, [U] whether reproducible), #4777 (open: moving `set_ime_cursor_area` while an engine forwards keys garbles Vietnamese Telex; egui calls it on every caret move), #4525 (Fcitx5 key-release events leak during composition), #3092 cannot disable IME/set position on X11, PRs #4803/#4802 backport the cursor-area/caret-spot fix to 0.30.x, #4727 restore IME focus after IC replacement. Verdict: works for the common Fcitx5/IBus-over-XIM case but is the most fragile; recommend Wayland-first on Linux and treat X11 CJK as "needs testing per IME". No GTK-IM-module / DBus (fcitx5/ibus native frontends) path in winit, only XIM [I].

**macOS** (out of scope): NSTextInputClient; #4524 Korean hanja candidate window, #4526 key-release leak, #4693 Korean IME cold-start (PR open) - noted only because the same code paths (`Ime::Preedit`) matter for Pinyin.

---

## Decision-relevant takeaways

1. **(b) Dioxus Native / Blitz does not currently solve CJK on Android.** The fix is gated on unmerged winit PRs (#4451 from Dec 2025 onward, #4736 from Oct 2026, #4837 from Nov 2026; authors rib, nicoburns, SergioRibera, petralithic) plus unmerged Blitz PRs (nicoburns, seunghan91, krazyjakee, petralithic), and on a GameActivity switch (Blitz's examples use NativeActivity). Several contributors are active but none of it has maintainer review or a merge; treat Android CJK there as a project you would be doing yourself.
2. **(a) self-drawn stack faces the same Android gap**, but you control the design: build the Android text-input layer once (Option B) and keep winit only for the desktop IME paths (`Ime::Preedit/Commit`). The desktop semantics (preedit span + commit) are a subset of the Android model (text + selection + composing), so define the editor's IME interface around the Android model (surrounding text, selection, composing range, UTF-16 aware) and adapt winit's events to it, not the reverse.
3. Any serious design should keep the IME boundary outside the UI toolkit (own `ImeBridge` trait: `set_surrounding(text, sel, composing)`, events `Preedit/Commit/DeleteSurrounding/SetSelection/Action`), so you can swap winit-based Ime, a JNI bridge, or Wayland/Windows paths without touching the editor.
4. If a spike is worth running: build the smallest bridge (either option A polling, or `NativeActivity + embedded-dex SpikeInputView` following Makepad's MIT code) that logs `setComposingText/commitText/finishComposingText/deleteSurroundingText/setComposingRegion` sequences from Gboard Pinyin on a real phone. That one log answers the biggest remaining uncertainty (Gboard's call pattern) in a day.

## Not verified / limits of this research
- No device or emulator run; all behaviour claims are from source, PR descriptions and issue text. PR bodies by individual contributors (#4736, #4837, Blitz PRs, android-activity #255) are self-reported test results.
- Gboard Pinyin/Sogou call sequences (which `InputConnection` methods, composing region contents) were not observed.
- I did not read all Slint/Makepad Java in full; claims about them are from the portions cited.
- GitHub search results are incomplete (rate-limited/flaky GraphQL once); there may be additional relevant winit/Bevy/egui threads not surfaced. No Discord/Zulip content was read.
- egui/Bevy/Freya "gets no Ime events on Android" is inferred from winit 0.30.13 behaviour (verified) plus their dependency pins (verified); not tested.
- Dioxus mobile (WebView) behaviour on Android IME is assumed standard WebView behaviour [I].

## Primary links
- Pinned source permalinks (line numbers in this note refer to these revisions):
  - winit 0.31.0-beta.4: https://github.com/rust-windowing/winit/blob/v0.31.0-beta.4/winit-android/src/event_loop.rs (L272-281 input loop, L312 about_to_wait, L456 KeyEvent, L507 unknown-event warn, L995 `set_ime_cursor_area`, L997-1021 `request_ime_update`, L1027 `set_ime_purpose`); same lines on master `f0abec90`
  - winit 0.30.13: https://github.com/rust-windowing/winit/blob/v0.30.13/src/platform_impl/android/mod.rs (L451 to_text, L477 unknown-event warn, L916-926 IME)
  - android-activity 0.6.1 (`b4ddf059`): https://github.com/rust-mobile/android-activity/blob/v0.6.1/android-activity/src/game_activity/mod.rs (L239-300 `text_input_state(take)`, L745 public read, L1086-1097 TextEvent/TextAction) and .../native_activity/mod.rs (L435-455 no-op text input); `src/lib.rs` L1071-1111
  - Blitz `da2f95b`: https://github.com/DioxusLabs/blitz/blob/da2f95b1e7068679ba785493468fd0d2ce035a24/packages/blitz-shell/src/lib.rs (L125-143), `packages/blitz-dom/src/node/text.rs` (L802-835), `examples/counter/MainActivity.kt.hbs`
  - Dioxus tags: https://github.com/DioxusLabs/dioxus/blob/v0.7.10/Cargo.toml, https://github.com/DioxusLabs/dioxus/blob/v0.8.0-alpha.3/packages/native/Cargo.toml
  - Slint `c205e2f7`: https://github.com/slint-ui/slint/tree/c205e2f733e7432684372297a5782862f99ddae7/internal/backends/android-activity
  - Makepad `506ec051`: https://github.com/makepad/makepad/tree/506ec05105b9adb08d1d21f9879df181b5244ea7/tools/cargo_makepad/src/android/java/dev/makepad/android
- AOSP BaseInputConnection.sendCurrentText: line numbers are from `refs/heads/main` as fetched 2026-11-18 (not pinned).
- winit issues/PRs (state as read via the GitHub API on 2026-11-18): https://github.com/rust-windowing/winit/issues/1497, /issues/2305, /issues/1823, /issues/2293, /issues/4126, /issues/4231, /issues/4412, /pull/4451, /pull/4459, /pull/4736, /pull/4837, /pull/4801, /pull/4673, /pull/3787; desktop: /issues/4843, /4839, /4777, /4525, /4508, /4510, /4524
- android-activity: https://github.com/rust-mobile/android-activity (issues #18, #44, #186, PRs #178, #216, #252, #254, #255); CHANGELOG 0.6.1
- GameTextInput docs: https://developer.android.com/games/agdk/add-support-for-text-input
- AOSP BaseInputConnection: https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/view/inputmethod/BaseInputConnection.java
- Blitz: https://github.com/DioxusLabs/blitz (`packages/blitz-shell/src/lib.rs`, `packages/blitz-dom/src/node/text.rs`, `examples/counter/`, `apps/browser/MainActivity.kt`, PRs #323, #1590, #1633, #1513, #1086)
- Slint Android backend: https://github.com/slint-ui/slint/tree/master/internal/backends/android-activity
- Makepad Android Java: https://github.com/makepad/makepad/tree/main/tools/cargo_makepad/src/android/java/dev/makepad/android
- android-ime-rs: https://github.com/MatrixDev/android-ime-rs
- Bevy: https://github.com/bevyengine/bevy/issues/13822; egui: https://github.com/emilk/egui/issues/2893, /5590; Freya: https://github.com/marc2332/freya/issues/2494; iced: https://github.com/iced-rs/iced/issues/302, https://github.com/Santuzius/iced_android


---

# All-Rust Android feasibility (appended 2026-11-18)

**Supersedes / corrects earlier parts of this note**: (1) Summary line 5 and Option B (Q4) speak of "a small Java layer"; the answer is now "generated dex, no hand-written Java". (2) Option B step 6 says `javac` + `d8` run in `build.rs`; with the `smali` crate neither is needed. (3) Q4 "Why you cannot stay on key events" labelled the NDK `AKeyEvent` having no characters accessor as [I]; it is now [V] (section B). (4) Q4 effort figures are reconciled in section E.

Question from the owner: can the Android side of the self-drawn client (winit + softbuffer + tiny-skia + cosmic-text) be done with **no Java/Kotlin source of our own and ideally no Gradle**? Same labels: **[V]** verified from source/docs/tool output I ran or read, **[I]** inferred, **[U]** unverified. Nothing here was run on a device or emulator (none available; the local SDK has only build-tools 37.0.0, NDK r30 and a JDK, no platforms/emulator/system images).

## A. Short answer

1. **Zero-bytecode is possible but crude; near-zero is the sweet spot.** Everything an IME needs lives in Java framework classes (`View.onCreateInputConnection`, `InputConnection`). The NDK has nothing for composition [V]. Two all-Rust routes exist:
   - **A0, zero custom bytecode**: create a hidden framework `EditText` over JNI, let the platform's own `EditableInputConnection` talk to Gboard/Sogou, and poll its `Editable` (text, selection, composing span) from Rust on the UI thread [I; mechanism verified in AOSP source, never tried by me].
   - **A1, about 2.6 KB of generated bytecode**: two tiny Dalvik classes (a `View` subclass and a class that implements `InputConnection` directly; every overridden method is `native`), assembled by a Rust crate with no JDK, loaded with `InMemoryDexClassLoader` (API 26+), bound with `RegisterNatives`. [V that the dex assembles and validates with dexdump/d8; U that ART runs it]
2. **"No JDK, no Gradle" is achievable for the build** if we replace `javac`/`d8`/`apksigner.jar` with Rust (dex: `smali` crate [V assembled and checked with dexdump/d8]; APK assembly + v2 signing: xbuild's `apk` crate [V code read, not run], with `rust-apk` and `apksig-rs` as unreviewed newer alternatives [U]). Only the NDK clang linker (and optionally the native `aapt2`/`zipalign`/`adb`) remain. The end-to-end pipeline was not built [U].
3. Not possible: calling any IME function from the NDK, defining a class from JNI (`DefineClass` is a stub on ART), or using GameTextInput/GameActivity without Google's Java (AAR) classes. [V]
4. Real-device testing (Gboard Pinyin, Sogou, plus Samsung/Xiaomi keyboards) is still mandatory and decides between A0 and A1. [I]

## B. Q1: NDK APIs and GameTextInput

**NDK exposes no IME/composition API beyond show/hide** [V]:
- NDK **r30** (`30.0.16248370`, local install). I grepped all 65 headers in `sysroot/usr/include/android/` for `ime|inputmethod|composing|InputConnection|TextInput|softinput`: the only hits are `ANativeActivity_showSoftInput` / `ANativeActivity_hideSoftInput` (`native_activity.h` L283-332, both thin wrappers over `InputMethodManager`, flags only) and two comments in `input.h` (L222 "coming from an IME", L1541 `AInputQueue_preDispatchEvent`, which lets the IME see key events first).
- `libandroid.map.txt` in AOSP `frameworks/base/native/android/` (fetched from `refs/heads/main`, 438 lines): IME symbols are only those two `ANativeActivity_*` functions; entries tagged `introduced=33` (Tiramisu), `UpsideDownCake` (34), `VanillaIceCream` (35) and `introduced=36` are choreographer/surface/display-LUT/performance-hint/AWorkDuration/ASessionCreationConfig, none text-related. So **no Android 14-16 NDK addition touches text input**. (The public revision-history page I fetched listed r27-r29 with no IME APIs; r30 exists locally, I did not find its release notes.)
- `AKeyEvent_*` accessors in `input.h` are: action, flags, keyCode, scanCode, metaState, repeatCount, downTime, eventTime. **No characters/unicode accessor** [V]. Combined with AOSP `BaseInputConnection.sendCurrentText()` (earlier section) this upgrades the earlier inference: on the NativeActivity key-event path a CJK commit (`KeyEvent(..., characters, ...)`) has nowhere to be read natively. `GameActivityKeyEvent` has no characters either [V earlier].
- **Why `showSoftInput` alone fails on NativeActivity [V]**: `NativeActivity.java` (AOSP main) creates `NativeContentView extends View` (class at L113) and never overrides `onCheckIsTextEditor` / `onCreateInputConnection` (grep: no hits for either in the file). The `View` defaults return false/null (`View.java` L17459, L17482), so the IMM has no editable view to serve, hence "view ... is not served" (winit #4126).

**GameTextInput without the androidx `GameActivity` Java class: no** [V]:
- The official guide's standalone mode still needs a Java `InputEnabledTextView` plus the Jetpack `games-text-input` **AAR** ("contains the Java classes and the C source code"); "mutually exclusive" with GameActivity's integrated copy.
- The C++ side does `FindClass("com/google/androidgamesdk/gametextinput/InputConnection")` and `.../State` (`gametextinput.cpp` L194-199 in android-activity's vendored copy), and `GameActivity.cpp` references `com/google/androidgamesdk/GameActivity` and `androidx/core/graphics/Insets` (L1158-1160).
- android-activity vendors **only the C/C++** (`android-games-sdk/`: `find -name '*.java'` returns nothing; `build.rs` compiles `GameActivity.cpp`, `GameActivityEvents.cpp`, `gametextinput.cpp` via `cc`). The Java half (activity extends AppCompatActivity, plus androidx dependencies) must come from Google Maven via Gradle (also stated in winit's docs, earlier section).
- [I] Theoretically the AAR's `classes.jar` could be pre-dexed once and embedded, but the activity class pulls AppCompat/core/fragment, so this is a worse deal than our own two classes. **Not recommended.**

## C. Q2: implementing `InputConnection` without writing Java

### C1. What cannot work, and why [V unless marked]
- **JNI `DefineClass`**: ART's implementation is `LOG(WARNING) << "JNI DefineClass is not supported"; return nullptr;` (`art/runtime/jni/jni_internal.cc` L668-671, AOSP main). A class can only enter ART via a dex (class loader), never from raw class bytes through JNI.
- **`java.lang.reflect.Proxy`**: works on ART for interfaces (jni-min-helper's `DynamicProxy` relies on it, see below) but (a) needs an `InvocationHandler` *instance*, and the only way to get one that calls Rust is a compiled class (jni-min-helper ships exactly one: `InvocHdl`, 1.8 KB `.class` / the whole `classes.dex` with 3 classes is 3688 bytes); (b) `View` and `BaseInputConnection` are **classes**, not interfaces, and the IME contract requires `View.onCreateInputConnection` to be *overridden*, which a proxy cannot do. A proxy can implement the `InputConnection` interface once a subclass of `View` returns it, but the subclass is the unavoidable part. [V for the API facts, I for the conclusion]
- **Reflection/hidden APIs** to bolt a connection onto an existing `View`: no public setter exists for the creation callback [V from `View.java`]; hidden-API use is not an option on 14-16 [I].

### C2. How the existing projects get their bytecode [V, read in source]
| Project | Source language | Build-time tools | Result shipped |
|---|---|---|---|
| **android-ime-rs** (MatrixDev, MIT/Apache, 2026-01-30, 16 stars) | `ImeView extends View` (440 lines Java, 15 `native` methods, `registerNatives` from Rust) | Gradle once, by the library author | **11,832-byte `classes.dex` committed** (`android-ime/src/sys/classes.dex`) and `include_bytes!`'d; consumers need no JDK. Loaded via `InMemoryDexClassLoader(parent = thread context loader)` (`r2j.rs` L170-194). Test app is built with plain `cargo apk run`. Caveat: the `Vec` backing the direct `ByteBuffer` is a local, dropped after the call (use-after-free risk, jni-min-helper leaks/keeps it `'static` on purpose, `android.rs` L56-60). |
| **jni-min-helper** 0.4.7 (2026-08-02, ~316k downloads) | `InvocHdl`, `BroadcastRec`, `RunOnce` (small Java) | `build.rs` uses `android-build` (`javac` + `d8`) and **falls back to a committed prebuilt `classes.dex` (3688 B)** with a warning if the toolchain fails (`build.rs`) | `InMemoryDexClassLoader` on API>=26; **file-based `DexClassLoader` below 26** (`android.rs` L47-95) |
| **Slint** | `SlintAndroidJavaHelper.java` (1154 lines) | `build.rs` with `android_build::{JavaBuild, Dexer}`: **JDK + d8 required** | embedded `classes.dex` via `include_bytes!`, `InMemoryDexClassLoader` (`javahelper.rs` L36, L308) |
| **Makepad** | ~7.7k lines of Java in `tools/cargo_makepad/.../java/` | `cargo makepad android` **downloads its own OpenJDK 17.0.2, aapt2, zipalign, apksigner.jar, d8.jar** (`sdk.rs` L89-92, L502-526, L738-752) | Activity-based app, not NativeActivity |
| **robius-*** (e.g. `robius-authentication`) | one small Java class | `build.rs` runs `javac` then `java -cp d8.jar com.android.tools.r8.D8` via `android-build` (`android-build` README + `robius-authentication/build.rs`) | needs JDK at build time |
| **SDL** (reference, Zlib) | `SDLInputConnection extends BaseInputConnection` (136 lines, native hooks `nativeCommitText`, ...) | Gradle | proves the connection can be very small |

So: every project needs *some* bytecode; the JDK is only needed by those that compile Java at build time. The cheapest model is **android-ime-rs's: commit the dex, never run javac for users**.

### C3. Smallest unavoidable bytecode, and generating it with Rust (no JDK) [V experiment, scratchpad only]
**Design decision: implement the `InputConnection` interface directly, do not subclass `BaseInputConnection`** [I, supported by two code reads]. A `BaseInputConnection` subclass inherits about 20 public methods that operate on its own internal `Editable` (`getEditable()` is used by `commitText`, `deleteSurroundingText` and the code-point variant, `finishComposingText`, `getCursorCapsMode`, `getTextBefore/AfterCursor`, `getSelectedText`, `getSurroundingText`, `setComposingText/Region`, `setSelection`, `replaceText`, `takeSnapshot`, `sendCurrentText`; `BaseInputConnection.java` L215-1087 [V grep]). Any method we forget to override would silently run against an empty or stale Java buffer while the real text is in Rust. SDL, Makepad and Slint accept this by keeping a real Java `Editable` in sync. **android-ime-rs (a device-run PoC) instead has `InnerInputConnection implements InputConnection` (modelled on Compose's `RecordingInputConnection`) and every method calls a native that reads or writes a Rust-side `AndroidImeEditable` (text + selection + composition under an `RwLock`)** (`ImeView.java` L170-440, `android-ime/src/editable/mod.rs`) [V code]. That is the precedent for "state in Rust, no Java Editable"; it is a PoC with a modest user base, not a production proof [U quality].

Interface facts [V, AOSP `InputConnection.java`, 1465 lines, main branch]: **26 abstract methods** (`getTextBeforeCursor`, `getTextAfterCursor`, `getSelectedText`, `getCursorCapsMode`, `getExtractedText`, `deleteSurroundingText`, `deleteSurroundingTextInCodePoints`, `setComposingText`, `setComposingRegion`, `finishComposingText`, `commitText`, `commitCompletion`, `commitCorrection`, `setSelection`, `performEditorAction`, `performContextMenuAction`, `beginBatchEdit`, `endBatchEdit`, `sendKeyEvent`, `clearMetaKeyStates`, `reportFullscreenMode`, `performPrivateCommand`, `requestCursorUpdates(int)`, `getHandler`, `closeConnection`, `commitContent`) and about a dozen `default` ones added in later API levels (`getSurroundingText` built from the two getters, the `TextAttribute` overloads of `setComposingText/setComposingRegion/commitText`, `requestCursorUpdates(int,int)`, `replaceText`, `takeSnapshot`, `performSpellCheck`, the handwriting-gesture methods, `setImeConsumesInput`). Defaults need no implementation, so the class should stay valid across Android 14-16 [I]. (My extractor regex mis-parsed the two getters because of `@IntRange(from = 0)`; I added them by hand: 24 + 2 = 26.)

Dex layout [I design, V built]:
- `dev/spike/RView extends android.view.View`: ctor `(Context)` (one `invoke-direct`), `native boolean onCheckIsTextEditor()`, `native InputConnection onCreateInputConnection(EditorInfo)`, field `long handle`.
- `dev/spike/RConn implements InputConnection` (superclass `Object`): ctor `()` and the 26 abstract methods, all `native`. Rust implements them on the **UI thread** against a `Mutex`/`RwLock`-protected IME state and wakes winit through an `EventLoopProxy`. Trivial methods (`commitCompletion`, `commitCorrection`, `clearMetaKeyStates`, `reportFullscreenMode`, `performPrivateCommand`, `commitContent`, `getHandler`, `closeConnection`) could instead be two-instruction Dalvik stubs (`const/4 v0, 0` / `return v0`) to save native registrations [I].

Experiment (done on this Mac; no JDK used to generate the dex):
- Crate **`smali` 0.6.2** (azw413; crates.io: "pure rust ... dex file reader and writer"; 17 releases, last push 2026-08-05, 21 stars, 0 open issues). Smali text in, dex out, via the crate's own pattern (`find_smali_files` + `DexFile::from_smali(..).to_path(..)`).
- **Interface-direct variant (final): `out2.dex` = 2632 bytes**, 2 classes, 32 method ids, 28 `PUBLIC NATIVE` methods (26 + 2). `dexdump -f` shows `Interfaces: #0 'Landroid/view/inputmethod/InputConnection;'`; `dexdump -c`: **"Checksum verified"**; after the 035 patch below, **`d8 --min-api 26 --no-desugaring` re-emits it (2604 bytes) without errors** [V]. (An earlier `BaseInputConnection`-subclass variant with 14 overrides was 1832 bytes; superseded.)
- **Limit of this validation [V]**: `d8` ran **without `android.jar`**, so nothing machine-checked that our override descriptors match the framework. I typed the descriptors from the AOSP source text (`InputConnection.java`, `View.java`) by script and by eye. ART would surface a mismatch only as `AbstractMethodError`/`UnsatisfiedLinkError` at call time. CI should run `d8 --lib android.jar` or load the dex on an emulator.
- **Gotcha [V]**: the crate writes dex **version 039**. D8 (R8 9.2.4) rejects it for `--min-api 26`: "Dex file with version '39' cannot be used with min sdk level 'Android O'". Patching the header to `035` and recomputing SHA-1 (over bytes 32..) and Adler-32 (over bytes 12..) fixes it for D8 and `dexdump -c` [V]. Whether ART on API 26/27 would load a 039 dex is [U]; patching to 035 is cheap insurance [I].
- Not tested: loading on ART, `RegisterNatives` onto native-declared methods (a native method overriding a framework `View` method is legal bytecode but unusual [I]), IME interaction [U]. Fallback if ART or an OEM objects: ordinary Java-shaped stubs (a non-native `onCreateInputConnection` calling one private `native` helper), also expressible in smali ops, still about 3 KB [I].
- Maturity risk of `smali` as a build dependency: single maintainer, small user base [V]. Mitigation: **commit the generated dex plus the smali sources, regenerate in CI and check with `dexdump -c`**, so a crate regression never blocks a build.
- Hand-writing a dex emitter (header, string/type/proto/method ids, class_data, checksums) is about 300-400 lines [I]; not needed if `smali` holds up.

**Smallest unavoidable bytecode** [I from the above]: about **2.6 KB, 2 classes, two constructors' worth of instructions**. A0 below needs none.

### C4. A0: zero-bytecode hidden `EditText` mirror [I; no one in the evidence set has shipped it in Rust]
- Via JNI only (all framework classes): on the UI thread (`AndroidApp::run_on_java_main_thread`, android-activity 0.6.1 PR #232 [V], Activity from `AndroidApp::activity_as_ptr()` [V in `lib.rs` L848/L1360]) `new EditText(activity)`, `setImeOptions(IME_FLAG_NO_EXTRACT_UI|IME_FLAG_NO_FULLSCREEN)`, `setInputType(...)`, `activity.addContentView(editText, LayoutParams(1,1))`, `setAlpha(0)`, focus, `InputMethodManager.showSoftInput(editText, 0)`. The platform's own `EditableInputConnection` then handles every IME call, so **Gboard/Sogou compatibility comes from AOSP, not from our code**.
- Observation without a `TextWatcher` (which would be an interface needing a handler class): poll `editText.getText()` (the `Editable`), `Selection.getSelectionStart/End`, and `BaseInputConnection.getComposingSpanStart/End(Editable)` (**public static, exist in AOSP**, `BaseInputConnection.java` L151-156 [V]) from a UI-thread callback each frame, or on winit's `about_to_wait`. Rust-initiated changes (tap to move caret, programmatic edits) go back via `setText`/`setSelection`; `TextView` itself calls `InputMethodManager.updateSelection`, so the IME stays in sync.
- Pros: nothing to compile, nothing to commit, largest IME-compat surface. Cons [I]: polling latency and a UI-thread hop per frame (reading `Editable` off the UI thread is racy); double ownership of text (mirror only the current paragraph/window, never the whole document); no IME-visible control over `CursorAnchorInfo`/extracted text beyond what `EditText` does; hardware-keyboard events still arrive through the native input queue, not the `EditText`. NativeActivity's `takeInputQueue` means touches never reach the EditText, which is fine here.
- Role: the cheapest **first spike** (half a day) to learn what Gboard Pinyin/Sogou actually do to the `Editable` (composing span contents and when it is cleared), and a fallback if A1 misbehaves.

## D. Q3: APK packaging without Gradle/JDK (state as of 2026-11-18)

Needed in the APK for a NativeActivity app with `hasCode="false"` and our dex embedded in the `.so`: binary `AndroidManifest.xml`, `lib/<abi>/lib<name>.so`, optionally `resources.arsc`/icons, a v2+ signature. No `classes.dex` is needed in the APK (class loading happens at runtime from memory). [I; `hasCode` default in cargo-apk is `false`, `ndk-build/src/manifest.rs` L72-74 with `#[serde(default)]`, and android-ime-rs's test app runs this way [I that it works]; on-device confirmation [U].]

| Tool | Last activity (read via GitHub/crates.io) | What it needs besides Rust+NDK | Verdict |
|---|---|---|---|
| **cargo-apk** (rust-mobile) 0.10.0 on crates.io (2023-11-30); repo pushed 2026-11-12 (default `target_sdk_version` bumped to 36), 40 open issues | SDK `aapt` (not aapt2), `zipalign`, **`apksigner` (a Java program)** and `keytool` from a JDK for the debug keystore (`ndk-build/src/apk.rs` L77-251, `ndk.rs` L384-423) [V] | needs a JRE/JDK; no dex handling; maintained slowly |
| **cargo-apk2** 1.5.0 (mzdk100, 2026-10-17, 47 stars) | adds JVM-source-to-dex (needs JDK), `use_aapt2` option; still SDK aapt/aapt2 + zipalign + apksigner [V from its README and `ndk-build2/src/apk.rs`] | JDK for signing/dex | active fork, JDK-dependent |
| **cargo-rapk** 0.25.1 (mlm-games, 2026-11-02, 3 stars, 1 open issue) | requires `aapt`+`zipalign` for APK (`apk.rs` L278), JDK/`javac`+`d8` only if `java_sources` is used; 16 KiB zipalign support documented [V README] | SDK build-tools; very young |
| **xbuild** (rust-mobile): `apk` crate 0.4.0 inside the repo | repo last commit **2025-08-15**, pushed 2026-07-21, 82 open issues; crates.io release is 0.2.0 from **2022-12-21** (install from git) [V]. The `apk` crate is **pure Rust**: manifest -> binary XML, `resources.arsc` compiler (`res.rs` 1284 lines, `compiler/`), `Apk::add_dex`, `add_lib` (libs added `Compressed`, not 16 KiB-aligned/stored [V `lib.rs` L100-107]), and **APK signature scheme v2 writer** with RSA-PKCS1v15-SHA256 (`sign.rs`, block id `0x7109871a`; v3 block parsed, verify supported) [V]; uses `rsa 0.7`, `rasn 0.6` (old) | `import_apk(android.jar)` needs an SDK platform only when adding resources/icon; Gradle only for AAB. | **Best existing pure-Rust assembler, but stalled.** Pin by commit, expect to vendor. |
| **rust-apk** 1.0.0 (crates.io 2026-10-19, 318 downloads, no repo link) | docs.rs summary (from a fetch that was itself hedged on v2 vs v3 and on binary-XML output): "Build, align, sign, verify, and inspect Android APKs in pure Rust"; derives from xbuild's `apk` at commit `e67b501`; v3 signing, RSA/P-256/P-384, no v4; simple resources only [U beyond the description] | no external tools claimed; JKS/PKCS#12 optional | brand new, unreviewed; treat as xbuild fork [U quality] |
| **apksig-rs / apksigner** 1.0.2 (rodroidmods, 2026-11-03; 4 commits, 0 stars) | README: "one-to-one port of AOSP apksig", differential test claims (368/376 verify fixtures match, 32 RSA signed APKs byte-identical) [V as claims; U independently] | none | promising pure-Rust *signer*, too new to trust blindly |
| **cargo-ndk** | only builds `.so` with the NDK linker | n/a | fine as the compile step (or plain `cargo` + `[target.*] linker` pointing at `.../aarch64-linux-android26-clang`) |

Facts about the build host [V local]: build-tools 37.0.0 has native `aapt2`, `aapt`, `zipalign`, `dexdump`; **`d8` and `apksigner` are Java launchers**. So with an SDK present but no JDK we can still use `aapt2` (compile/link the manifest) and `zipalign`, but not `apksigner`/`d8`: signing then needs xbuild-`apk`/`rust-apk`/`apksig-rs` and the dex needs `smali`. `adb` is native.

Other packaging constraints [I from docs/crates]: Android 15+ 16 KiB page-size devices need ELF segments aligned to 16 KiB (NDK r28+ default; earlier NDKs need `-Wl,-z,max-page-size=16384`, as in android-ime-rs's `.cargo/config.toml`); Play requires zip alignment of stored libs too (cargo-rapk README), which xbuild's `Compressed` libs do not provide, irrelevant for sideloading. APK v2 signing is accepted for minSdk >= 24; for minSdk 21-23 a v1 (JAR) signature is also required [I, from the AOSP signing scheme, not re-fetched].

Android 14+ "Safer dynamic code loading" requires **files** loaded dynamically to be read-only [V, developer.android.com behavior-changes-14]; `InMemoryDexClassLoader` (API 26, `ByteBuffer` ctor, 27 for arrays, 29 for library path [V]) loads from memory and never touches a file, so the rule does not apply [I]. Keep the buffer alive for the class loader's lifetime [V: jni-min-helper requires `'static`].

## E. Q4: Verdict and plan

**Recommended path: "A1 with A0 as the first spike", i.e. minimal generated bytecode, everything else Rust.**
1. **Spike 0 (about 0.5 day, zero bytecode, A0)**: hidden `EditText` over JNI in a `NativeActivity` (`hasCode=false`) APK. Log every `Editable`/composing-span change while typing Chinese with Gboard Pinyin and Sogou. Answers: does IME even attach in this setup, what do preedit/commit/backspace-recompose look like.
2. **Spike 1 (2-4 days, A1)**: `smali`-generated dex (RView + RConn, version patched to 035), `InMemoryDexClassLoader`, `RegisterNatives`, log the `InputConnection` call sequence from Gboard Pinyin and Sogou. Compare with Spike 0.
3. **Build (1-2 weeks)**: Rust IME state machine behind the `InputConnection` natives (UTF-16 <-> UTF-8, surrounding-text window, composing range, `restartInput` avoidance, `CursorAnchorInfo`, `performEditorAction`), `EventLoopProxy` wake-ups into winit, Rust-side preedit rendering with cosmic-text.
4. **Packaging (2-4 days)**: custom `cargo xtask`: `cargo build --target aarch64-linux-android` with NDK clang -> `apk` crate (manifest XML, lib, optional icon) -> v2 sign -> `adb install`; pin the assembler by commit, vendor if needed.
Total effort (my estimate, [I]): **about 3 weeks (range 2.5-4) to a Gboard/Sogou-tested editor, including spikes and packaging**. The earlier Option B figure (2-3 weeks) covered the IME core only and assumed Java; the IME-core part here is the same size (1-2 weeks after the spikes) and packaging adds 2-4 days. The all-Rust packaging is the smaller risk; IME behaviour on real keyboards is the larger.

**Risks, ranked [I]**
1. ART/OEM behaviour of native-only overrides and of `InMemoryDexClassLoader` under `hasCode=false` (never run). Mitigation: Spike 1 first; fallback stubs; fallback A0.
2. IME correctness (Gboard Pinyin, Sogou, Samsung, Xiaomi/Huawei keyboards): composing-region edge cases, backspace re-composition, cursor drag, restartInput storms. Nothing in this note shows these working in Rust (Slint's claim is vendor-only).
3. Tooling maturity: `smali` crate (single maintainer), xbuild `apk` (stalled since 2025-08), `rust-apk`/`apksig-rs` (weeks old). Mitigation: commit generated artefacts; verify with SDK tools (`dexdump -c`, `apksigner verify`) in CI, where a JDK is allowed as a *verifier* only.
4. Dex version 039 vs API 26/27 (patch to 035) and min SDK choice: pick **minSdk 26** (API 26 is the floor for `InMemoryDexClassLoader`); below that jni-min-helper-style file loading is needed (extra code; skip).
5. Android 16 changes affecting window/insets/IME animation (Makepad carries >100 lines of inset logic) [I].

**Must be tested on real devices (cannot be settled by reading)**
- Gboard Pinyin 26-key and 9-key, Sogou Input, Baidu IME, Samsung Keyboard, Xiaomi/OPPO/Huawei stock IMEs; plus Gboard Japanese for comparison.
- Sequences: compose then candidate-pick; compose then backspace through pinyin letters; cursor drag by space-bar; tap-to-move caret mid-composition; switching apps mid-composition (`finishComposingText`); long preedit; emoji (surrogate pairs); voice input; clipboard suggestion strip; keyboard dismiss/show with focus unchanged; hardware keyboard + IME mix.
- OS matrix: API 26 (floor), 29, 34 (Android 14 DCL rules), 35/36 (Android 15/16, including a **16 KiB page-size** device or emulator image), landscape (extract UI disabled), split-screen.
- Process: `adb logcat -s InputMethodManager:*` plus our own logging of each `InputConnection` call; one recorded trace per IME becomes the regression fixture for the Rust state machine.

## F. Reproduce the dex experiment (all inputs inline; the scratchpad copy may be wiped)
`Cargo.toml`: `[dependencies] smali = "=0.6.2"` (edition 2021). `src/main.rs`:
```rust
use smali::dex::DexFile;
use smali::find_smali_files;
use std::path::PathBuf;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::args().nth(1).unwrap_or("smali".into());
    let out = std::env::args().nth(2).unwrap_or("out.dex".into());
    let mut classes = find_smali_files(&PathBuf::from(dir))?;
    classes.sort_by(|a, b| a.name.as_jni_type().cmp(&b.name.as_jni_type()));
    DexFile::from_smali(&classes)?.to_path(out)?;
    Ok(())
}
```
`smali2/dev/spike/RView.smali`:
```smali
.class public Ldev/spike/RView;
.super Landroid/view/View;

.field public handle:J

.method public constructor <init>(Landroid/content/Context;)V
    .locals 0
    invoke-direct {p0, p1}, Landroid/view/View;-><init>(Landroid/content/Context;)V
    return-void
.end method

.method public native onCheckIsTextEditor()Z
.end method

.method public native onCreateInputConnection(Landroid/view/inputmethod/EditorInfo;)Landroid/view/inputmethod/InputConnection;
.end method
```
`smali2/dev/spike/RConn.smali`: header and constructor as below, then one `.method public native <name><descriptor>` / `.end method` pair per row of the table (I generated the file with a 20-line script from exactly this table):
```smali
.class public Ldev/spike/RConn;
.super Ljava/lang/Object;
.implements Landroid/view/inputmethod/InputConnection;

.field public handle:J

.method public constructor <init>()V
    .locals 0
    invoke-direct {p0}, Ljava/lang/Object;-><init>()V
    return-void
.end method
```
| name | descriptor |
|---|---|
| getSelectedText | `(I)Ljava/lang/CharSequence;` |
| getCursorCapsMode | `(I)I` |
| getExtractedText | `(Landroid/view/inputmethod/ExtractedTextRequest;I)Landroid/view/inputmethod/ExtractedText;` |
| deleteSurroundingText, deleteSurroundingTextInCodePoints | `(II)Z` |
| setComposingText, commitText | `(Ljava/lang/CharSequence;I)Z` |
| setComposingRegion, setSelection | `(II)Z` |
| finishComposingText, beginBatchEdit, endBatchEdit | `()Z` |
| commitCompletion | `(Landroid/view/inputmethod/CompletionInfo;)Z` |
| commitCorrection | `(Landroid/view/inputmethod/CorrectionInfo;)Z` |
| performEditorAction, performContextMenuAction, clearMetaKeyStates, requestCursorUpdates | `(I)Z` |
| sendKeyEvent | `(Landroid/view/KeyEvent;)Z` |
| reportFullscreenMode | `(Z)Z` |
| performPrivateCommand | `(Ljava/lang/String;Landroid/os/Bundle;)Z` |
| getHandler | `()Landroid/os/Handler;` |
| closeConnection | `()V` |
| commitContent | `(Landroid/view/inputmethod/InputContentInfo;ILandroid/os/Bundle;)Z` |
| getTextBeforeCursor, getTextAfterCursor | `(II)Ljava/lang/CharSequence;` |

(26 names in total; each name is its own method.) Version patch, `patch035.py`:
```python
import zlib, hashlib, struct, sys
b = bytearray(open(sys.argv[1], 'rb').read())
b[4:8] = b'035\0'                                     # dex version 039 -> 035
b[12:32] = hashlib.sha1(bytes(b[32:])).digest()       # SHA-1 signature over bytes 32..
b[8:12] = struct.pack('<I', zlib.adler32(bytes(b[12:])) & 0xffffffff)  # checksum over bytes 12..
open(sys.argv[2], 'wb').write(b)
```
Run and validate:
```sh
cargo run -q -- smali2 out2.dex                       # 2632 bytes, version 039
python3 -I patch035.py out2.dex out2_035.dex
B=/opt/homebrew/share/android-commandlinetools/build-tools/37.0.0
$B/dexdump -c out2_035.dex                            # "Checksum verified"
$B/dexdump -f out2_035.dex                            # Interfaces #0 ...InputConnection; 2 class_defs
$B/d8 --min-api 26 --no-desugaring --output d8out2 out2_035.dex   # accepted (unpatched 039 is rejected)
```

## G. Sources for this section
- AOSP: `core/java/android/app/NativeActivity.java`, `core/java/android/view/View.java`, `core/java/android/view/inputmethod/BaseInputConnection.java` (L74-91, L151-156, L831-868), `art/runtime/jni/jni_internal.cc` (L668-671), `native/android/libandroid.map.txt` (all `refs/heads/main`, fetched 2026-11-18, not pinned).
- NDK r30 headers (local, `30.0.16248370`): `native_activity.h`, `input.h`, `api-level.h`.
- Android docs: https://developer.android.com/reference/dalvik/system/InMemoryDexClassLoader ; https://developer.android.com/about/versions/14/behavior-changes-14 (Safer dynamic code loading) ; https://developer.android.com/games/agdk/add-support-for-text-input ; https://developer.android.com/ndk/reference/group/native-activity
- https://github.com/MatrixDev/android-ime-rs (`89a4a4b`, 2026-01-30); https://github.com/wuwbobo2021/jni-min-helper (`0883472`, 2026-08-06); https://github.com/azw413/smali (crate `smali` 0.6.2); https://github.com/rust-mobile/xbuild (`e67b501`, 2025-08-15); https://github.com/rust-mobile/cargo-apk (`c34e836`, 2026-11-12); https://github.com/mzdk100/cargo-apk2 ; https://github.com/mlm-games/cargo-rapk ; https://docs.rs/crate/rust-apk/1.0.0 ; https://github.com/rodroidmods/apksigner-rs ; https://github.com/project-robius/android-build ; https://github.com/libsdl-org/SDL (`SDLInputConnection.java`).
