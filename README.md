# Marie: Dies irae on the PS Vita

Marie plays Dies irae ~Amantes amentes~ on a PS Vita, from your own copy of the game. It ships no game files: you convert yours
on a PC and copy them to the Vita.

This is a beta: the whole story plays, and a few rough edges may be left. [Tell us](https://github.com/Kamefrede/Marie/issues) about
any you find. Your saves keep working in later versions.

## What you need

- **The game on Steam:** [Dies irae ~Amantes amentes~](https://store.steampowered.com/app/644540/), installed on a PC. Its common
  part is free. The heroines' routes are sold there as DLC: buy them to support the people who made the game.
- **The English 18+ patch.** It adds the file `data4.dat`, which the Steam version does not have. Its makers posted it in
  [this Kickstarter update](https://www.kickstarter.com/projects/1986219362/dies-irae-english-localization-project-commences/posts/2074640).
- **A PS Vita that runs homebrew**, on firmware 3.60 to 3.74, with [VitaShell](https://github.com/TheOfficialFloW/VitaShell).
  [vita.hacks.guide](https://vita.hacks.guide) shows how to set one up.
- **A memory card of 8 GB or more**, with **4.8 GB free**. A 4 GB card is too small.
- **A PC with 64-bit Windows or Linux** for the converter, and a USB cable or FTP to copy files to the Vita. Converting to a
  folder on the PC needs 4.8 GB free there too. There is no Mac version.
- **The converter**, from this project's [releases](https://github.com/Kamefrede/Marie/releases).

## Steps

1. Install the game from Steam. Unpack the 18+ patch into the game's folder, so that `data4.dat` lies beside `data1.dat`.
2. Double-click `marie-converter` (`marie-converter.exe` on Windows). It finds the game in Steam by itself, and asks when it
   cannot. It shows how far it is and the time left: about a quarter of an hour on a fast PC, longer on an older one.
   - With the Vita connected through VitaShell's USB, it offers to write straight to the memory card. Step 3 is then done.
   - Otherwise it asks for a folder on the PC. You can stop it at any time: the next start goes on from there.
3. Copy the folder `data` and the file `Dies irae.vpk` it wrote to the top of the memory card (`ux0:`), with VitaShell's USB or
   FTP connection. The game is then three files in `ux0:data/marie/dies-irae/`:
   `game.dat`, `packs.dat` and `manifest.sha256`. The copy takes from 4 to 16 minutes.
4. On the Vita, open `ux0:` in VitaShell and press X on `Dies irae.vpk` to install it. You can delete that file afterwards.
5. Start Dies irae from the home screen. Its pictures there are made from your own game files.

On Linux the converter needs a desktop and the program zenity to ask for folders. `marie-converter --help` lists the options
that run it without windows.

When one of the three files is missing or its copy did not finish, Marie says so at start. Copy the folder `data` again. When
that does not help, run the converter again first: it writes only what is missing or cut short.

## Controls

| Button | While reading | In menus |
|---|---|---|
| Cross | next page, or pick the marked choice | confirm |
| Circle | stop skip or auto, otherwise hide the text | back |
| Square | hide the text, and show it again | |
| Triangle | menu: save, load, settings, title | |
| L | the pages you have read | page back |
| R | tap: skip on or off. Hold: skip while held. Also ends a movie you have seen before | page forward |
| Start | auto mode: pages turn by themselves | |
| Select | hear the voice line again | |
| Up / Down | read pages / next page. At a choice: move the mark | move |
| Left / Right | menu / skip | move |

On a Vita that confirms with Circle, Cross and Circle change places.

A small red triangle dips onto a bar after the last letter when the game waits for your press. `Auto mode` at the top left and
`Skip mode` at the top right show while those run.

By touch, while reading: tap for the next page, flick left for auto, right for skip, up for the pages you have read, down for
the menu. Holding a finger still for a second also starts auto. Touch with three fingers to hide the text.

The Game Setting tab of the settings has an "18+ scenes" switch: No plays the all-ages version of each scene, or passes it.
Display Aspect Ratio in the settings shows the story in 4:3, whole between two black bars, or in 16:9, which fills the screen.

Skip passes only text you have read, unless you choose otherwise in the settings. The story you have not reached stays locked
until you get there: the Other Story button, the pictures under Extra, and the list of routes on New Game.

## Your saves

Saves live in `ux0:data/marie/dies-irae/saves`. Reinstalling the VPK keeps them. To back them up, copy that folder.

## When something breaks

Marie writes what went wrong to `ux0:data/marie/dies-irae/log.txt`. Send that file with your report, and say what you were
doing just before. A run that ends cleanly writes nothing there.

Please do not post screenshots of the story in reports: other readers may not have reached it yet.

## Licence

Marie is free software under the GNU General Public License, version 3 ([LICENSE](LICENSE)). The VPK carries a `NOTICES` file
with the licences of everything it includes. Dies irae belongs to light; Marie includes none of its files.

The converter carries its own copy of [FFmpeg](https://ffmpeg.org) with x264, both under the GNU General Public License,
version 2 or later. `marie-converter --licences` shows every licence. The exact source of that FFmpeg comes with each release.
