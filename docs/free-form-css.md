# From visual tools to free-form CSS

Status: binding companion spec. The roadmap names it (D156): the CSS file and the style maker are step `W2c`. The layout maker, step `W1b`, has been replaced by Arrange. If it disagrees with the roadmap, the roadmap wins and this file is what gets reported as wrong. Agents edit the roadmap only when the task is to update it.

**What is built today** (the `WRK` rows in [status.md](status.md)): Arrange, the theme editor with its settings for spaces, tabs, the status bar and menus, looks for notes and spaces, the core functions that read and write marked blocks, and all of Part B except pictures and fonts from `.notes-app/themes/free-form/`. Those pass the filter, but nothing serves them to the page yet, so use a `data:` URL or an installed font. Not built: a style maker sheet of its own, Show CSS, Edit as CSS, and Hand to the style maker. The text about those is the design, not what the app does now.

## 1. In plain words

Most people should never have to write CSS to make the app theirs. This guide gives a short ladder of tools, each one a friendlier way to produce the same plain files, and ends at a free-form CSS file for anyone who wants total control.

* **Arrange** divides the window and fills its spaces, and saves a layout file.
* **Edit theme** changes the whole app's colors, typefaces, shapes and spacing, and how its parts look, and saves them as theme tokens.
* **Style this note** and **Style this space** change one note or one space, and save a look in `.notes-app/looks.json`.
* The **free-form CSS file** is one stylesheet written by hand. It can restyle anything, and it is guarded so a bad rule cannot lock the user out.

None of this is a mode. There is no switch between "simple" and "advanced". Every tool reads and writes ordinary files, the files coexist, and a user can use the makers on Monday, edit the CSS by hand on Tuesday, and go back to the makers on Wednesday. The files are the only source of truth. The makers keep no hidden state.

Not in scope:

* Bundled layouts, themes, or style presets. A new layout starts as a copy of the current arrangement, and the makers never ship starter content.
* A set of CSS files, plugins, or a library of shareable pieces. There is one CSS file.
* JavaScript, or any CSS feature that runs code.
* CSS stored in notes. Per-note styling is visual rules (`W3`), which can tag an item so the CSS file designs it (section 2).
* Changing app behavior. Layouts and styles change how things are arranged and look, never what a control does.
* Installing fonts from the network.

## 2. The ladder

| Tool | What the user does | File it writes | Can it break the app? |
| ----- | ----- | ----- | ----- |
| Theme picker | Chooses a theme | Nothing in the vault: the choice is this device's. "Use this theme for this folder" writes `.notes-app/themes/bindings.json` | No |
| Edit theme | Sets colors, typefaces, shapes and spacing | The theme's `.tokens.json` | No |
| Arrange | Draws or drags spaces, tabs, and docks | `.notes-app/layouts/<id>.json` (`W1`) | No. The layout reader validates every write. |
| Style this note or space | Restyles one thing | `.notes-app/looks.json` | No. Only values that cannot hide anything are taken (`REQ-WRK-59`). |
| Free-form CSS | Writes CSS by hand | `.notes-app/themes/free-form.css` | Guarded (sections 8 and 13) |

When to move up a rung: the makers cover the common cases and deliberately stop short of media queries, animations, pseudo-elements, sibling or `:has()` selectors, and custom properties other than the theme tokens. Those are the reasons to write CSS.

**Designing individual notes.** Which notes look different is decided by visual rules (`W3`) or by the look a person gives a note ([REQ-WRK-30](spec/workbench-and-styling.md#a-look-for-one-note)), never by the CSS file. A rule sets `--rule-<token>` values and, with `style_tag` (D155), a `data-style` tag on the item. The CSS file decides how each tag is drawn, for example `[data-style~="late"] { border-inline-start: 3px solid var(--rule-accent); }`. Tags are free names the user's own rules create, so nothing is hardcoded, and a tag never carries CSS.

## 3. Rules that hold on every rung

1. **The file is the truth.** Each maker re-reads its file before every change and re-applies only its own change. Text it did not write is never reformatted, reordered, or removed.
2. **Hand edits are welcome.** A user can open any of these files in an editor at any time. A maker that cannot understand a piece of a file leaves it alone and says so (section 6).
3. **Every change is reversible.** Each maker keeps undo and redo for its session (section 8), and no maker action deletes a file.
4. **Nothing is hardcoded.** The makers offer only the closed lists that already exist: the panel kinds (D31), the hook attributes (section 18), and the look's property list (section 5). Panel names, saved views, and layout names come from the user's own files.
5. **Every maker action is a command.** Each action registers in the command registry (`W1`), so the keymap can bind it and the palette can run it without a mouse.

## 4. Layouts

Layouts are made and changed with [Arrange](spec/workbench-and-styling.md#arrange), or as text through its "Edit as JSON". Arrange replaced the layout maker sheet, which did the same work from an outline.

**How it writes.**

* It uses the layout reader's own code to check a layout before writing. A result the reader rejects is never written, and the reader's diagnostic is shown in plain words.
* It keeps keys it does not know, keeps the key order of what it does not touch, and writes two-space indentation with a final newline. A change that alters nothing leaves the file byte-identical.
* Panel IDs are synthesized from the tree path (D124), so moving a panel would change its ID and lose its saved column and sort overrides (D100). Before it moves or regroups a panel, Arrange writes the panel's current ID explicitly into the layout file, so those overrides survive.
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

Not built yet.

* **Show CSS.** Every control and every block has a Show CSS button that opens the file at that block in an editor pane. For token changes it opens the theme's `.tokens.json`.
* **Edit as CSS.** This removes the two marker comments of a block, or of every block, and leaves the CSS exactly where it is. From then on it is plain hand-written CSS and the maker never reads it.
* **Hand to the style maker.** The reverse. On a rule in `free-form.css` that meets the block rules in section 6, this wraps it in markers. On any other rule it says in one plain sentence which part does not fit (an unknown property, a selector the maker cannot build, more than one rule).

Layouts and tokens need no step like this, because they are JSON the user can edit at any time.

## 8. Safety and undo

* **Everything in Part B applies.** The protected rules (section 13), the blocked rules (section 14), the limit (section 15), the height self-check (section 16), and the recovery paths (section 17) apply to a maker's output exactly as to hand-written CSS.
* **A refused change is reverted and explained.** If the height self-check refuses a style maker change, the maker restores the previous text of the file and says: "Line heights changed when the cursor moved, so this change was not kept." The same happens to any change the layout reader rejects.
* **Undo and redo.** Each maker keeps up to 50 changes per session. Each undo restores the exact previous text of the file that change touched.
* **Concurrent edits.** Before it writes, a maker compares the file's hash with the hash it last read. If the file changed, the maker re-reads it and re-applies only its single change. If the part it was editing has since become custom, or the layout no longer parses, it writes nothing and says why. Writes are to a temporary file followed by a rename.

## 9. Build order and tests for Part A

Build order:

1. Pure functions in the core, with no UI: read and write marked blocks (section 6), and apply one layout edit. These share the Rust CSS parser from Part B and the layout reader from `W1`.
2. Arrange, which replaced the layout maker (needs `W1` steps 1 to 4).
3. The style maker for theme tokens (needs `W2a`).
4. The look panel. Show CSS, Edit as CSS, and Hand to the style maker (needs Part B steps 1 to 3, section 22).
5. Undo, redo, and the concurrent-edit check.

Tests:

* A recognized block read into the model and written back is byte-identical. A hand edit of a value inside it survives the next maker write.
* Text outside the markers, and every custom block, is byte-identical after any maker write.
* A `begin` without an `end` blocks writing with `css.maker_unbalanced`. A repeated ID gives `css.maker_duplicate`.
* Every layout edit gives a layout the reader accepts. A no-op leaves the file byte-identical. Unknown keys and key order survive.
* Moving a panel writes its explicit ID first, and its saved column and sort overrides survive the move.
* Arrange never writes a layout the reader rejects.
* A style change refused by the height check is reverted and explained, and the file is byte-identical to before.
* Hide is disabled on the workbench root and the palette.
* Edit as CSS removes only the marker comments. Hand to the style maker wraps a valid rule and refuses an invalid one with a reason.
* A change made by hand to the file between the maker's read and write is merged, not overwritten.
* Every maker action is a registered command.
* Undo and redo restore the exact previous text.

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
* Turn it on or off from the command palette, the `notes css` commands (section 19), or by editing this file.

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

1. **Command palette.** "Turn off free-form CSS" is always listed, and the palette is protected (section 13).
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
| `data-dialog` | Which dialog: `palette`, `constructor`, `definition`, `migration` |
| `data-side`, `data-folded`, `data-floating` | A dock's side (`left`, `right`, `top`, `bottom`), a closed dock, and a space that floats |
| `data-layer` | The window's four layers (`REQ-WRK-62`): `backdrop` (behind everything, for you to paint; it holds only the theme's [live background](spec/workbench-and-styling.md#live-background), as `[data-part="backdrop-media"]`), `shell` (the frame of spaces and the status bar), `panel` (each space, floating ones too), `overlay` (floating pieces together, menus, tooltips, dialogs, the palette, the style and theme panels, the library) |
| `data-hook` | The names you gave a space, a dock or a floating piece, in Arrange under "CSS names" or in the layout file as `"hooks": ["alpha"]` (`REQ-WRK-64`). Select with `[data-hook~="alpha"]` |
| `data-layout` | The id of the layout in use, on the workbench. Absent for the built-in one |
| `data-panel-kind` | The closed panel kinds: `editor`, `file_tree`, `record`, `list`, `table`, `board`, `tree`, `diagnostics`, `canvas`, `search`, `tags`, `outline`, `links`, `buttons`, `heading`, `text`, `picture`, `line`, `ornament` (D31) |
| `data-active-theme` | The active theme's id, on `:root`. Absent for the built-in look |
| `data-theme` | `light` or `dark`, on `:root`, once a person has chosen one. Absent while the app follows the system |
| `data-density` | `compact`, on `:root`. Absent for the normal density |
| `data-scope-id` | The isolation attribute for view blocks, canvas cards, and extension widgets (D102) |
| `data-style` | The space-separated style tags that visual rules put on an individual item (D155), on an open note and its row in the file tree also the note's look, and on a space the space's look. Select with `[data-style~="name"]`. The attribute is absent when an item has no tags. |
| `data-look` | The note's look alone, on an open note and its row in the file tree. A look's CSS selects it, so that a rule's tag of the same name does not take the look. |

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

`.notes-app/themes/free-form.css`:

```css
/* Tighter tabs, a quieter sidebar, no border on diagnostics panes. */
:root {
  --color-accent: #2b5b84;
}

[data-part="tab"] {
  padding-block: 2px;
  font-size: 12px;
}

[data-part="sidebar"] {
  --surface-sidebar: #17161a;
}

[data-panel-kind="diagnostics"] [data-part="pane"] {
  border: 0;
}

/* A visual rule tags late items with style_tag = "late" (D155). */
[data-style~="late"] {
  border-inline-start: 3px solid var(--rule-accent);
}
```

Turn it on with `notes css enable`, or from the palette.

## 22. Build order

Needs `W2a` (layers, tokens, and the probe), `W1` (palette), and `W5` (CLI) first.

1. Provide the hooks in section 18, and the protected rules in section 13 with a test that an `!important` rule in the file loses.
2. Parse, allow rules, limit, and the serialized wrapper (sections 12, 14, 15).
3. `free-form-css.json`, the content-security policy, and live reload.
4. The height check (section 16).
5. Recovery: palette command, `--safe`, boot guard, CLI (sections 17 and 19).

## 23. Tests

* An `!important` rule in the file loses to a protected rule, and a normal rule beats a normal app rule.
* The file cannot hide `:root`, `body`, the workbench root, or the open palette.
* A `z-index` overlay in the file does not cover the open palette.
* Each blocked at-rule and URL form is dropped with its code, and the rest of the file still loads.
* Every form of remote address (`url()`, `image-set()` strings, a custom property, an escaped spelling, and `var()` inside an address function) is dropped before the renderer receives the text.
* A version that changes a line height between cursor states is refused with `css.height_check`.
* The size limit gives `css.too_large`. An invalid `free-form-css.json` leaves the CSS off.
* A missing or off switch applies nothing, whatever the file holds.
* `--safe` applies nothing and writes nothing. The boot guard turns the CSS off after a start that never reached `ready`, and does nothing when the hash equals `last_good`.
* CLI `status`, `enable`, `disable`, and `check`, with their exit codes.
* Every hook in section 18 exists on the right element, and `data-style` is absent on an item that has no tag.

## 24. Open items

* `<dialog>` with `showModal()` must be confirmed on the oldest WebKitGTK the app supports. If it is missing there, record that in the spike table (D107) and use the safe-start and CLI paths for that platform.
