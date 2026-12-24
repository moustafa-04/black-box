# الصندوق الأسود

A Windows app that watches a home internet connection, says where a problem is, and explains lag in
Overwatch. Everything it measures stays on the PC.

It is built in four phases. This is the first: probing, storage and diagnosis, with a temporary
screen that shows the numbers.

## Layout

| Folder | What it is |
|---|---|
| `crates/core` | Schedule, diagnosis, incidents, storage, Arabic texts and a simulated network. Knows nothing about Windows, so its tests run anywhere. |
| `crates/platform` | Pings, name lookups, the route, the network link and sleep on Windows. Needs no administrator rights. |
| `src-tauri` | The window. |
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
`ui\node_modules\.bin\tauri build`.

## What it leaves alone

It never touches the game: no injection, no hooks, no reading of its memory, no changed packets, no
automation.

It sends pings to the devices on the route, to 1.1.1.1 and to 8.8.8.8, looks up four well-known
names, and opens a test page of Cloudflare and one of Microsoft only when pings fail everywhere.

The measurements are in `%LOCALAPPDATA%\net.blackbox.desktop`. Raw data is kept for 7 days and
one summary per minute for a year. Uninstalling leaves them there.
