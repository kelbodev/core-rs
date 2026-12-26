# Native interface — described sections (draft)

Status: **draft**, branch `feature/native-ui`. Nothing here is part of the extension contract yet. Direction in [ARCHITECTURE.md](ARCHITECTURE.md#native-interface-direction) and ROADMAP ("After 3.0.0").

## Idea

An extension's section is described, not programmed: `ui.json` is a tree of components (layout, toolbar, inputs, buttons, tables, texts) bound to the extension's routes and to a small local state. Kelbo draws the tree with native widgets. A part that needs a web engine (the terminal's xterm, the editor's CodeMirror, a diagram) is a `web` block in the tree: a webview of its own, placed by the native layout, loading a file the manifest declares. So the terminal gets native tabs, toolbar and settings around a web terminal.

The logic stays in the backend. A described section has no JavaScript of its own: an action calls a route, and the route answers with data and, when the interface has to react (a toast, a confirmation that retries with other values, sources to reload), with a `ui` directive. An extension in Rust or JavaScript keeps its routes as they are; only what the page did in `view.js` moves into the answers.

`"frontend": { "ui": "ui.json" }` in the manifest instead of `html`/`js`/`css`. Kelbo 3's extensions are its own (extensions-rs), separate from Kelbo 2's: each moves to a described section and drops its web page, with no version for both; the web section stays only until an extension is converted.

## `ui.json`

```json
{
  "version": 1,
  "state": { "search": "", "mine": true },
  "data": { "list": { "get": "/list", "reloadOn": ["show", "refresh"] } },
  "root": { "type": "column", "children": [ ... ] }
}
```

- `state`: values owned by the section (inputs and checkboxes are bound to them by name).
- `data`: named sources, each a `GET` route of the extension (declared in `backend.routes`), loaded when the section is shown and reloaded on the listed triggers: `show`, `refresh` (the header's refresh), `language`, `event:<type>` (an event of the extension, `ctx.events.emit`).
- A source with `"from": "<code>"` reads a route of another extension (as `ctx.apiFor(code)` in Kelbo 2): when that extension is missing or off the source stays empty, with no message. Its routes are not checked against this manifest.
- `root`: the component tree.

### Values

Where a component takes a value it is a literal, or a path: `$state.<name>`, `$data.<source>.<field>…`, `$row.<field>…` (inside a table row). Texts are catalog keys of the extension (`"refresh"`), or `{ "key": "count", "params": { "count": "$rows.length" } }`; `core.` keys are the core's. `{ "error": "$data.x.error" }` is the message of an API error (`{ code, params, error }`): `errors.<name>` of the extension's catalog with the params, or the error's text. `{ "$if": [condition, text, text] }` is one of two texts (`""` is the empty text). A `tone` taken from the data can also be a `#rrggbb` color (a group's color). No expressions beyond paths and two operators for conditions, `{ "$eq": [a, b] }` and `{ "$not": x }` (a text for one platform, `"visible": { "$eq": ["$data.list.platform", "win32"] }`): anything else computed comes from the backend.

### Components

| `type` | Fields |
|---|---|
| `column`, `row` | `children`, `gap` (`small`, `medium`, `large`); the section's root with `"padding": "none"` reaches the edges of the section, with no margin (a `web` block over the whole area) |
| `split` | `direction` (`horizontal`, `vertical`), `children` (2), `sizes` (fractions), `id` (to remember the sizes) |
| `tabs` | `tabs: [{ id, label, child }]` |
| `toolbar` | `children` |
| `text` | `text`, `style` (`normal`, `muted`, `mono`, `title`, `badge`) |
| `value` | `value` (a path, shown as it is: a list joined with `, `, an empty value as `—`), `style`, `missing` (text when the value is empty) |
| `input` | `bind` (state name), `placeholder` |
| `checkbox` | `bind`, `label` |
| `select` | `bind`, `options: [{ value, label }]` or `options: "<path to a list>"` with `value` and `label` fields |
| `button` | `label`, `icon`, `variant` (`ghost`, `primary`, `danger`), `action`, `visible` (path) |
| `table` | `rows` (path to a list), `columns: [{ header?, cell, width?, align? }]` (a column of buttons is aligned to the right unless `align` says `start` or `center`), `empty`, `search` (`{ "query": "$state.search", "fields": [...] }`), `where` (`[{ "field": "own", "is": true, "when": "$state.mine" }]`), `count` (state name the shown rows count goes to), `fit` (`true`: as tall as its rows instead of filling the space, for several tables one under another) |
| `fields` | `items` (path to a list of field descriptions from the backend: `{ key, label, type: text\|number\|password\|select\|checkbox, options: [{ value, label }], placeholder, hint, dependsOn, default }`; a `checkbox` writes `true` or `false` once touched and shows `default` until then, a `select` shows the choice of its `default`, or the one with an empty value), `bind` (a state object: each field writes its value under its `key`; choosing a value empties the fields whose `dependsOn` names it). For forms decided by data, as a tunnel transport's settings |
| `card` | `title`, `actions` (a node beside the title), `gap`, `children`, `tone` (a fixed border tone), `color` (from the data: `#rrggbb` or a tone; border and a tinted background, like a sticky note) |
| `each` | `items` (path to a list), `as`, `children` (repeated for each item), `direction` (`column`, `row`, `wrap`: the items go to the next line when they do not fit, aligned to the left), `gap`, `empty`, `scroll` |
| `progress` | `value` (0..1), `tone`; in a row it takes the free width and is centered vertically |
| `swatch` | `color` (`#rrggbb` or a tone, from the data), `text` (inside), `textColor`, `selected` (a ring), `action` (clickable) |
| `slider` | `bind` (a number of the state), `min`, `max`, `step`, `track` (`plain`, `hue`: the hue wheel 0–360, `gradient`: from `from` to `to`, colors from the data), `change` (action when released) |
| `web` | `id`, `src` (a file declared in `frontend.web`), `params` (values from the state passed to the page, see "Web blocks") |

A table cell is a `text`, a `button` or a `row` of them, with `$row` paths.

### Actions

```json
{ "call": { "method": "POST", "path": "/stop", "body": { "port": "$row.port", "pid": "$row.pid", "force": false } },
  "confirm": { "title": { "key": "confirm.title", "params": { "port": "$row.port" } }, "text": "confirm.text" } }
```

`confirm` describes the whole question: `title`, `text`, `code` (a value shown in monospace, a command or a path), `notes` (secondary lines, each with its own `visible`), `ok` and `variant` (the button that confirms, `core.action.confirm` and primary by default) and up to three `alternatives`, `{ label, variant, body }`: other buttons that make the same call with their `body` fields added (`{ "label": "forceStop", "variant": "danger", "body": { "force": true } }`).

- `{ "reload": "<source>" }`: load a source again.
- `{ "call": { method, path, body } }`: call a route of the extension (`POST`, `PUT`, `DELETE`); `confirm` asks first. An error answer becomes a toast with its message, as `ctx.api` does now.
- `{ "core": "<panel>" }`: a panel of the core: `projects`, `extensions`, `mcp`, or `vault`, the master password (create or unlock); once it is unlocked every native section reloads its sources (a project's encrypted prescripts, a secret behind it).
- `{ "eyedropper": "<state key>" }`: the eyedropper over the whole screen. Kelbo's window is minimized, the screen it was on is photographed (on macOS this needs the Screen Recording permission; on Linux X11 or XWayland), and a full-screen window shows the photo with a magnifier and the color under the pointer: a click puts `#rrggbb` in the state key, Esc or a right click cancels. The Color Picker uses it for its selected color.
- `{ "section": "<code>", "set": { … }, "open": "<dialog>" }`: show the section of another extension, with values for its state (the keys of its `ui.json`, computed here) and one of its dialogs open: Kubernetes opens the Tunnel section's server dialog filled for a port-forward.
- What the interface shows after a call is decided by the extension's backend: the answer of the route may carry `"ui"`, `{ "toast": { "text", "detail", "kind" }, "reload": ["list"], "confirm": { … }, "then": { method, path, body } }`. Texts are keys of the extension's catalog with their values already filled (`{ "key": "stopped.signal", "params": { "port": "18081" } }`), drawn in the user's language; `confirm` is the same as in `ui.json` and `then` the call it makes when confirmed (a route of the extension, checked like `ui.json`). Without `ui` every source is reloaded. Ports answers `/stop` with the toast for the port freed, or, when the port is still in use, the question to force it.

## Validation

## Web blocks

A `web` block is a child webview of the window, over the place the native layout gives it, loading `/ext/<code>/<src>?lang=<lang>&<params>`. `frontend.web` lists the page and what it needs: files, and folders with `/` at the end (`"vendor/xterm/"`), whose files are all served; nothing else of the extension's folder is.

Before its own scripts the page finds:

- the theme's variables on `:root` (`--bg`, `--surface`, `--surface2`, `--border`, `--text`, `--muted`, `--accent`, `--terminal-bg`, `--ansi-*`…), the same ones the native parts use;
- `window.kelbo`: `id` (the block's), `params` (as worked out from the state), `reply(ui)` (the section handles it as the `ui` of a route's answer: `toast`, `set`, `open`, `close`, `reload`, `confirm` with `then`), `openSection(code, params?)`.

A `src` ending in `.js` is a module instead of a page: the block loads Kelbo's own web shell (`/?embed=1&block=<code>/<src>`), which mounts it alone, full size, with the frontend `ctx` of the extensions (`ui`, `api`, `apiFor`, `core`, `vault`, `projects`, `t`…), as in a web section. The `.html` and `.css` with the same name are its markup and style if `frontend.web` lists them. After `mount(ctx)` the module's `focus(params, ctx)` gets the block's `params` (again at every change) and `message(detail, ctx)` the section's `web` actions. The section's `web` actions sent before the module is mounted are kept and given to `message` right after. In a module `ctx.open(code, params)` asks the window for that section. This is how a workspace too rich for the native components keeps all its features (the database editor, results and grid; the code editor; the terminal).

A described section opened by another with parameters (`ctx.open('editor', { project, path, line })` from a web section or a block, `openSection(code, params)`) finds them in its state as `open`; a block that passes `"goto": "$state.open"` among its `params` gets them in `focus`, and can clear the key with `reply({ set: { open: null } })` so the same parameters work again.

Changed `params` reach the page as a `kelbo-params` event (`event.detail`), without reloading it; the action `{ "web": { "id": "<block>", "message": … } }` of the section as a `kelbo-message` event. The page calls the extension's routes itself (`fetch('/api/ext/<code>/…')`, same origin), and its streams (SSE) the same way.

A block is shown while the native layout shows it: one hidden by `visible`, another tab or another section keeps its page (the terminal keeps its session) but is not drawn. While a dialog or a question of the section is open, its blocks are hidden, because nothing native can be drawn over a child window; for the same reason a toast can end up under a block.

Kelbo reads `ui.json` when the extension is loaded and refuses it with the reasons (the extension is shown as broken, like a manifest error): version, known component types and fields, `bind` names in `state`, `get` and `call` paths among `backend.routes` with that method, `web.src` among the declared files, text keys in the extension's Italian catalog, at most 64 levels and 2000 components. A described section never runs code from the extension in the interface.

## Toolkit: the Slint trial

`native-spike/` (a workspace of its own, workflow "Native spike"): the Ports section as a Slint window (toolbar, search, checkbox, `StandardTableView`) with a terminal below in a wry webview created as a child of the same window (`build_as_child` on Slint's window handle), moved to the area the Slint layout gives it whenever it changes.

- Linux (X11, here under Xvfb): it works, and the webview follows the layout when the window is resized. WebKitGTK needs the GTK loop run from a Slint timer, and without a GPU `WEBKIT_DISABLE_DMABUF_RENDERER=1` (otherwise a GLX error reaches winit's X error handler). In CI (Ubuntu 22.04) too, once the webview is created as soon as the window has its native handle instead of after a fixed delay.
- Windows: it works (Fluent style, WebView2 in place).
- macOS: the first run failed to create the webview: right after start the winit window does not exist yet, and Slint then hands out a handle wry cannot use. Now the webview is created as soon as the native handle is there (also on the other systems). Confirmed on a `macos-latest` runner (run 51935491869, 26 December 2026): the Slint window and the child webview (the web block) both draw, the webview follows the layout (976×289) and keeps running, with no `webview:` error in the log.
- Wayland: wry child webviews are X11 only; under Wayland the window would run through XWayland, or the web blocks would need `build_gtk` in a GTK container, which Slint does not give.
- Themes: Slint's own widgets only take a light or dark scheme (their palette can be read, not set, in Slint 1.19), so the trial draws its own components (button, field, checkbox, table) from a Slint `global Theme`. Kelbo fills it from the active theme's stylesheet: the `:root` block of `shell.css` for Kelbo Dark, a theme's variables over those for the others (only `#hex` and `rgb()/rgba()` values, as the contract allows). The web block gets the same variables as a stylesheet, so the terminal uses `--terminal-bg`, `--ansi-*` as it does today. Switching theme fills the global again and sends the new stylesheet to the webview: everything changes at once, nothing is reopened. Tried with Kelbo Dark, Kelbo Light and Kelbo Dim (`native-spike/themes/`, copies of the stylesheets of `theme-light` and `theme-dim`).
- Memory (Linux, release, PSS): Slint alone with the software renderer about 45 MB; with WebKitGTK loaded in the same process about 80 MB, plus WebKit's own processes as today.


## Renderer: `ui.json` drawn by Slint

`native-spike/src/bin/render/` reads a `ui.json`, validates it with `kelbo-ui-model` against the extension's manifest and Italian catalog, generates Slint source for the section (`codegen.rs`, from the components of `lib.slint` drawn with the theme) and compiles it at run time with `slint-interpreter`. State, search, filters, counts, texts with plurals, confirmations and calls stay in Rust (`main.rs`); requests go to Kelbo's routes in threads and their results come back on Slint's loop.

Tried on the Ports section (`ui-model/tests/ports.ui.json`) against a real Kelbo 3 with the extension installed: the list of ports, search, "only my processes", the count with its plural, Refresh, and Stop with the same dialog as the JavaScript (command, the hint on SIGTERM and SIGKILL for the platform, Cancel / Force close / Stop); both stops freed the port and the list reloaded. The generated source is about 280 lines for this section.

What the JavaScript page did after a stop now comes from the backend of Ports (`ui` in the answer of `/stop`): the toast for the port freed, with "forced" after a forced stop, and, for a process that ignores SIGTERM, the question to force it, whose answer makes the forced call; tried with a Node process that ignores SIGTERM. Stop is shown only where the list says `canStop` (a process of the user that is not Kelbo).

Still to settle: the confirmation lines are drawn from models, so a new kind of line (a list, a link) is a change to `lib.slint`, not to the generator.

## Open points

- The toolkit: native widgets and several webviews in one window on macOS, Windows and Linux (X11 and Wayland).
- Themes for the native parts and the web blocks together; keyboard focus across them.
- Lists that update one row at a time (events with data, not a reload).
