# Sanctum Helper: patch notes

Each `## x.y.z` section is that version's patch notes: aLogs shows them (General Settings › Plug-ins › Patch notes), and
the build puts them on the GitHub release. Write for players: what is different for them, not how it was done. Newest
first; group under **New**, **Improved** and **Fixed**. The build fails when plugin.json's version has no section.

## 1.0.33

### Fixed
- **No Sanctum map during Pathfinder Challenges:** a challenge has the same stopwatch on the screen as an Egg Heist, and until you had played an Egg Heist since starting the game, Sanctum Helper took it for one: it guessed a layout, showed its notices and put its map up. It now goes by the level the game loads, as the game's own log says it, and outside an Egg Heist it doesn't look for one at all.
- **Without the game's log:** with **Read the game's log** off, or when there is no log to read, the stopwatch alone no longer counts either: the game's minimap has to be on the screen too, and no "Victory Conditions".

## 1.0.32

### New
- **Tide Pearl Altars on the map:** the maps of the Crystal Cavern, Sanctums 71 to 80, now show where the Tide Pearl Altars stand, 7 to 12 in each. The game's files give every altar's place but don't say whether all of them are there in every run.

### Improved
- **Works with Pickup Feed on Windows 10:** if you put the on-screen map over the lower left of the screen, where the game lists what you picked up, Pickup Feed can still read it there. While both are in that place, the on-screen map isn't in screenshots and recordings.

### Fixed
- **Left out of recordings on Windows 10:** with **Overlays show in recordings and screenshots** off, the on-screen map and Sanctum Helper's own notices were still in them on Windows 10. Now they stay out. Only while you position the map is it still in them.
- **The wheel while you position the map:** with a finely stepped mouse wheel or a touchpad the on-screen map jumped in size. Now it changes one step for each notch.

## 1.0.31

### New
- **Pull the on-screen map larger or smaller by its corners:** while you position the on-screen map (**Drag to position…** under On-screen map), it now has a frame with a mark at each corner. Hold a corner and pull, as with any window: the corner across from it stays where it is, and the map keeps its shape. The compass strip gets wider or narrower. Dragging the map to move it and the mouse wheel work as before.

### Improved
- **Smoother while you position it:** at 4K the on-screen map keeps up with the mouse better. While you move or resize it, it is drawn up to twice as often as before, and the compass strip, which came after the mouse in jumps, about ten times as often.

### Fixed
- **The compass strip had no strip:** during a run, its dark band with the marks and the letters for north, east and so on was missing or cut short, depending on where on the screen it was; only the icons and their distances showed. All of it is there now.
- **The see-through map was cut off:** it ended in a straight line on the right and at the bottom. It now fades out to the sides and goes all the way down to the bottom of the screen.
- **A wide compass strip stays on the screen:** moved up next to the game's minimap, one nearly as wide as the screen hung out over the right edge. It now goes under the minimap.
- **Options changed while you position the map:** changing an option in aLogs, such as Zoom or Opacity, before you pressed Done could put the on-screen map back where it was before you moved it. It now stays where you put it, and shows the change right away.

## 1.0.30

### Fixed
- **Ultrawide screens (21:9):** at 2560 x 1080 and 3440 x 1440, Sanctum Helper looked for the game's minimap, run timer and map title in the wrong place, so it didn't see that you were in a run: the on-screen map didn't come up, and the layout didn't line up with the open map. It now finds them at the left edge of the screen, where the game shows them. The on-screen map also starts next to your party there, unless you have placed it yourself.

## 1.0.29

### Fixed
- **Taken for a virus by an antivirus:** on at least one PC, the antivirus removed 1.0.28 a few minutes after it was installed and blocked installing it again. It was a false alarm: the file was the one made from our public code. Sanctum Helper's program file said nothing about what it is, which makes such a mistake more likely; it now carries its name, its maker and its version, and every new version is checked with Windows' own antivirus before it goes out. If your antivirus still stops it, use Send logs in aLogs and tell us which antivirus it is and what it says it found.

## 1.0.28

### Improved
- **Lighter with names on the map:** each name on a map (key doors, possible portals, nests, the challenge and boss rooms, the doors, the island's places, the distances on the radar and the compass strip, and the rest) used to be written out letter by letter every time the map was drawn. It is now written once and kept as a small picture. With the full map lined up over the game's, a drawing takes about a fifth less processor time at 4K and more than a third less at 1080p; on the island, two thirds less and more. The radar takes a quarter to two fifths less, the compass strip two fifths to more than half, the round map up to a seventh. Nothing looks different: a name sits at most half a pixel from where it was.

## 1.0.27

### New
- **Where a Lucky Pouchwisp can appear:** the game's update of 24 December added the Lucky Pouchwisp, the Aniimo whose blessing makes chests give more. The game puts it only in the Crystal Cavern, Sanctums 71 to 80, and their maps now show every spot it can turn up at: its face in a dashed rose ring, 2 to 5 spots in each Sanctum. Like a possible key room portal, a spot is only possible: the game decides anew for every run which rooms get one. Some of the spots are for Chaos only and are left out on a Nightmare run. One spot in each of Sanctums 71, 74 and 75 is under water and drawn in blue.

## 1.0.26

### Improved
- **Up to date with the game's update of 24 December:** the maps that come with Sanctum Helper (used until yours are built from your game) are the game's new ones. In Sanctums 31, 33, 38, 61 and 62 the boss room is now Alpha Snowfield Bouldus's: its Legendary Sarcophagus and the three chests around it are at their new spots, and the short rooms at its doors have their chests. The five map pictures the update redrew (Sanctums 71, 72, 75, 77 and 78) are the new ones too, and so are the game's own words for the difficulties and the mode in Russian, Japanese, Thai and Vietnamese, by which the Party screen is read.
- **New maps sooner after a game update:** when the game brings itself up to date after Sanctum Helper has started, as it does on the day of an update, Sanctum Helper now builds its maps from your game again in the same session. Before, it could stay on the maps that came with it until the next time the game was started.

### Fixed
- **The Crystal Cavern's chests were missing from the map:** in Sanctums 71 to 80, Helmut Caches, Crystal-Crusted Coffins, Treasure Globes and Gleamstones were not shown: 55 to 89 chests in each. They are now on the map with the chests whose loot they hold: Treasure Globes and Gleamstones with the Legendary sarcophagi, Crystal-Crusted Coffins with the Luxurious chests, Helmut Caches with the Exquisite chests.

## 1.0.25

### Improved
- **Your place on the island holds over shallow water:** in the straits and shallows between the islands, where the map shows little more than water and a shore line, your arrow kept going unsure for a moment and sure again. It now stays sure for as long as the map still tells where you are. Far out on open water, where one spot looks like the next, it still fades until land is in view again: there is nothing to tell your place by there.
- **Steadier when you stop or turn on the island:** standing still or turning near paths, stairs and shore lines, the map could take a spot a step away for yours for a moment, doubt it, and fade your arrow. It now finds your exact spot there too.

### Fixed
- **A spot a few steps off is no longer taken for yours on the island:** while the maps that came with Sanctum Helper are in use (until yours are built), finding you again could now and then settle on a spot about 3 m from where you stood, where the map looks the same. Every spot around is now checked for one that fits as well before yours is shown.

## 1.0.24

### New
- **Maps from your own game:** Sanctum Helper now reads every Lost Sanctum and the island from the game installed on your PC and keeps them there, in all their colours (about 170 MB). They are always the maps your game has now, and nothing is downloaded. It does this by itself, in the background, once you have played Egg Heist with it and after each game update, between runs. The maps that come with Sanctum Helper are used until yours are built.

### Improved
- **The island's map is ready when you arrive:** it used to take a few seconds of work at the start of each run, and again each time you left a Sanctum, before you were found on the island. It now takes a fraction of a second and is done while the island loads.
- **A Sanctum's map is read about eight times faster** when its layout becomes known.

## 1.0.23

### Improved
- **Lighter while the map moves:** putting the map on screen takes less than half the processor time it did.

## 1.0.22

### Improved
- **Much lighter on your PC:** finding you again after the map loses you, working out the layout and following you all take a fraction of the processor time. The round and see-through maps are no longer drawn again while you stand still. The places and maps shown are the same.

## 1.0.21

### Improved
- **The map comes up sooner when you enter a Sanctum:** the game's own files now narrow down which Sanctum it is while you're still loading in.
- **Lighter drawing:** drawing the maps takes about a seventh of the processor time.

### Fixed
- **Your arrow is faded when your position isn't certain,** instead of looking sure in the wrong place.

## 1.0.20

### New
- **Sanctums added by a game update get a map right away:** when Sanctum Helper has no map for a Sanctum, it builds one from the game installed on your PC.

### Fixed
- **On the island, a guessed position is no longer shown as a certain one.**

## 1.0.19

### Improved
- **Your position is only shown when the minimap really confirms it.** Rooms that look alike no longer put you in the wrong one.
- **You're found in more places:** when a panel or icons cover part of the minimap, and after going through key room portals.

## 1.0.18

### Improved
- **A more accurate position:** you're now found by the map's own colours, so the dot is off far less often, in Sanctums and on the island.
- **The right layout is found faster,** usually within about 2 seconds instead of 6.

## 1.0.17

### Fixed
- **The next match is followed again:** after leaving a match, going back to the lobby could leave the next one without a map.
- **The dot on the island keeps up near the doors** instead of jumping to a similar-looking place.

## 1.0.16

### Fixed
- **Season 2 Sanctums:** the dark blue sea around the rooms and the view cone on the minimap no longer throw off your position.

## 1.0.15

### Improved
- **More detail in the log** when your position can't be confirmed, so problem reports are easier to solve. Nothing changes on the map.

## 1.0.14

### Fixed
- **The dot follows you into twin key rooms:** in Sanctums with two identical key rooms, it could stay still or show you in the wrong one.

## 1.0.13

### New
- **The map in your browser:** open the whole Sanctum map with you on it at http://localhost:47615/, for example on a second monitor. You can zoom, drag, fit it to the window, or have it follow you. With the network switch on, another device on your network can open it too.

## 1.0.12

### Fixed
- **Key rooms and boss rooms are marked from the game's own data:** Sanctum 74's missing key room and boss room, and 21 more rooms.

## 1.0.11

### Fixed
- **The map keeps up in Sanctum rooms that look like the island.** It could fall several seconds behind there.

## 1.0.10

### New
- **A tip for instant Sanctum maps:** the party screen now tells you when the game's Baked Global Illumination setting is off. With it on, Sanctum Helper knows the Sanctum as soon as you enter.

### Fixed
- **Sanctum 74 is recognised correctly.**

## 1.0.9

### New
- **Maps for Season 2's Sanctums 73 to 80.**

### Fixed
- **The map no longer freezes:** version 1.0.8 could stop working in the middle of a run and leave the map on screen.
- **The island map stays up on the island** after you leave a Sanctum.
- **Every map hides as soon as you switch to another window.**

## 1.0.8

### Fixed
- **The island map no longer shows up inside a Sanctum** when the minimap only looks a little like the island.

## 1.0.7

### Fixed
- **The map no longer keeps swapping to the island in a Sanctum** whose minimap looks like the island.
- **A wrong layout is no longer picked from a single lucky match.**

## 1.0.6

### Fixed
- **Switching to another window and back no longer brings up the island map in a Sanctum.**
- **If the island map does come up by mistake, it's corrected** within a few seconds instead of staying for the whole run.

## 1.0.5

### Fixed
- **Losing your position in a Sanctum no longer switches to the island map.**
- **The change between island and Sanctum** no longer gets held up by a few wrong readings.

## 1.0.4

### Fixed
- **The map no longer flashes between the island and the Sanctum** on PCs where only the minimap can tell which one you're in.

## 1.0.3

### Fixed
- **Egg Heist runs are found on every PC again:** on some PCs the game no longer records which area you're in, so Sanctum Helper now goes by the screen there.

## 1.0.2

### Fixed
- **Egg Heist runs are found again** after the game's update of 10 December.

## 1.0.1

The first update sent through aLogs' plug-in updates. Nothing else changed.

## 1.0.0

Sanctum Helper is now a plug-in with its own versions, so it can be updated without updating aLogs.
