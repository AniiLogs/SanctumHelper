# Sanctum Helper

> **An aLogs plug-in, developed here.** Sanctum Helper runs inside [aLogs](https://github.com/AniiLogs/aLogs) as one of
> its default plug-ins: every aLogs install comes with it, installed and on. Its code is here (`crates/alogs-sanctum`,
> Rust); the aLogs crates it shares (the picture library, the shared capture, the game's data) come from aLogs as git
> dependencies, pinned to one aLogs commit in `crates/alogs-sanctum/Cargo.toml`. Move that pin to pick up their changes.
> The Lost Sanctum layouts and map art are in `app/SanctumHelper/Assets`, and the tools that make them from the game's
> files in `tools/`.
>
> Build it: `cargo build --release -p alogs-sanctum` (Windows; makes `target/release/SanctumHelper.exe`).
>
> **Releases reach players through aLogs** (the standard for aLogs plug-ins: aLogs' `docs/plugin-makers.md`). Raise
> `version` in `crates/alogs-sanctum/plugin.json`, add its patch notes to `CHANGELOG.md` and merge: the workflow (`.github/workflows/build.yml`) publishes
> release `v<version>` with `sanctum-<version>.zip` (the exe, `Assets` and `plugin.json`). Nothing is signed here and
> nobody approves each version: aLogs' signed approved list names this repository, so every release published here
> reaches players. aLogs shows "Update available" under Sanctum Helper, usually within 15 minutes, and installs it with
> one click (by itself, between runs, for players who ticked Auto update). The next aLogs build carries the newest
> approved release.

An Egg Heist companion for **Aniimo**. It shows the whole Lost Sanctum layout, including rooms
still under fog, every egg-nest spot, the key rooms and their doors, the Limited-Time Challenge
room and loot, and tracks where you are. It does the same out on the Egg Heist island, with
its entrances and every Egg Boat landing.

> Unofficial fan tool, not affiliated with or endorsed by Pawprint Studio. Map art, icons and
> game terms come from the game's own files and belong to their owners.

## Install

1. Download `SanctumHelper-Setup-<version>.exe` from the
   [latest release](../../releases/latest) and run it (no admin rights needed).
   Windows may show "Windows protected your PC" because the file isn't code-signed:
   click **More info → Run anyway**.
2. Sanctum Helper sits in the system tray (bottom-right, by the clock).
3. Play Aniimo in **Borderless** or **Windowed** mode with HDR off.

To uninstall, use Windows **Settings → Apps → Installed apps → Sanctum Helper**.

## Use

- **Difficulty:** open the Egg Heist party screen once. The difficulty is read from it
  automatically (or set it by hand).
- **Layout:** known as you go in, or a moment after. While the Sanctum loads, the game's own log says which of its
  level files it loads for it (read only), which leaves one to six Sanctums of your difficulty; your minimap's colours
  choose among those, usually within a quarter of a second of the minimap showing (longer while the rooms around you
  are the same in two of them). The map comes up at the door you came in by as soon as the Sanctum is known. With the
  game's Baked Global Illumination on, the log names the Sanctum itself; with the full map open, its door icons do.
- **Full-map overlay:** with the map open (M), hold **Left Ctrl** (or a mouse side button, or a
  controller button) to line the whole layout up on the game's map.
- **Maps from your own game:** Sanctum Helper reads every Lost Sanctum and the island from the game installed on your
  PC (its tables and its map pictures, in all their colours) and keeps them in its own folder
  (`%LOCALAPPDATA%\SanctumHelper\game-maps`, about 170 MB). It does this by itself, behind everything else on the PC,
  once you have played Egg Heist with it and after each game update (between runs, never during one), and uses them
  from then on: the maps as your game has them now, whatever came with Sanctum Helper. **Build maps** on its page in aLogs (General) does it at once, on all but one of
  your processors, and is **Rebuild maps** once they are built. Read only; nothing is downloaded and nothing leaves
  your PC. Until yours are built, and whenever the game's files can't be read, the maps that come with Sanctum Helper
  are used.
- **New Sanctums:** when the game adds a Sanctum before Sanctum Helper has its map, the map is built from your own
  game files as Sanctum Helper starts.
- **Where you are:** read from the minimap by the map's own colours. A place is shown only while what the minimap
  shows pins it down; half way along a bare corridor or out on open water, where the picture fits as well a few steps
  on, your arrow turns faint after a moment and the on-screen map goes after a few seconds, instead of guessing.
- **On-screen map:** with the map closed, a live map follows you. Choose a corner map, a round
  minimap, a radar, a compass strip or a see-through (Diablo-style) view. While you position it
  (**Drag to position…** on its page in aLogs), drag it anywhere, and pull one of its corners to make
  it larger or smaller. Hold the key with the map closed for a big zoom map.
- **Island:** outside the Sanctum the map switches to the island, with Sanctum entrances and
  the possible Egg Boat spots.
- **Notifications** in the top-right corner when the difficulty or the Sanctum is found.
- **Live map in a browser:** open `http://localhost:47615/` on the same PC (another monitor) to see
  the whole map with you on it, with zoom, pan, fit and follow. With **Other devices on my network**
  on (aLogs' Sanctum Helper page), a phone or tablet on the same network can open it too, with the
  private code in its address. It draws nothing while no page is open.

Everything is in the tray icon's **Settings** window, including a browser for every Lost
Sanctum layout.

## Languages

The app speaks all 13 languages the game ships: English, 简体中文, 繁體中文, 한국어, 日本語,
Tiếng Việt, Русский, Deutsch, Français, Español, Português, Bahasa Indonesia and ไทย. By default
it follows the game's own language setting, and it can be set separately from the game. Game
terms use the game's official wording. Reading the party screen in other languages needs that
language's text recognition installed in Windows (Settings → Time & language → Language).

## Fair play

- It only **looks at screen pixels**, the same way a screenshot or streaming tool does. It
  never reads or writes the game's memory, never injects anything and never changes the
  game's files (it reads its maps from them, and nothing else).
- It can read the game's own text log (`Player.log`) to know at once when you step out to the
  island or back into the Sanctum. That's read-only and can be turned off.
- The overlay is click-through and never takes focus from the game.
- **For a problem report:** it keeps its own log (`log.txt`, and the one before as `log.txt.1`). With aLogs'
  Diagnostic mode for plug-ins on (off unless you turn it on), or its own "Save screenshots when matching fails", it
  also keeps pictures of the game's minimap: in `report\` the last ten from moments worth checking (no place found
  for a while, a layout taken or dropped, no layout found, a place that jumped). Only the minimap, which shows no
  name. They stay on your PC until you choose Send logs in aLogs, and go when you turn the switches off.

## Building

Requirements: Windows 10/11, .NET 9 SDK, and for the data tools Python 3 with `UnityPy` and
`Pillow`.

```
tools/build_data.py        # map art, layouts and markers from the game install
tools/extract_icons.py     # the game's map icons
tools/extract_text.py      # game terms in every language
tools/lang/build_lang.py   # app translations (checks every string is covered)
build.ps1                  # app + installer -> dist/SanctumHelper-Setup-<version>.exe
```

Developer checks: `SanctumHelper.exe --analyze <out> <screenshots...>` renders the overlay on
saved screenshots; `--settings-shot <out> <lang>` renders the settings window.

## License

The code is under the [MIT License](LICENSE). The game's art, icons and text in `Assets` are
not covered by it and belong to their owners.
