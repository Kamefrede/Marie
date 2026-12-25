# Marie: Dies irae on the PS Vita

Marie plays Dies irae ~Amantes amentes~ on a PS Vita from your own copy of the game. It ships no game files: a converter on your
PC makes what the Vita needs.

This is a beta. The whole story plays. [Report](https://github.com/Kamefrede/Marie/issues) any fault you find.
Your saves keep working in later versions.

## Requirements

- [Dies irae ~Amantes amentes~](https://store.steampowered.com/app/644540/) on Steam, installed on a PC. The part before the
  routes split is free. The heroines' routes are DLC: buy them to support the people who made the game.
- The English 18+ patch, from
  [this Kickstarter update](https://www.kickstarter.com/projects/1986219362/dies-irae-english-localization-project-commences/posts/2074640).
- A PS Vita that runs homebrew (apps from outside Sony's store), on firmware 3.60 to 3.74, with the file manager
  [VitaShell](https://github.com/TheOfficialFloW/VitaShell). [vita.hacks.guide](https://vita.hacks.guide) shows how to set one up.
- A memory card of 8 GB or more with 4.8 GB free.
- A PC with 64-bit Windows or Linux, and a USB cable or Wi-Fi (FTP) to copy files. There is no Mac version.
  Converting to a folder on the PC needs 4.8 GB free there too.
- The converter, from the [releases](https://github.com/Kamefrede/Marie/releases).

## Steps

1. Install the game from Steam. Unpack the 18+ patch into the game's folder, so that `data4.dat` lies beside `data1.dat`.
2. Double-click `marie-converter` (`marie-converter.exe` on Windows). It looks for the game in Steam and asks when it cannot find
   it. Converting takes 15 to 30 minutes on a fast PC. You can stop it at any time: the next start goes on from there.
   - With the Vita connected by USB (press Select in VitaShell), it offers to write straight to the memory card. Then skip step 3.
   - Otherwise it asks for a folder on the PC.
3. Copy the `data` folder and `Dies irae.vpk`, the app, to the top of the memory card (`ux0:`) by VitaShell's USB or FTP. This takes 4 to 16
   minutes. `ux0:data/marie/dies-irae/` then holds `game.dat`, `packs.dat` and `manifest.sha256`.
4. In VitaShell, open `ux0:` and press X on `Dies irae.vpk` to install it. You can delete that file afterwards.
5. Start Dies irae from the home screen.

On Linux the converter needs a desktop and the program zenity to ask for folders. `marie-converter --help` lists the options that
run it without windows.

If Marie says at start that a file is missing or cut short, copy the `data` folder again. If that does not help, run the converter
first: it writes only what is missing or cut short.

## Controls

| Button | While reading | In menus |
|---|---|---|
| Cross | next page, or pick the marked choice | confirm |
| Circle | stop skip or auto, otherwise hide the text | back |
| Square | hide or show the text | |
| Triangle | menu: save, load, settings, title | |
| L | the pages you have read | page back |
| R | tap: skip on or off. Hold: skip while held. Also ends a movie you have seen before | page forward |
| Start | auto mode: pages turn by themselves | |
| Select | hear the voice line again | |
| Up / Down | the pages you have read / next page. At a choice: move the mark | move |
| Left / Right | menu / skip | move |

On a Vita that confirms with Circle, Cross and Circle change places.

By touch, while reading: tap for the next page. Flick left for auto, right for skip, up for the pages you have read, down for the
menu. Hold one finger still for a second for auto. Touch with three fingers to hide the text.

Skip passes only text you have read, unless you change that in the settings. The Other Story button, the pictures under Extra and
the routes on New Game stay locked until you reach them in the story.

The settings have an "18+ scenes" switch, under Game Setting. No plays the all-ages version of each scene, or skips it.
Display Aspect Ratio shows the story in 4:3, with black bars, or in 16:9, cut to fill the screen.

## Saves

Saves are in `ux0:data/marie/dies-irae/saves`. Copy that folder to back them up. Reinstalling the VPK keeps them.

## Reporting a problem

Marie writes errors to `ux0:data/marie/dies-irae/log.txt`. Send that file, if there is one, and say what you were
doing just before. Please post no screenshots of the story: other readers may not have reached it yet.

## Licence

Marie is free software under the GNU General Public License, version 3 ([LICENSE](LICENSE)). The VPK's `NOTICES` file has the
licences of everything it includes. Dies irae belongs to light, and Marie includes none of its files.

The converter carries [FFmpeg](https://ffmpeg.org) with x264, under the GNU General Public License, version 2 or later. Its exact
source comes with each release. `marie-converter --licences` shows every licence.

To build or change Marie, read [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/](docs/engine.md).
