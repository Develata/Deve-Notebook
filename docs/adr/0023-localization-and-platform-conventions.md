# 0023. Localization catalog and platform conventions

- Status: Proposed
- Date: 2026-11-19

## Context

The owner asked for a clean localization framework designed up front, starting with Simplified Chinese and English. The owner also noted that Windows shortcuts differ from macOS. Both concerns reach every client surface: desktop, Android, the server-rendered web view, and CLI human output.

ADR 0003 chose a self-built facade over Fluent for the legacy Leptos frontend. Its strings were Rust functions with one `match` arm per locale (`legacy/v0:apps/web/src/i18n/`). That design had real strengths:

- Missing translations failed at compile time.
- It had no runtime dependency.
- Backends returned error codes, never sentences.

It also had costs:

- Translations were scattered across about 30 modules, so a translator or agent could not review a locale side by side.
- There was no shared convention for parameters or plurals.
- Platform wording (Finder versus File Explorer) and shortcut text were hard-coded at call sites.

Constraints:

- **Memory**: the server target is 512 MB (D104; 768 MB when this was written), so no ICU data tables.
- **Dependencies**: no new runtime dependency without a reason.
- **Locales**: English needs one/other plural forms; Chinese needs none.

## Decision

### Message catalog

1. One catalog file per locale, `locales/en.toml` and `locales/zh-CN.toml`, in a new crate `deve-i18n`. The crate has no IO and sits beside `deve-model`, so every client and the server can use it.
   - English is the source locale.
   - Keys are dotted paths grouped by surface, such as `tree.menu.open_new_tab` and `review.hunk.accept`.
2. A build step reads the catalogs and generates a typed API, for example `msg::review::hunks_pending(count)`. Generation fails the build when:
   - a key exists in one locale but not another;
   - parameter names differ between locales;
   - a message uses a plural or platform form that its locale does not define.
3. Each message is either:
   - a plain string;
   - a string with named parameters, `{count}` and `{name}`;
   - plural forms, `one` and `other` for English and `other` only for Chinese;
   - platform forms `macos`, `windows` and `linux`, for wording such as "在访达中显示", "在资源管理器中显示" and "在文件管理器中显示".
4. Rendering resolves a message against a context of locale and platform. Dates, relative times ("2 分钟前" / "2 min ago") and grouped numbers ("1,284") come from a small formatter in the same crate, written for the supported locales only.
5. Locale selection order:
   1. user setting ("跟随系统 / 简体中文 / English");
   2. OS locale;
   3. English.
   
   An unsupported locale falls back to English. The catalog is compiled into the binary as static strings, which costs tens of KB, with no runtime parsing.

### What is never translated

6. These are never translated:
   - command identifiers (`review.accept-hunk`), CLI flags, MCP tool names, error codes, and ledger or wire fields;
   - document content and math.
7. Errors stay codes end to end, as in ADR 0003 and the A4 gate.
   - Clients map a code to a localized message at the edge.
   - MCP and CLI JSON output carry the code plus an English message for agents.
8. The command palette matches both the localized title and the command identifier, so `review.accept` finds "采纳此块".

### Platform conventions

9. **One definition per command.** Each command has one entry in the command catalog, with default key bindings per platform. Bindings use an abstract `Mod`: Command on macOS, Control on Windows and Linux.
10. **Bindings that differ beyond `Mod` are listed explicitly** in the keymap table (`docs/research/2026-11-ui-reference/inventory.md`). Examples:

    | Action | macOS | Windows and Linux |
    |---|---|---|
    | Rename | ↵ | F2 |
    | Redo | ⇧⌘Z | Ctrl+Y and Ctrl+Shift+Z |
    | Reveal in file manager | ⌥⌘R | Shift+Alt+R |
    | Delete | ⌘⌫ | Delete |
    | Quit | ⌘Q | Alt+F4 |
11. **Shortcut display comes from the keymap, never from translations.**
    - macOS shows modifier symbols in the order ⌃⌥⇧⌘.
    - Windows and Linux show `Ctrl+Alt+Shift+Key`.
    - Users can override bindings in a keybindings file.
12. **Window chrome follows the platform.**
    - macOS puts the traffic lights at the left of the title bar.
    - Windows puts the caption buttons (minimize, maximize, close) at the right.
    - Linux follows the desktop, defaulting to the right.
    - The repository, branch and search controls keep the same order on every platform.

### Layout rules that follow from localization

13. Layouts assume English can be 1.5–2× the width of Chinese for the same label.
    - Buttons and pills size to their text.
    - Sidebar, tab and menu labels truncate with an ellipsis and show the full text on hover.
    - No control has a fixed width tuned to one locale.
    - Chinese text uses Simplified Chinese glyph variants through the font fallback chain.

## Consequences

- One new crate, `deve-i18n`. Its build dependency is a TOML parser; it has no runtime dependency. Fluent and ICU4X are not used.
- Adding a locale means adding one catalog file and passing the completeness check. Adding a platform form means extending the generator.
- Catalogs are plain files that an agent can review or fill in. CI fails on any missing key.
- Legacy strings under `legacy/v0:apps/web/src/i18n/` and the legacy error-code catalog (`docs/plan/13_i18n.md` §6) are an inventory to port deliberately, not to bulk-copy.
- An English and Windows reference board checks that layouts survive longer labels and the other chrome.
- This ADR supersedes ADR 0003 for the rebuild once accepted; ADR 0003 keeps describing the legacy frontend.

## References

- docs/adr/0003-self-i18n-over-fluent.md
- docs/plan/13_i18n.md (legacy facade, keys, error-code catalog)
- docs/research/2026-11-ui-reference/inventory.md (keymap table)
- docs/architecture.md §5 (crate layering)
