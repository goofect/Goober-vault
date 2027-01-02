# From visual tools to free-form CSS

Status: binding companion spec. The roadmap names it (D156): the CSS file and the style maker are step `W2c`. The layout maker, step `W1b`, has been replaced by the Layout editor. If it disagrees with the roadmap, the roadmap wins and this file is what gets reported as wrong. Agents edit the roadmap only when the task is to update it.

**What is built today** (the `WRK` rows in [status.md](status.md)): the Layout editor, the theme editor with its settings for spaces, tabs, the status bar and menus, looks for notes and spaces, the core functions that read and write marked blocks, and all of Part B except pictures and fonts from `.notes-app/themes/free-form/`. Those pass the filter, but nothing serves them to the page yet, so use a `data:` URL or an installed font. Not built: a style maker sheet of its own, Show CSS, Edit as CSS, and Hand to the style maker. The text about those is the design, not what the app does now.

## 1. Scope

Every styling tool reads and writes ordinary files, so there are no modes. Not in scope: bundled layouts, themes or presets; more than one CSS file (or one per theme); JavaScript or CSS that runs code; CSS in notes; changing what a control does; fonts from the network.

## 2. The ladder

| Tool | File it writes | Can it break the app? |
| ----- | ----- | ----- |
| Theme picker | Nothing: the choice is this device's. "Use this theme for this folder" writes `.notes-app/themes/bindings.json` | No |
| Edit theme | The theme's `.tokens.json` | No |
| The Layout editor | `.notes-app/layouts/<id>.json` | No: the layout reader validates every write |
| Style this note or space | `.notes-app/looks.json` | No: only values that cannot hide anything (`REQ-WRK-59`) |
| Free-form CSS, by hand | `.notes-app/themes/free-form.css` | Guarded (sections 8 and 13) |

Which notes look different is decided by visual rules (`W3`) or by a note's look ([REQ-WRK-30](spec/workbench-and-styling.md#a-look-for-one-note)), never by the CSS file. A rule sets `--rule-<token>` values and, with `style_tag` (D155), a `data-style` tag; the file decides how each tag is drawn. A tag never carries CSS.

## 3. Rules that hold on every rung

1. **The file is the truth.** Each maker re-reads its file before every change and re-applies only its own change. Text it did not write is never reformatted, reordered, or removed.
2. **Hand edits are welcome.** A user can open any of these files in an editor at any time. A maker that cannot understand a piece of a file leaves it alone and says so (section 6).
3. **Every change is reversible.** Each maker keeps undo and redo for its session (section 8), and no maker action deletes a file.
4. **Nothing is hardcoded.** The makers offer only the closed lists that already exist: the panel kinds (D31), the hook attributes (section 18), and the look's property list (section 5). Panel names, saved views, and layout names come from the user's own files.
5. **Every maker action is a command.** Each action registers in the command registry (`W1`), so the keymap can bind it and the palette can run it without a mouse.

## 4. Layouts

Layouts are made and changed with [the Layout editor](spec/workbench-and-styling.md#layout-editor), or as text through its "Edit as JSON". The Layout editor replaced the layout maker sheet, which did the same work from an outline.

**How it writes.**

* It uses the layout reader's own code to check a layout before writing. A result the reader rejects is never written, and the reader's diagnostic is shown in plain words.
* It keeps keys it does not know, keeps the key order of what it does not touch, and writes two-space indentation with a final newline. A change that alters nothing leaves the file byte-identical.
* Panel IDs are synthesized from the tree path (D124), so moving a panel would change its ID and lose its saved column and sort overrides (D100). Before it moves or regroups a panel, the Layout editor writes the panel's current ID explicitly into the layout file, so those overrides survive.
* If the layout file does not parse, it shows the diagnostic and writes nothing.
* Deleting a layout moves its file to `.notes-app/layouts/.deleted/` and does not remove it.

## 5. Looks

"Style this note" and "Style this space" open a panel beside what it styles ([details](spec/workbench-and-styling.md#a-look-for-one-note)). It never touches the editor's text, only how the app looks. `style.maker.open` is "Style this note".

**Targets.** This note and this space. Every space, the tabs, the status bar and the menus are set in "Edit theme" ([details](spec/workbench-and-styling.md#the-parts-of-the-window)). There is no picking a part by pointing at it, and none is planned.

**Controls** (closed list): text color, background color, font family, font size, font weight, padding, border width, border style, border color, border radius, and for a note also text width, line spacing, the heading typeface, and graphics. A look cannot hide anything, so margin, gap, opacity and "Hide" are not offered. The editor's vertical metrics are protected (section 13), so line spacing writes the tokens that set them: `--editor-line-height` and `--editor-h1-line-height` to `--editor-h6-line-height`. Text width writes `--measure`. The text size of a space writes `--text-size`. The heading typeface writes `--font-heading`, and graphics write `--graphic-burst`, `--graphic-curl`, and `--ornament`.

**Where a change goes.** A change is written to `.notes-app/looks.json` ([details](spec/workbench-and-styling.md#where-looks-are-kept)). It does not need the free-form CSS switch. Colors and typefaces for the whole app belong to the theme.

## 6. Marked blocks

A marked block is a rule the core can read and write on its own inside the CSS file. The file stays ordinary CSS, and the markers are only comments. Looks used to be such blocks. The app now writes none: it reads the old look blocks and moves them into `looks.json` at the first change (`REQ-WRK-59`).

```css
/* style-maker:begin tabs */
[data-part="tab"] {
  padding-block: 2px;
  font-size: 12px;
}
/* style-maker:end tabs */
```

Rules:

* The block ID matches `^[a-z][a-z0-9-]{0,47}$` and is unique in the file.
* A block holds exactly one rule. Its selector is a comma list of compounds built from the hook attributes, with at most one descendant combinator and at most one of `:hover`, `:focus-visible`, or `:disabled` per compound. Its declarations use only the properties in section 5, with valid values.
* A block that follows these rules is **recognized**. The maker reads it into its controls, and writes it back in the layout above. A value the user changes by hand inside a recognized block is kept.
* Any other block is **custom**. It is listed in the maker as "custom CSS" and shown read-only, with a Show CSS button. The maker never rewrites it.
* A `begin` with no matching `end`, or an `end` with no `begin`, gives `css.maker_unbalanced`. The maker writes nothing to the file until the user fixes it, and it shows the line. A repeated ID makes the second block custom and gives `css.maker_duplicate`.
* A new block a maker writes is appended at the end of the file, so it wins over earlier hand-written rules, since the user just asked for it.
* Everything outside the markers, byte for byte, is never touched.

## 7. Seeing the CSS and leaving the maker

Not built yet: **Show CSS** opens the file at a block; **Edit as CSS** removes a block's two marker comments; **Hand to the style maker** wraps a rule that meets section 6 in markers, or says which part does not fit.

## 8. Safety and undo

* **Everything in Part B applies.** The protected rules (section 13), the blocked rules (section 14), the limit (section 15), the height self-check (section 16), and the recovery paths (section 17) apply to a maker's output exactly as to hand-written CSS.
* **A refused change is reverted and explained.** If the height self-check refuses a style maker change, the maker restores the previous text of the file and says: "Line heights changed when the cursor moved, so this change was not kept." The same happens to any change the layout reader rejects.
* **Undo and redo.** Each maker keeps up to 50 changes per session. Each undo restores the exact previous text of the file that change touched.
* **Concurrent edits.** Before it writes, a maker compares the file's hash with the hash it last read. If the file changed, the maker re-reads it and re-applies only its single change. If the part it was editing has since become custom, or the layout no longer parses, it writes nothing and says why. Writes are to a temporary file followed by a rename.

## 9. Tests for Part A

A recognized block round-trips byte for byte, and text outside markers and custom blocks never changes. Unbalanced or repeated markers give their codes. Every layout edit gives a layout the reader accepts; a no-op and unknown keys are preserved; a moved panel keeps its ID. A change by hand between a maker's read and write is merged. Undo restores the exact previous text. Every maker action is a command.

---

# Part B. The free-form CSS file

Everything below describes the file itself. Part A depends on it, and it stands on its own.

## 10. The file

* Path: `.notes-app/themes/free-form.css`. It syncs with the vault, and the existing backup and watch options for `themes` already cover it.
* Assets it uses (images, fonts) sit in `.notes-app/themes/free-form/`.
* Absent file means nothing to apply and no diagnostic.
* A theme can bring its own stylesheet, `.notes-app/themes/<id>.css`, beside `<id>.tokens.json`. It is read only while that theme's values are in use, and it goes in front of `free-form.css`, so the vault's file wins where both speak. Everything below that holds for `free-form.css` holds for it: the switch, the filter, the size limit, the height check and the boot guard. It is for what theme values cannot say, such as animation, textures and embedded typefaces. A theme named `free-form` has no stylesheet of its own, because that file is the vault's. A theme's file that is too large or cannot be read is reported and left out, and `free-form.css` still applies.

## 11. Turning it on is per device

* The file does nothing until this device turns it on. The switch is `free-form-css.json` in the per-vault app data outside the vault (`<app-data>/vaults/<vault_id>/`), the same kind of rule extensions follow (D128). Without it, a vault from someone else could restyle your app, or draw a fake prompt over it.
* Format. A missing file means off.

```json
{ "version": 1, "enabled": true }
```

* When the app is running, it looks at the switch again each time its window gets focus, so a change made by `notes css` shows then.
* An unreadable file or an unknown `version` gives `css.state_invalid` and the CSS stays off.
* Turn it on or off from the command palette, [Settings](spec/workbench-and-styling.md#settings), the `notes css` commands (section 19), or by editing this file.

## 12. Load pipeline

1. The core reads each file, checks the limits (section 15), and parses it with a Rust CSS parser (`cssparser`, see [development.md](development.md)).
2. The core applies the allow rules (section 14), then serializes the result. The renderer only ever receives this serialized text, never the raw file, so unbalanced braces in the file cannot escape the wrapper.
3. The renderer wraps the file in the `user-override` layer, and a theme's own stylesheet in the `theme-css` layer below it, each as a constructed stylesheet:

```css
@layer user-override { /* serialized file */ }
```

4. An `@layer` inside the file names a layer inside this wrapper. It cannot reach the app's layers.
5. Saving the file reloads it. It is validated first, and the previous stylesheet stays active if validation fails.

## 13. Cascade and protected rules

The app declares its layers once, first: `@layer reset, tokens, shell, editor, plugin, theme-parts, theme-css, user-override, looks;`. Every app style is in a layer. A later layer wins for normal declarations, so the file beats the app and the theme with no `!important`, and a look the person chose for a note or space beats the file.

For `!important` declarations the order reverses: an earlier layer wins over a later one. The app uses that to keep a short list of protected rules (`protected.css`) in an earlier layer. The file cannot override them, even with `!important`.

Protected:

* **Editor vertical metrics.** Line height, block padding, block margin, `height`, `min-height`, and `max-height` on editor lines and on inline syntax markers. The values come from the base tokens, so the file changes the editor's line height by setting `--editor-line-height`, or `--editor-h1-line-height` to `--editor-h6-line-height` for headings, on `:root`, which applies in every cursor state, and not by targeting one state (D23, D102). Themes cannot set these tokens. Text larger than its line overlaps the next one, so raise both together. The text size of notes is `--note-size`; `--text-size` on `:root` is the size of the app's own words, and notes follow it at 8/7 of that size unless `--note-size` is set.
* **The way in.** `display`, `visibility`, `content-visibility`, `opacity`, `pointer-events`, `filter`, `mask`, `clip-path`, `transform`, `translate`, `scale`, `rotate`, and `zoom` on `:root`, `body`, and the workbench root.
* **The backdrop** stays behind everything and never takes a click.
* **The command palette while open.** The palette is a modal `<dialog>` opened with `showModal()`. It lives in the browser's top layer, so no `z-index` or overlay from the file can cover it. The same properties as above are protected on it while it is open.

Two more are guarded, and you can switch each off for this device (REQ-WRK-37). Both start on, and the switch is not in the vault, so a shared vault cannot turn it off.

* **The focus outline**, while the file is applied: what has the keyboard focus keeps a two-pixel outline in the system's highlight color. The command is "Keep the focus outline over your own CSS: on or off".
* **Reduced motion**, when the system asks for it: no animation or transition runs. The command is "Keep reduced motion over your own CSS: on or off".

Everything else is free, including hiding a panel, recoloring any surface, and replacing fonts.

CodeMirror puts its own styles in the page outside every layer, where they beat all normal layered rules. The few properties it sets on the note text, such as the font of `.cm-scroller`, therefore need `!important` in the file, or the token the app fills them with.

Tokens set in the file beat the same tokens from the active theme, because its layer is later. `--window-material` has no CSS effect (D154), so the file cannot change it.

## 14. Allowed and blocked

| Item | Rule |
| ----- | ----- |
| Rules, `@media`, `@supports`, `@container`, `@scope`, `@keyframes`, `@property`, nesting | Allowed. |
| `@layer` | Allowed, but scoped inside the wrapper (section 12). |
| `@font-face` | Allowed when every `src` is `local()`, a `data:` URL, or a file in `.notes-app/themes/free-form/`. Otherwise the rule is dropped with `css.blocked_at_rule`. |
| `@import`, `@namespace` | Dropped (`css.blocked_at_rule`). `@charset` is ignored silently. |
| `url()` and `image-set()` in any property | Allowed for `data:` image and font types and for paths inside `.notes-app/themes/free-form/`, resolved without `..`. Anything else drops that declaration with `css.blocked_url`. |
| Selectors | Unrestricted. The supported hooks are in section 18. |
| Properties | Unrestricted apart from the protected rules in section 13. |

No network request is possible from the file. The core is what enforces this: it reads every value, including custom properties, `@font-face`, and the string forms inside `image-set()`, and drops any address that is not allowed above. The address inside `url()`, `image-set()`, `-webkit-image-set()`, or any other function that takes an image or font address must be literal. A `var()`, `env()`, or `attr()` there drops the declaration with `css.blocked_url`, because its value is not known when the file is checked. The page's content-security policy limits `font-src` to `'self'` and `data:`. It keeps allowing remote `img-src`, because notes display remote images (D156), so the policy is not a second line of defense for images.

## 15. Limits

| Limit | Value |
| ----- | ----- |
| File size | 256 KiB for each file. A larger file is skipped whole (`css.too_large`). |

A rule that does not parse is dropped on its own and the rest of the file loads (`css.parse_error`, with the line).

## 16. Self-check at load

After each load of a new version, the app draws a short note out of sight with the file applied, and measures every line's height with the cursor in each line and with each line selected. It does so once without a style tag and once for each of the first 24 tags the file names. A line that changes height, and does not without the file, refuses the new version, reports `css.height_check`, and keeps the previous version (at app start there is none, so nothing is applied). The protected rules in section 13 make this rare. The check exists for what the protected list missed. It finishes before the page is painted, so a refused version is never seen.

A platform result counts only for the OS and webview combinations actually tested (D107).

## 17. Recovery

Five independent ways back, so one failing does not strand the user:

1. **Command palette.** "Free-form CSS: on or off" is listed while a folder is open, and the palette is protected (section 13).
2. **Safe start.** `notes-app --safe` applies no CSS file and changes no CSS state on disk.
3. **CLI.** Works when the UI is unusable (section 19).
4. **The shortcut.** Ctrl or Cmd, Alt, Shift and Backspace, while your CSS is on the page, opens a panel that turns it off ([below](#the-protected-panel)). Enter confirms.
5. **Boot guard.** Before it hands a new version of the file to the window, the app writes `free-form-css-boot.json` in the per-vault app data: the file's content hash, `ready: false`, and which start of the app this is. It sets `ready: true` when the workbench has been painted and the palette is there, and records that hash as `last_good` if the version was kept. At the next start:
   * If the last start did not reach `ready` and its hash differs from `last_good`, the app sets `enabled` to `false` in `free-form-css.json` and reports `css.boot_disabled` until the CSS is turned on again.
   * If the hash equals `last_good`, the failure was unrelated and nothing changes.

### The protected panel

The panel is the one part of the app your CSS cannot reach (`REQ-WRK-63`). It lives in a closed shadow root, where the page's selectors do not match, uses the system's own colors so that no token changes it, and is outside `body`. It is a modal dialog, so it lies over the palette. The shortcut is read before any other key handler and is not in `keymap.json`, so a shared vault cannot move it. The palette can be styled, so a rule can hide what is in it; this panel cannot be.

It is only the way back. The rest of the app is not behind a shadow root, because that would keep your CSS out as well. A note's own HTML cannot carry `data-part`, `data-layer`, `data-hook` or the other attributes the app finds its parts by, so a note cannot pose as a part of the window.

## 18. Hooks contract

These attributes are the supported way to select app parts. The build provides them, and a test asserts each one exists. The window's frame and what lies over it carry no class names of their own (`REQ-WRK-65`): a rule written for an earlier build, such as `.workspace-main` or `.status-bar`, now matches nothing and has to use the attribute. What a panel or a dialog holds still has class names, which are not a contract. Class names inside CodeMirror (`.cm-*`) and generated class names work today but are not a contract and may change between releases.

| Attribute | Values |
| ----- | ----- |
| `data-part` | The frame: `workbench`, `shell` (where the spaces are), `main`, `dock`, `space`, `pane`, `pane-shell`, `pane-tools`, `pane-body`, `floating-layer`, `tab`, `statusbar`. What it holds: `titlebar`, `sidebar`, `editor`, `notetabs`, `notenav`, `pagetabs` (the pages of a note), `start` (the buttons on an empty screen). Over it: `palette`, `palette-options`, `palette-option`, `menu`, `menu-item`, `tooltip` (the name of a picture button) |
| `data-dialog` | Which dialog: `palette`, `constructor`, `definition`, `migration`, `canvas`, `folders` |
| `data-side`, `data-folded`, `data-floating` | A dock's side (`left`, `right`, `top`, `bottom`), a closed dock, and a space that floats |
| `data-layer` | The window's four layers (`REQ-WRK-62`): `backdrop` (behind everything, for you to paint; it holds only the theme's [live background](spec/workbench-and-styling.md#live-background), as `[data-part="backdrop-media"]`), `shell` (the frame of spaces and the status bar), `panel` (each space, floating ones too), `overlay` (floating pieces together, menus, tooltips, dialogs, the palette, the style and theme panels, the library) |
| `data-hook` | The names you gave a space, a dock or a floating piece, in the Layout editor under "CSS names" or in the layout file as `"hooks": ["alpha"]` (`REQ-WRK-64`). Select with `[data-hook~="alpha"]` |
| `data-layout` | The id of the layout in use, on the workbench. Absent for the built-in one |
| `data-panel-kind` | The closed panel kinds: `editor`, `file_tree`, `record`, `list`, `table`, `board`, `tree`, `diagnostics`, `canvas`, `search`, `tags`, `outline`, `links`, `relations`, `trash`, `buttons`, `heading`, `text`, `picture`, `line`, `ornament` (D31) |
| `data-active-theme` | The active theme's id, on `:root`. Absent for the built-in look |
| `data-theme` | `light` or `dark`, on `:root`, once a person has chosen one. Absent while the app follows the system |
| `data-density` | `compact`, on `:root`. Absent for the normal density |
| `data-scope-id` | The isolation attribute for view blocks, canvas cards, and extension widgets (D102) |
| `data-style` | The space-separated style tags that visual rules put on an individual item (D155), on an open note and its row in the file tree also the note's look, and on a space the space's look. Select with `[data-style~="name"]`. The attribute is absent when an item has no tags. |
| `data-look` | The note's look alone, on an open note and its row in the file tree. A look's CSS selects it, so that a rule's tag of the same name does not take the look. |
| `data-note-theme` | The id of a note's own theme, on what wraps that open note ([details](spec/workbench-and-styling.md#a-look-for-one-note)). Absent while the note has the window's. Your CSS still applies inside it, and so does the window theme's own stylesheet |

**Color names** (`REQ-WRK-56`). A theme file's name for a color works in either stylesheet, both to set it and to read it with `var()`:

| Theme file | The page's own name |
| ----- | ----- |
| `--surface-canvas`, `--surface-sidebar`, `--surface-menu` | `--surface-base`, `--surface-elevated`, `--surface-overlay` |
| `--surface-code`, `--surface-backdrop` | `--code-bg`, `--surface-window` |
| `--ink-primary`, `--ink-muted` | `--text-primary`, `--text-secondary` |
| `--color-accent`, `--color-ornament`, `--color-highlight` | `--accent`, `--ornament`, `--mark` |
| `--color-selection`, `--color-link-hover`, `--color-on-accent` | `--selection`, `--accent-strong`, `--accent-contrast` |

`--border-subtle` and `--border-control` are the same in both. CSS sets that one value only, while a theme also derives others from some of them, such as the selection tint from the accent. Where a rule names both, the page's own name wins. A value made from that name, such as `--color-accent: var(--accent)`, is not passed on. `var()` of a theme name reads the value set for the whole window.

**Scope and rule hooks.** A scope hook is a name you give a part of a layout, or the layout itself. A rule hook is a `style_tag` your visual rules put on an item. Both work in a plain selector and in `@scope`:

```css
/* One space, by the name you gave it. */
@scope ([data-hook~="alpha"]) {
  :scope { --surface-canvas: #101418; }
  [data-style~="late"] { font-weight: 700; }
}

/* One whole design. */
[data-layout="quiet"] [data-layer="backdrop"] {
  background: linear-gradient(160deg, #1d2430, #0c0f14);
}
```

The backdrop shows where what lies over it is see-through, which a theme's colors with alpha can say.

Visual rules (`W3`) expose their tokens as `--rule-<token>` variables, which the file can read.

## 19. CLI

Part of `W5`. These commands read and write only `free-form-css.json`, using a write to a temporary file followed by a rename. The desktop app reads it again when its window gets focus.

* `notes css status <vault> --data-dir <DIR> [--json]`: whether it is on, the file's size, and its diagnostics. `--data-dir` is the app's per-user data folder, as for `notes patch`.
* `notes css enable` and `notes css disable`, with the same arguments. A folder that holds no data for the vault is refused.
* `notes css check <vault>`: the static checks of sections 14 and 15, without the height check (that needs a webview). It reads the stylesheet of the theme the vault binds. This device's own theme choice is not read.

Exit codes follow `W5`: `0` on success, `1` for a failed check or an I/O failure.

## 20. Diagnostics

All appear in the `diagnostics` panel and the CLI output.

| Code | Severity | Meaning |
| ----- | ----- | ----- |
| `css.state_invalid` | error | `free-form-css.json` cannot be used. The CSS stays off. |
| `css.unreadable` | warning | The file is there but cannot be read now, or is not UTF-8. What is applied stays. |
| `css.too_large` | warning | The file exceeds the limit and is skipped (section 15). |
| `css.parse_error` | warning | One rule was dropped. The line is given. |
| `css.blocked_at_rule`, `css.blocked_url` | warning | A rule or declaration was dropped (section 14). |
| `css.height_check` | error | The version was refused because line heights changed (section 16). |
| `css.boot_disabled` | warning | The boot guard turned the CSS off (section 17). |
| `css.maker_unbalanced` | error | A style maker `begin` or `end` marker has no partner. The maker writes nothing until it is fixed (section 6). |
| `css.maker_duplicate` | warning | A style maker block ID repeats. The second block is treated as custom CSS (section 6). |

## 21. Example

```css
[data-part="tab"] { padding-block: 2px; }
[data-style~="late"] { border-inline-start: 3px solid var(--rule-accent); }
```

## 22. Build order

Needs `W2a`, `W1` and `W5`. Then: hooks and protected rules (18, 13), the filter (12, 14, 15), the switch and reload (11), the height check (16), recovery (17, 19).

## 23. Tests

- A protected rule beats `!important` in the file, and the file cannot hide `:root`, `body`, the workbench or the open palette.
- Each blocked at-rule and address form, including escaped spellings and `var()` in an address, is dropped with its code before the renderer sees it.
- A line height that changes with the cursor is refused; the size limit and a bad switch file give their codes.
- A missing or off switch and `--safe` apply and write nothing. The boot guard acts only on a new hash that never reached `ready`.
- The CLI commands give their exit codes, and every hook in section 18 is on the right element.

## 24. Open items

`<dialog>` `showModal()` is unconfirmed on the oldest supported WebKitGTK (D107).
