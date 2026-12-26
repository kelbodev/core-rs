# Native interface — described sections (draft)

Status: **draft**, branch `feature/native-ui`. Nothing here is part of the extension contract yet; the contract stays Kelbo 2's `docs/EXTENSIONS.md` until this is decided. Direction in [ARCHITECTURE.md](ARCHITECTURE.md#native-interface-direction) and ROADMAP ("After 3.0.0").

## Idea

An extension's section is described, not programmed: `ui.json` is a tree of components (layout, toolbar, inputs, buttons, tables, texts) bound to the extension's routes and to a small local state. Kelbo draws the tree with native widgets. A part that needs a web engine (the terminal's xterm, the editor's CodeMirror, a diagram) is a `web` block in the tree: a webview of its own, placed by the native layout, loading a file the manifest declares. So the terminal gets native tabs, toolbar and settings around a web terminal.

The logic stays in the backend. A described section has no JavaScript of its own: an action calls a route, and the route answers with data and, when the interface has to react (a toast, a confirmation that retries with other values, sources to reload), with a `ui` directive. An extension in Rust or JavaScript keeps its routes as they are; only what the page did in `view.js` moves into the answers.

It is a contract next to the current one: `"frontend": { "ui": "ui.json" }` in the manifest instead of `html`/`js`/`css`. An extension that keeps its web section works as today, in Kelbo 3 and in Kelbo 2.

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
- `root`: the component tree.

### Values

Where a component takes a value it is a literal, or a path: `$state.<name>`, `$data.<source>.<field>…`, `$row.<field>…` (inside a table row). Texts are catalog keys of the extension (`"refresh"`), or `{ "key": "count", "params": { "count": "$rows.length" } }`; `core.` keys are the core's. No expressions beyond paths and two operators for conditions, `{ "$eq": [a, b] }` and `{ "$not": x }` (a text for one platform, `"visible": { "$eq": ["$data.list.platform", "win32"] }`): anything else computed comes from the backend.

### Components

| `type` | Fields |
|---|---|
| `column`, `row` | `children`, `gap` (`small`, `medium`, `large`) |
| `split` | `direction` (`horizontal`, `vertical`), `children` (2), `sizes` (fractions), `id` (to remember the sizes) |
| `tabs` | `tabs: [{ id, label, child }]` |
| `toolbar` | `children` |
| `text` | `text`, `style` (`normal`, `muted`, `mono`, `title`, `badge`) |
| `value` | `value` (a path, shown as it is: a list joined with `, `, an empty value as `—`), `style`, `missing` (text when the value is empty) |
| `input` | `bind` (state name), `placeholder` |
| `checkbox` | `bind`, `label` |
| `select` | `bind`, `options: [{ value, label }]` or `options: "<path to a list>"` with `value` and `label` fields |
| `button` | `label`, `icon`, `variant` (`ghost`, `primary`, `danger`), `action`, `visible` (path) |
| `table` | `rows` (path to a list), `columns: [{ header?, cell }]`, `empty`, `search` (`{ "query": "$state.search", "fields": [...] }`), `where` (`[{ "field": "own", "is": true, "when": "$state.mine" }]`), `count` (state name the shown rows count goes to) |
| `web` | `id`, `src` (a file declared in `frontend.web`), `params` (values passed to the page) |

A table cell is a `text`, a `button` or a `row` of them, with `$row` paths.

### Actions

```json
{ "call": { "method": "POST", "path": "/stop", "body": { "port": "$row.port", "pid": "$row.pid", "force": false } },
  "confirm": { "title": { "key": "confirm.title", "params": { "port": "$row.port" } }, "text": "confirm.text" } }
```

`confirm` describes the whole question: `title`, `text`, `code` (a value shown in monospace, a command or a path), `notes` (secondary lines, each with its own `visible`), `ok` and `variant` (the button that confirms, `core.action.confirm` and primary by default) and up to three `alternatives`, `{ label, variant, body }`: other buttons that make the same call with their `body` fields added (`{ "label": "forceStop", "variant": "danger", "body": { "force": true } }`).

- `{ "reload": "<source>" }`: load a source again.
- `{ "call": { method, path, body } }`: call a route of the extension (`POST`, `PUT`, `DELETE`); `confirm` asks first. An error answer becomes a toast with its message, as `ctx.api` does now.
- A route answers what it answers now; an answer may add `"ui"`: `{ "toast": { "text", "kind" }, "reload": ["list"], "confirm": { "title", "text", "then": <action> } }`, so a follow-up question (stop with force, after a stop that did not free the port) is decided by the backend.

## Validation

Kelbo reads `ui.json` when the extension is loaded and refuses it with the reasons (the extension is shown as broken, like a manifest error): version, known component types and fields, `bind` names in `state`, `get` and `call` paths among `backend.routes` with that method, `web.src` among the declared files, text keys in the extension's Italian catalog, at most 64 levels and 2000 components. A described section never runs code from the extension in the interface.

## Toolkit: the Slint trial

`native-spike/` (a workspace of its own, workflow "Native spike"): the Ports section as a Slint window (toolbar, search, checkbox, `StandardTableView`) with a terminal below in a wry webview created as a child of the same window (`build_as_child` on Slint's window handle), moved to the area the Slint layout gives it whenever it changes.

- Linux (X11, here under Xvfb): it works, and the webview follows the layout when the window is resized. WebKitGTK needs the GTK loop run from a Slint timer, and without a GPU `WEBKIT_DISABLE_DMABUF_RENDERER=1` (otherwise a GLX error reaches winit's X error handler). In CI (Ubuntu 22.04) too, once the webview is created as soon as the window has its native handle instead of after a fixed delay.
- Windows: it works (Fluent style, WebView2 in place).
- macOS: the first run failed to create the webview: right after start the winit window does not exist yet, and Slint then hands out a handle wry cannot use. Now the webview is created as soon as the native handle is there (also on the other systems); waiting for a runner to confirm.
- Wayland: wry child webviews are X11 only; under Wayland the window would run through XWayland, or the web blocks would need `build_gtk` in a GTK container, which Slint does not give.
- Themes: Slint's own widgets only take a light or dark scheme (their palette can be read, not set, in Slint 1.19), so the trial draws its own components (button, field, checkbox, table) from a Slint `global Theme`. Kelbo fills it from the active theme's stylesheet: the `:root` block of `shell.css` for Kelbo Dark, a theme's variables over those for the others (only `#hex` and `rgb()/rgba()` values, as the contract allows). The web block gets the same variables as a stylesheet, so the terminal uses `--terminal-bg`, `--ansi-*` as it does today. Switching theme fills the global again and sends the new stylesheet to the webview: everything changes at once, nothing is reopened. Tried with Kelbo Dark, Kelbo Light and Kelbo Dim (`native-spike/themes/`, copies of the stylesheets of `theme-light` and `theme-dim`).
- Memory (Linux, release, PSS): Slint alone with the software renderer about 45 MB; with WebKitGTK loaded in the same process about 80 MB, plus WebKit's own processes as today.


## Renderer: `ui.json` drawn by Slint

`native-spike/src/bin/render/` reads a `ui.json`, validates it with `kelbo-ui-model` against the extension's manifest and Italian catalog, generates Slint source for the section (`codegen.rs`, from the components of `lib.slint` drawn with the theme) and compiles it at run time with `slint-interpreter`. State, search, filters, counts, texts with plurals, confirmations and calls stay in Rust (`main.rs`); requests go to Kelbo's routes in threads and their results come back on Slint's loop.

Tried on the Ports section (`ui-model/tests/ports.ui.json`) against a real Kelbo 3 with the extension installed: the list of ports, search, "only my processes", the count with its plural, Refresh, and Stop with the same dialog as the JavaScript (command, the hint on SIGTERM and SIGKILL for the platform, Cancel / Force close / Stop); both stops freed the port and the list reloaded. The generated source is about 280 lines for this section.

Gaps found against the JavaScript page, to settle in the contract:

- The toast after a stop ("port 18081 freed", from `stopped.<via>`) and the second question when the port is still in use (`stillListening`, then a forced stop) need the backend: either the route adds `ui` to its answer, or an action gets a `done` text with values from the answer (`$result.via`). Today `/stop` of Ports answers only data.
- Stop is shown on Kelbo's own row too: the page hid it for `owner.type === "kelbo"`. A field from the backend (`canStop`) is simpler than a third operator.
- The confirmation lines are drawn from models, so a new kind of line (a list, a link) is a change to `lib.slint`, not to the generator.

## Open points

- The toolkit: native widgets and several webviews in one window on macOS, Windows and Linux (X11 and Wayland).
- Themes for the native parts and the web blocks together; keyboard focus across them.
- Lists that update one row at a time (events with data, not a reload).
- What Kelbo 2 does with an extension that has only `ui.json` (today: it needs `html`/`js`; an extension may ship both).
