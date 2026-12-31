# Working on Lagsight

## Layout

| Folder | What it is |
|---|---|
| `crates/core` | Schedule, diagnosis, incidents, storage, the texts in both languages and a simulated network. Knows nothing about Windows, so its tests run anywhere. |
| `crates/platform` | Pings, name lookups, pages over HTTPS, the route, the network link, sleep and the list of programs on Windows. Needs no administrator rights. |
| `crates/overlay` | The small window over the game, the key that marks a moment, and the icon beside the clock. |
| `crates/traffic` | The optional service that times the game's packets, and how the app talks to it. |
| `src-tauri` | The window, the icon beside the clock, and starting with Windows. |
| `ui` | The page inside the window (Svelte). |
| `e2e` | Installs the finished app on a real Windows and uses it. |

[DIAGNOSIS.md](DIAGNOSIS.md) explains how a verdict is reached and which test covers which rule.

## Building

You need Rust and Node.js 24.

```bash
npm ci --prefix ui
cargo test -p lagsight-core -p lagsight-overlay -p lagsight-traffic
```

`ui/node_modules/.bin/tauri dev` opens the window. Outside Windows it shows a simulated network,
because there is nothing to measure with.

The installer is built by GitHub on every push, or on Windows with

```bash
cargo build --release -p lagsight-traffic
ui/node_modules/.bin/tauri build --config src-tauri/installer/service.json
```

GitHub then installs it on a fresh Windows, uses it like a person would, with a program that stands
in for the game, and keeps pictures of it. Windows Defender looks at it too.

## Things to keep

- The app never touches a game: no injection, hooks, memory access, changed packets or automation.
  It does not even open the game's process.
- The app itself needs no administrator rights. Only the optional service does, once.
- The service reads addresses, sizes and times, never contents. It has the account with the fewest
  rights that Windows offers for this, takes no orders, runs only while the app listens during a
  game, and lets only one program at a time listen.
- An update is only ever started by the user, never during play, and only installed if its SHA-256 is
  the published one. The app looks nowhere but at the releases of this repository, so their names and
  `SHA256SUMS.txt` have to stay as they are.
- No verdict from a single packet, and no color without a shape or a word beside it.
- Every text exists in English and in Arabic.

## The simulation

The simulation, in the settings, lets each kind of fault happen on a pretend network. What comes
back from it goes through the same diagnosis, the same texts and the same screen as the real thing,
but never into the real log. The pretend network has a day behind it, with trouble of all kinds and
three matches, so there is something to look back at too.

## Publishing a version

1. Raise `version` in `Cargo.toml` and write `docs/releases/<version>.md`.
2. After a change of dependencies, run `node tools/notices.mjs`.
3. Push to `main` and wait until every check has passed.
4. Start the *Release* workflow with the number of that run. It publishes the very installer that
   was checked.
