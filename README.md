# الصندوق الأسود

A Windows app that watches a home internet connection, says where a problem is, and explains lag in
Overwatch. Everything it measures stays on the PC.

It is built in four phases. Two are done: probing, storage and diagnosis, and then the main screen,
the icon beside the clock and a simulation of faults. Match mode for Overwatch with its overlay, and
the timeline with the report for the provider, are still to come.

## Layout

| Folder | What it is |
|---|---|
| `crates/core` | Schedule, diagnosis, incidents, storage, Arabic texts and a simulated network. Knows nothing about Windows, so its tests run anywhere. |
| `crates/platform` | Pings, name lookups, the route, the network link and sleep on Windows. Needs no administrator rights. |
| `src-tauri` | The window, the icon beside the clock, and starting with Windows. |
| `ui` | The page inside the window (Svelte). |
| `e2e` | Installs the finished app on a real Windows and uses it. |

[docs/DIAGNOSIS.md](docs/DIAGNOSIS.md) explains how a verdict is reached and which test covers which
rule.

## Working on it

```bash
npm ci --prefix ui
cargo test -p blackbox-core
```

`ui/node_modules/.bin/tauri dev` opens the window. Outside Windows it shows a simulated network,
because there is nothing to measure with.

The installer is built by GitHub on every push, or on Windows with
`ui\node_modules\.bin\tauri build`. GitHub then installs it on a fresh Windows, uses it like a person
would, and keeps pictures of it.

## The window and the simulation

Closing the window ends the page and the browser engine behind it. The measurements go on, and the
icon beside the clock shows how things are. Its three states differ in shape, not only in color.

The simulation, in the settings, lets each kind of fault happen on a pretend network. What comes
back from it goes through the same diagnosis, the same texts and the same screen as the real thing,
but never into the real log. The real measurements go on meanwhile.

## What it leaves alone

It never touches the game: no injection, no hooks, no reading of its memory, no changed packets, no
automation.

It sends pings to the devices on the route, to 1.1.1.1 and to 8.8.8.8, looks up four well-known
names, and opens a test page of Cloudflare and one of Microsoft only when pings fail everywhere.

The measurements are in `%LOCALAPPDATA%\net.blackbox.desktop`. Raw data is kept for 7 days and
one summary per minute for a year. Uninstalling leaves them there.
