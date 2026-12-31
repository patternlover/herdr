# herdr — folder sidebar fork

Personal fork of [herdrdev/herdr](https://github.com/herdrdev/herdr), based on the
`v0.9.5` release. Not affiliated with or endorsed by upstream. Last updated 2026-12-31.

The changes are client-side only: the wire protocol is unchanged, so this build talks
to stock herdr 0.9.5 servers (local or over SSH).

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

The machines panel above follows the same toggle in folders mode: under each machine it
lists one row per pane folder (last path component, sorted like the tree below, `~` for
home and `/` for root) instead of the real workspaces. A row shows the branch of the
workspace that lives in that folder (the server computes it only for a workspace's first
tab; elsewhere it falls back to a `branch` metadata token reported by an agent pane there)
and the most urgent state among the agents whose pane
sits there. Clicking a row focuses a pane of the folder: the focused pane wins, then the
most recently used agent there, then its first agent, then its first pane. The rows follow
`[ui.sidebar.spaces]` like workspace rows do.

The tab bar follows the same folders: it lists every tab of the machine with a pane in the
focused pane's folder, whichever workspace owns it, so three workspaces opened in `~/dev`
read as one strip. Clicks, the wheel, `next_tab`/`previous_tab` and `switch_tab` walk that
strip. Tabs of the focused workspace that sit in another folder are reached from the
sidebar. Reordering stays inside the tab's own workspace, and a new tab joins the focused
workspace.

This is a view, not new state: workspaces, tabs and panes are untouched. While the panel
lists folders, the workspace rows are gone, so the selection cursor of
`next_workspace`/`previous_workspace`, the workspace context menu and drag-to-reorder
during that mode have nothing to act on, and the collapsed sidebar and the mobile layout
keep listing real workspaces. A pane that reports no cwd sits in the folder its workspace
would use for a new pane.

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

Every other mode renders exactly like upstream. The header toggle only cycles through
`folders` when the config sets it; otherwise it keeps the stock `grouped`/`priority`
toggle.

## Cursor color

Verified 2026-12-10.

A program inside a pane can set its cursor color with OSC 12 (`ESC ] 12 ; #rrggbb BEL`)
and reset it with OSC 112. This build forwards that color to the outer terminal, so
`pi`, `vim` and anything else that tints its cursor looks the same inside herdr; the
outer terminal gets its own cursor color back on OSC 112, when focus moves to a pane
without one, when the client exits or detaches, and when an endpoint fails.

It is wire-compatible with stock herdr 0.9.5, local or over SSH:

- the client asks for it with an optional `cursor_color: true` field in the endpoint
  hello; an older server ignores the unknown field and simply never sends one,
- the server advertises a `cursor_color` capability and sends an
  `endpoint.cursor-color.v1` `EndpointControl` (`{"color":"#rrggbb"}` or
  `{"color":null}`) to opted-in shells only, when the focused pane's color changes,
- a client that never opted in, or a stock client, ignores the control kind.

No positional wire structure, protocol version or command changed. The color is one
scalar fact per client per render pass (the focused pane of that client's view), and a
pending change makes the retained pane-surface fast path defer once to the full
renderer so it cannot be lost between unrelated repaints. Payloads that are not `#`
plus six hex digits are dropped before reaching the host terminal.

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
