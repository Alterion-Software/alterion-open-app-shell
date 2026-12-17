# alterion-open-app-shell

The shared base of the Alterion office applications. Every application
(Open Project, Open Docs, Open Sheets, Open Deck) is the same shell around a
different editor: the same title bar and window buttons, theme, icons, text
inputs and menus, the same ribbon and File menu frames, the same account,
update, handoff, crash recovery and settings machinery, and the same splash
launcher. This repository is that shell, written once, plus the patched gpui
every application builds against.

Open Sheets and Open Project are on it. Open Docs moves next (PLAN.md, Phase 0).

## What is in it

```text
alterion-open-app-shell/
  Cargo.toml                    workspace, and the one [patch.crates-io] for gpui
  LICENSE                       Apache-2.0, shown verbatim by the welcome page
  vendor/                       gpui, gpui-macros, gpui_platform_linux, patched to build on stable
  crates/
    alterion-open-app-shell/    the shell (lib name `alterion_shell`)
    alterion-mcp-base/          MCP wire format, application catalogue, socket
    alterion-mcp/               the bridge binary: `alterion-mcp <app>`
    alterion-procname/          LD_PRELOAD shim that names the process
    alterion-video/             video decoding for the media apps
    alterion-fonts/             missing fonts: what may be downloaded, the fetch, the install (no gpui)
```

The modules of `alterion_shell`:

| Module | What it does |
|---|---|
| `identity` | `AppIdentity`, who the application is. Set once in `main`. |
| `brand`, `icons`, `fonts`, `fontlist`, `theme` | The logo, the icon set and asset source, the bundled Inter and the machine's fonts, the font list, the two palettes. |
| `chrome` | Drag region, window buttons, resize edges, the close guard. |
| `controls` | Text inputs (single line, multi line, `bare`, `overlay`, `password`), buttons, selects, scrollbars, tooltips. |
| `floating` | Menus, popovers and modals, including `menu_below` and `popover_below`, which open under their control. |
| `font_download` | Fonts a document names and the machine lacks: `alterion-fonts` re-exported, the download as one job, and loading what it installed into gpui. |
| `colour_picker` | The theme colour grid and the More Colours dialog. |
| `viewport` | Virtual lists. |
| `ribbon` | The ribbon frame: title bar, tab strip, File button, body, pin and peek, `Kit` (the buttons groups are built from), `ComboBox`. |
| `backstage` | The File menu's pieces (headings, option rows, cards, tiles, fields) and the About page. |
| `dialogs` | The dialog frame (`Shape`, `frame`) and form helpers. |
| `welcome` | Licence, patch notes and support pages, through `WelcomeHost`. |
| `preview` | SVG markup to an image. |
| `settings` | The config folder, the settings file, `CoreSettings` (the sections every app shares), `Values` for an app's own sections. |
| `keymap` | The `Command` trait, a generic `Keymap<A>`, `install`, shortcut spelling, `Cancel`. |
| `recovery` | Crash snapshots, through the `Snapshot` trait. |
| `handoff` | One window per application: a second launch hands its file or link to the first. |
| `updates` | Release lookup on GitLab (project id optional), a GitHub mirror as fallback, verified install. |
| `launcher` | The splash launcher as a library: `launcher::run`. |
| `applog` | The application log, `applog!` and `applog_verbose!`. |
| `background`, `net`, `quiet` | Work off the interface thread, request errors in words and the system browser, child processes with no console. |
| `cloud` | The Alterion account: device keys, OAuth with PKCE, the token store. Feature `cloud`. |
| `spooler` | Printer discovery and spooling. Feature `print`. |
| `mcp` | Re-export of `alterion-mcp-base`. Feature `mcp`. |

## Downloading missing fonts

`alterion-fonts` (re-exported as `alterion_shell::font_download`) decides
what may be offered for a font a document names and fetches it:

- Google Fonts families under their own names (OFL, Apache, UFL), from the
  google/fonts repository at one pinned commit. The index of families is
  `crates/alterion-fonts/src/google-fonts.tsv`; how to refresh it is at the
  top of `catalogue.rs`.
- For Microsoft fonts, which may not be passed on, a free substitute:
  metric-compatible where one exists (Carlito for Calibri, Caladea for
  Cambria, Arimo for Arial and Helvetica, Tinos for Times New Roman, Cousine
  for Courier New, Gelasio for Georgia) and a labelled look-alike otherwise
  (Noto Sans for Segoe UI and Tahoma, Inter for Aptos, Open Sans for
  Verdana, Inconsolata for Consolas). The substitute installs under its own
  name; the document keeps the name it has.
- Anything else is not offered, and the reason is given.

The only host contacted is `raw.githubusercontent.com`, paths under
`/google/fonts/` only, over HTTPS, with redirects followed only when they
stay on that list. Each family is capped at 20 MB, and every file is read as
a font before it is written. Fonts install for the current user with no
administrator: `~/.local/share/fonts/alterion/<family>/` and `fc-cache`,
`%LOCALAPPDATA%\Microsoft\Windows\Fonts` and `HKCU` registry values, or
`~/Library/Fonts`. Nothing touches the network until somebody asks for a
font, and then off the interface thread.

## AppIdentity

Nothing in the shell spells an application's name. Each application
describes itself once:

| Field | Used for |
|---|---|
| `name` | "Alterion Open Sheets": title bar, welcome, About, OAuth page, log, Windows settings folder, keyring entry. |
| `short` | "Open Sheets": About header, launcher. |
| `slug` | "alterion-open-sheets": config folder on Unix, OAuth client id, release package and binary, seal info strings. |
| `env_prefix` | "AOS": the app's own variables (`AOS_READY_FILE`). |
| `url_scheme` | "aos": handoff and share links. |
| `registry_key` | `Software\Alterion\Open Sheets`, under `HKCU`, for the Windows token store. |
| `gitlab_path`, `gitlab_project_id` | Where releases come from. No id means update checks are off and nothing is asked of anybody. |
| `github_mirror` | Optional read-only mirror, asked after GitLab. |
| `documents` | The file types it opens and saves. |
| `accent` | The launcher's accent colour. |
| `launcher_art` | The drawing on the launcher's side panel. |
| `welcome` | The paragraph that opens the support page. |
| `version`, `changelog` | `env!("CARGO_PKG_VERSION")` and `include_str!("CHANGELOG.md")` of the application. |

Shared environment variables are `ALTERION_LOG_VERBOSE` and
`ALTERION_TEST_ISSUER`. For one release the old names (`AOP_`, `AOD_`,
`AOS_` and the app's own prefix) are still read: see `identity::env_var`.

## How an application uses it

```toml
# Cargo.toml of the app crate
[dependencies]
alterion-open-app-shell = { path = "../../../alterion-open-app-shell/crates/alterion-open-app-shell" }

# root Cargo.toml: the shell's patched gpui, not a copy
[patch.crates-io]
gpui-macros = { path = "../alterion-open-app-shell/vendor/gpui-macros" }
gpui = { path = "../alterion-open-app-shell/vendor/gpui" }
gpui_platform_linux = { path = "../alterion-open-app-shell/vendor/gpui_platform_linux" }
```

Then, first thing in `main`:

```rust
alterion_shell::identity::init(&identity::IDENTITY);
```

and the application supplies only what is its own:

- `RibbonHost` (tabs, current tab, collapsed, File button) and `RibbonView`
  (the view holding a `RibbonFrame`, and `groups` for each tab built with a
  `Kit`). Its `render` returns `alterion_shell::ribbon::render(self, cx)`.
- `WelcomeHost` on whatever holds its state.
- `recovery::Snapshot` for its document type.
- `keymap::Command` for its action enum, and one gpui action to carry it.
- Its settings struct around `CoreSettings`, with its own sections passed to
  `CoreSettings::to_text` and read from `Values`.
- Its backstage pages, built from `backstage` pieces, and its dialogs,
  drawn with `dialogs::frame`.
- A launcher binary of a few lines: `identity::init`, then
  `launcher::run(std::env::args().nth(1))`.

Open Sheets (`../alterion-open-sheets`) is the worked example: its
`identity.rs`, `ribbon.rs`, `workspace.rs` (the `WelcomeHost`),
`recovery.rs`, `settings.rs` and `aos-launcher`.

Tests in an application that reach the shell call `identity::init` first,
as `main` does. The shell's own tests name a test application
(`identity::testing::IDENTITY`) automatically.

## Features

| Feature | Default | What it adds |
|---|---|---|
| `cloud` | yes | The account: `cloud` (device, oauth, tokens). |
| `print` | yes | `spooler`. |
| `collab` | no | Collaboration bookkeeping in the log (`applog::Tally`). The client modules arrive with Open Docs. Implies `cloud`. |
| `mcp` | no | `alterion_shell::mcp`, the MCP base. |

The collaboration server is not part of the shell.

## Checks

```sh
cargo build --workspace
cargo clippy --workspace --all-targets
cargo test --workspace
cargo check --workspace --exclude alterion-video --target x86_64-pc-windows-gnu
```

`alterion-video` is left out of the Windows check because it needs
`FFMPEG_DIR` for that target.
