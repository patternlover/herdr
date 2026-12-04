# herdr — folder sidebar fork

Personal fork of [herdrdev/herdr](https://github.com/herdrdev/herdr), based on the
`v0.9.5` release. Not affiliated with or endorsed by upstream. Last updated 2026-12-04.

The sidebar and agent switching are client-side only: the wire protocol is unchanged, so
this build talks to stock herdr 0.9.5 servers (local or over SSH). Folder workspaces
(below) is the one server-side change: it works only where the server runs this build.

## What it adds

`agent_panel_sort = "folders"` turns the Agent panel into a tree:

```text
 ▾ mac
   ▾ ~/dev
     ▾ /ambient-harness
       ◐ harness
         ├ ◐ explore repo
         └ ○ reviewer
     ○ gift_mdv
 ▸ serverlover ○ 1
```

- One row per machine, then the panes' working directories as a file tree: subfolders
  first (alphabetical), then the agents that run in the folder itself.
- Machine and folder rows collapse on click. A collapsed row shows how many agents it
  hides, in the colour of the most urgent state. Collapsed rows persist with the other
  client preferences.
- The machine row uses a pane's `host` metadata token when present, so the local machine
  reads as its name instead of `Local`.
- A pane can report its subagents in a `subagents` token (`state:label` entries
  separated by `|`, states `working`/`blocked`/`done`/`idle`); they render indented under
  the agent.

Browser-style agent switching: `next_recent_agent` (e.g. `ctrl+tab`) jumps to the agent
used before the current one, across machines; pressing it again within 1.2 s walks
further back through the history, and the agent you land on becomes the most recent one
once you pause. `previous_recent_agent` (e.g. `ctrl+shift+tab`) walks the other way.
Both are unset by default. On macOS, `ctrl+tab` is AppKit's "Show Next Tab" and never
reaches Ghostty, even with `unbind`. Move those menu items elsewhere (titles are
localized: on an Italian system they are "Mostra pannello successivo/precedente"), quit
and reopen Ghostty, then have Ghostty send the sequence:

```bash
defaults write com.mitchellh.ghostty NSUserKeyEquivalents \
  '{ "Show Next Tab" = "@~^$]"; "Show Previous Tab" = "@~^$["; }'
```

```text
keybind = ctrl+tab=text:\x1b[9;5u
keybind = ctrl+shift+tab=text:\x1b[9;6u
```

## Folder workspaces (server side)

`terminal.folder_workspaces = true` makes herdr folder based: one workspace per folder.
When a pane's shell changes folder, the pane follows it.

- Folder = the Git checkout root when the cwd is inside one (a `cd` into a subfolder of
  the same repo moves nothing), otherwise the directory itself.
- If another workspace already owns that folder, the pane moves there as a new tab.
  Otherwise it moves to a new workspace, except when it is alone in its workspace: then
  that workspace becomes the folder's, keeping its id and position. A workspace left
  empty by a move closes.
- Home, `/` and Herdr-managed worktree workspaces never trigger a move. Only an actual
  change counts, so restoring a session moves nothing.
- The trigger is the shell's OSC 7 report (`file:///path`, empty host or `localhost`).
  zsh and bash do not send it by default inside herdr: add a `chpwd` hook (zsh) or a
  `PROMPT_COMMAND` (bash) that prints `\e]7;file://$PWD\e\\`.

```toml
[terminal]
folder_workspaces = true
```

The server reads it, so restart the herdr server after installing this build.

Every other mode renders exactly like upstream. The header toggle only cycles through
`folders` when the config sets it; otherwise it keeps the stock `grouped`/`priority`
toggle.

## Build and install

Requirements: rustup (the repo pins Rust 1.96.1) and Zig 0.16.0.

```bash
git clone -b folder-sidebar https://github.com/patternlover/herdr.git herdr-fork
cd herdr-fork
ZIG=/path/to/zig-0.16.0/zig cargo build --release --locked
cp ~/.local/bin/herdr ~/.local/bin/herdr.stock   # keep the stock binary
cp target/release/herdr ~/.local/bin/herdr
```

Then in `~/.config/herdr/config.toml`:

```toml
[ui]
agent_panel_sort = "folders"
```

To try it next to an installed herdr instead, `./try.sh` runs this build as an extra
client of the running server, with its own config (`~/.config/herdr-fork/`) and state
(`~/.local/state/herdr-fork/`).

Stock herdr rejects `"folders"` in its config, so set it only where this build runs.
Installing a herdr update replaces the binary with upstream again.
