<div align="center">

<img src="src-tauri/icons/icon.svg" width="96" alt="">

# Lagsight

**See where your lag comes from.**

Lagsight watches your internet connection around the clock and tells you, in one plain sentence,
which part is at fault: your PC, your router, the line, your provider or the game server.

[![CI](https://github.com/moustafa-04/lagsight/actions/workflows/ci.yml/badge.svg)](../../actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4.svg)

**[Download for Windows](../../releases/latest)** · **[العربية](README.ar.md)**

</div>

![Lagsight says that the internet is cut and that the problem is on the line to the provider](docs/pictures/fault.png)

## Why Lagsight

A speed test says that everything is fine. The ping in the game looks normal. And still your
character snaps back to where it was a second ago.

Lag like this is over before you can look for it. Lagsight is already measuring when it happens. It
pings every device between you and the internet at the same moment, compares who answered and who
did not, and works out which link failed. When the evidence is weak, it says so instead of guessing.

## What it does

- **Names the place of the fault.** The path from your PC to the game server is drawn on the first
  screen, and the broken link stands out at once.
- **Says how sure it is.** Every verdict comes with a level of confidence. A single lost packet is
  never called a fault.
- **Knows your kind of connection.** Fiber, DSL, TV cable, 4G and 5G, satellite, radio or a plain
  network cable: it learns what is normal for your line and tells you what to check first.
- **Comes along with your laptop.** Home, office, a friend's Wi-Fi: every network keeps its own
  route and its own idea of normal. In a hotel it tells you to sign in, instead of calling it an
  outage.
- **Explains lag in a match.** Press <kbd>F8</kbd> when you feel it. Lagsight keeps the 30 seconds
  before and after, and looks for the cause.
- **Sums up what you played.** Afterwards you get one conclusion, such as “5 lag moments, 4 of
  them between the router and the provider gateway”, and every moment behind it.
- **Tells you what to do.** Every fault comes with two or three steps, the most promising one
  first: which cable to change, which program to pause, or what to tell your provider. Lagsight
  itself changes nothing on your PC or router.
- **Remembers.** Scroll back through the timeline and click any moment to see each ping around it.
- **Stays out of the way.** It lives beside the clock and needs about 5 MB of memory while its
  window is closed.
- **Speaks English and Arabic.** It starts in the language of Windows, and you can switch in the
  settings.

| After a match | Over a day |
|---|---|
| ![Five moments of lag in a match, each with its cause](docs/pictures/match.png) | ![A timeline of 24 hours with a row for every place where a fault can be](docs/pictures/timeline.png) |

![A download on the PC fills the line, and Lagsight lists three steps: pause it in steam.exe, limit its speed, and turn on QoS in the router](docs/pictures/advice.png)

![The list of events, where every fault opens to show what was measured and what to try first](docs/pictures/events.png)
<sub>The pictures come from the simulation built into the app, not from anybody's real connection.</sub>

## Install

1. Download `Lagsight_…_x64-setup.exe` from the [latest release](../../releases/latest).
2. Run it. It needs no administrator rights.
3. On the first start, Lagsight finds the devices on your route by itself. Check them, give them
   names if you like, say how the internet gets into your home, and you are done.

**Windows may show a blue “Windows protected your PC” window.** The installer is not signed, because
a certificate costs money every year. To go on, choose *More info*, then *Run anyway*. Every release
is built and tested in public by GitHub Actions. You can check that your download is that very
file with the [GitHub CLI](https://cli.github.com):

```bash
gh attestation verify Lagsight_0.12.0_x64-setup.exe --owner moustafa-04
```

**Updates.** Lagsight tells you when there is a new version, and one click installs it. It downloads
nothing before you click, checks that the file is the published one, and keeps your history. You can
turn this off in the settings. Versions before 0.12.0 can't do this yet: install the new one over
them once.

## Connections

| Connection | What Lagsight does with it |
|---|---|
| Fiber, DSL, TV cable, network cable | Small changes stand out at once, because these lines are steady |
| 4G and 5G, satellite such as Starlink, antenna on the roof | Learns how much the line always wavers, and reports only what goes beyond that |
| Wi-Fi between your PC and the router | Tells trouble with the Wi-Fi from trouble with the line |
| Two routers in a row, or a mesh | Recognizes the second router in most homes and measures it separately |
| A PC with a SIM card, or one that dials in by itself | Measures from the PC straight to the provider |
| VPN | Sees only the way through the VPN, and says so |

You do not have to know your kind of connection. If you choose it, faults get their proper names and
the advice fits, such as the lights to look at on a fiber box. For satellite, mobile and radio
links, Lagsight also allows for the few packets that they lose all the time.

These kinds were tried on simulated lines, not on a real one of each. If a verdict is wrong on
yours, please [tell us](../../issues).

## Games

| Game | Starts by itself | Overlay and <kbd>F8</kbd> | Finds the game server |
|---|:---:|:---:|:---:|
| **Overwatch** | Yes | Yes | With the optional service |
| Valorant, Call of Duty, Counter-Strike 2, Fortnite, Apex Legends, Marvel Rivals, Rainbow Six Siege, PUBG, Battlefield 6, League of Legends, Dota 2, Rocket League, EA Sports FC 26 | Yes | Only if you turn them on | No |

Overwatch is the game that Lagsight was made for and tried with. The others are recognized by the
name of their program, but nobody has tried them with the real games yet. If you do, please
[tell us how it went](../../issues).

**The optional service.** Windows shows only to an administrator which server a game talks to. A
small separate service can find that out and time the game's packets, which reveals stalls that no
ping can see. You install it from the settings, and Windows asks you first. It reads addresses,
sizes and times, never contents. Everything else works without it.

## Fair play and privacy

**It never touches the game.** No injection, no hooks, no reading of the game's memory, no changed
packets, no automation. Lagsight knows a game only by its name in the list of running programs. The
small window is an ordinary Windows window that lets every click through.

**Your measurements stay on your PC.** There is no account and no telemetry. What does go out are
the measurements themselves: pings to the devices on your route, to `1.1.1.1` and `8.8.8.8` and,
during a match, towards the game server, as well as lookups of four well-known names. After the
start, on every new network and when all pings fail, it also opens a test page of Cloudflare and one
of Microsoft, to see whether the web works or a login page stands in the way. Once a day it asks
GitHub for the number of the newest version, unless you turn that off.

> [!IMPORTANT]
> We know of no ban because of Lagsight. But Blizzard's agreement forbids, in general words, any
> unauthorized program that collects information about its games, and other publishers have rules of
> their own. The risk is small, not zero, and somewhat greater with the optional service. The
> decision is yours.

## How it reaches a verdict

A fault in one link affects everything behind it, so *who* is affected gives the place away:

| What answers | Where the fault is |
|---|---|
| Not even the router | Between your PC and the router |
| The router, but nothing behind it | The line to the provider |
| The provider gateway, but not the internet | The provider |
| Everything except the game | The game server or the way to it |
| Everything behind a device, but not the device itself | Nowhere: it just ignores pings |

Behind this simple table is a calculation of probabilities that copes with weak lines, crowded
lines, faults that come and go, and devices that answer when they like.
[How a verdict is reached](docs/DIAGNOSIS.md) explains it in full.

## Good to know

- It sees the network use of this PC only, not that of phones, TVs or other computers at home.
- Without the optional service, an interruption much shorter than a second can fall between two pings.
- While the PC is off or asleep there is “no data”. That is never counted as an outage.
- Raw data is kept for 7 days, and a summary of every minute for a year, in
  `%LOCALAPPDATA%\net.lagsight.desktop`. Uninstalling leaves it there, so delete the folder if you
  want it gone.

## Contributing

Reports of wrong verdicts are the most useful thing you can send: fill in
[this form](../../issues/new?template=wrong-verdict.yml), or open it from the settings. To work on the code,
start with [the guide for developers](docs/DEVELOPMENT.md). It is written in Rust, with Tauri 2 for
the window and Svelte 5 for the page inside it.

## License

[MIT](LICENSE). The parts made by others are listed with their licenses in
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

Lagsight is an independent project. It is not affiliated with or endorsed by Blizzard Entertainment
or any other publisher. The names of games are trademarks of their owners.
