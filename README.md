# Marie: Dies irae on the PS Vita

Marie plays Dies irae ~Amantes amentes~ on a PS Vita, from your own copy of the game. It ships no game files: you convert yours
on a PC and copy them to the Vita.

## What you need

- **The game on Steam:** Dies irae ~Amantes amentes~, installed on a PC.
- **The free English 18+ patch.** It adds the file `data4.dat`, which the Steam version does not have.
- **A PS Vita with HENkaku** (or another homebrew enabler) and VitaShell.
- **A memory card of 8 GB or more**, with **4.6 GB free**. A 4 GB card is too small.
- **A PC** to run the converter, and a USB cable or FTP to copy files to the Vita.

## Steps

1. Install the game from Steam. Apply the English 18+ patch to the game's folder.
2. Double-click `marie-converter` (`marie-converter.exe` on Windows). It finds the game in Steam by itself, and asks when it
   cannot. It shows how far it is and the time left.
   - With the Vita connected through VitaShell's USB, it offers to write straight to the memory card. Step 3 is then done.
   - Otherwise it asks for a folder on the PC. You can stop it at any time: the next start goes on from there.
3. Copy the folder `data` and the file `Dies irae.vpk` it wrote to the top of the memory card (`ux0:`), with VitaShell's USB or
   FTP connection. The game is then in `ux0:data/marie/dies-irae/`. The copy takes from 4 to 16 minutes.
4. On the Vita, open `ux0:` in VitaShell and press X on `Dies irae.vpk` to install it. You can delete that file afterwards.
5. Start Dies irae from the home screen. Its pictures there are made from your own game files.

On Linux the converter needs a desktop and the program zenity to ask for folders. `marie-converter --help` lists the options
that run it without windows.

When a file is missing or cut short, Marie says so at start and asks you to run the converter again. That run writes only
what is missing or cut short. Then copy the folder `data` again.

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
