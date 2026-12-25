# Black Box · الصندوق الأسود

**[اقرأ هذه الصفحة بالعربية](README.ar.md)**

A Windows app that watches a home internet connection, says where a problem is, and explains lag in
Overwatch. Everything it measures stays on the PC. The app speaks English and Arabic: it begins in the
language of Windows, and the settings change it.

![The main screen: the internet is cut, and the fault is between the router and the provider's device](docs/pictures/fault.png)

- **Where is it?** One sentence says how the connection is, and the path below it shows which part is
  at fault: this PC, the router, the cable, the provider, or the game server. It also says how sure
  it is.
- **What happened during the match?** Afterwards it counts the moments of lag and says where most of
  them came from.
- **What happened last night?** The timeline shows the last 24 hours, and a click on any moment shows
  its details.
- It stays beside the clock and needs about 5 MB of memory while its window is closed.

![A review of a match: five moments of lag, four of them between the router and the provider's device](docs/pictures/match.png)

![The timeline of a day, with a row for each place where a fault can be](docs/pictures/timeline.png)

The pictures show the built-in simulation, not somebody's real connection.

## State of the project

It began as an app for one home, and it is not made ready for others yet:
there is no installer to download, so it has to be [built](#working-on-it), and nobody has signed it,
so Windows warns before it starts. No license has been chosen yet either.

**Before you use it with Overwatch:** it does not touch the game, as described
[below](#what-it-leaves-alone), and we know of no ban because of it. But the agreement of Blizzard
forbids, in general words, any unauthorized program that collects information about its games. The
risk is small, not zero, and it is yours. It is greater with the optional service than without.

This project does not belong to Blizzard Entertainment and is not supported by it. Overwatch is a
trademark of Blizzard Entertainment.

## Layout

| Folder | What it is |
|---|---|
| `crates/core` | Schedule, diagnosis, incidents, storage, the texts in both languages and a simulated network. Knows nothing about Windows, so its tests run anywhere. |
| `crates/platform` | Pings, name lookups, the route, the network link, sleep and the list of programs on Windows. Needs no administrator rights. |
| `crates/overlay` | The small window over the game, the key that marks a moment, and the icon beside the clock. |
| `crates/traffic` | The optional service that times the game's packets, and how the app talks to it. |
| `src-tauri` | The window, the icon beside the clock, and starting with Windows. |
| `ui` | The page inside the window (Svelte). |
| `e2e` | Installs the finished app on a real Windows and uses it. |

[docs/DIAGNOSIS.md](docs/DIAGNOSIS.md) explains how a verdict is reached and which test covers which
rule.

## Working on it

```bash
npm ci --prefix ui
cargo test -p blackbox-core -p blackbox-overlay -p blackbox-traffic
```

`ui/node_modules/.bin/tauri dev` opens the window. Outside Windows it shows a simulated network,
because there is nothing to measure with.

The installer is built by GitHub on every push, or on Windows with

```bash
cargo build --release -p blackbox-traffic
ui/node_modules/.bin/tauri build --config src-tauri/installer/service.json
```

GitHub then installs it on a fresh Windows, uses it like a person would, with a program that stands
in for the game, and keeps pictures of it. Windows Defender looks at it too, because nobody has
signed it.

## The window and the simulation

Closing the window ends the page and the browser engine behind it. The measurements go on, and the
icon beside the clock shows how things are. Its three states differ in shape, not only in color.

The simulation, in the settings, lets each kind of fault happen on a pretend network. What comes
back from it goes through the same diagnosis, the same texts and the same screen as the real thing,
but never into the real log. The real measurements go on meanwhile. The pretend network has a day
behind it, with trouble of all kinds and three matches, so there is something to look back at too.

## During play

Match mode begins when `Overwatch.exe` shows up in the list of running programs and ends when it is
gone. It also knows some other games: Valorant, Call of Duty, Counter-Strike 2, Fortnite, Apex
Legends, Marvel Rivals, Rainbow Six Siege, PUBG, Battlefield 6, League of Legends, Dota 2, Rocket
League and EA Sports FC 26. With these it only measures the line and reviews it afterwards. The
small window and the key stay away unless the settings say otherwise, and the service does not listen
to them. Nobody has tried the app with these games yet, and each has its own rules.
 A small window over the game shows the state and the reply time and grows only when something
is wrong. A key, F8 unless one chooses another, marks a moment of lag.

Without administrator rights nobody can see which server the game talks to. The optional service
can. It is installed from the settings, after Windows has asked, runs only while the app listens
during a game, and tells the app the address, size and time of every packet of the game, and how
much each program uses the network. It has the account with the fewest rights that Windows offers
for this, takes no orders, and lets only one program at a time listen. It can be removed in the
settings of the app or of Windows, and the uninstaller of the app offers to take it along.

## Looking back

The timeline shows the last 24 hours, or less while there are fewer. It can be zoomed down to two
minutes and dragged back as far as the records go. One line shows the reply time of the nearest
public server, and below it a row for every place on the route shows when it was in trouble. An
outlined mark in more than one row is a single fault whose place is unsure. Hatched is time without
data, because the PC was off or asleep, and is never counted as a fault.

A click on any moment, on an event in the list or on a lag in a match shows what was known then:
what was wrong and how sure that is, every single ping within 30 seconds of it, and what this PC
did.

After a match the page says how many moments of lag it had and where most of them came from, with
every one of them in a list. Without the service nobody knows when a match begins and ends, so it
says the same about the whole time that the game ran.

## What it leaves alone

It never touches the game: no injection, no hooks, no reading of its memory, no changed packets, no
automation. It does not even open the game's process. It knows the game by its name in the list that
Task Manager shows, and the small window is an ordinary window that lets every click through.

It sends pings to the devices on the route, to 1.1.1.1 and to 8.8.8.8, and during a match, if the
service has found the game server, twice a second to that one or to the last device before it. It
looks up four well-known names, and opens a test page of Cloudflare and one of Microsoft only when
pings fail everywhere.

The measurements are in `%LOCALAPPDATA%\net.blackbox.desktop`. Raw data is kept for 7 days and
one summary per minute for a year. Uninstalling leaves them there.
