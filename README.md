# Marie: Dies irae on the PS Vita

Marie plays Dies irae ~Amantes amentes~ on a PS Vita, from your own copy of the game. It ships no game files: you convert yours
on a PC and copy them to the Vita.

## What you need

- **The game on Steam:** Dies irae ~Amantes amentes~, installed on a PC.
- **The free English 18+ patch.** It adds the file `data4.dat`, which the Steam version does not have.
- **A PS Vita with HENkaku** (or another homebrew enabler) and VitaShell.
- **A memory card of 8 GB or more**, with **4.3 GB free**. A 4 GB card is too small.
- **A PC** to run the converter, and a USB cable or FTP to copy files to the Vita.

## Steps

1. Install the game from Steam. Apply the English 18+ patch to the game's folder.
2. Convert the game files on the PC.

   > **Not ready yet.** The converter is not built for players yet. This step will name the program, how to start it, and how
   > long it takes.

3. The converter writes one folder. Copy everything inside it to `ux0:data/marie/` on the Vita, with VitaShell's USB or FTP
   connection. The copy takes from 4 to 15 minutes.
4. Copy `MARIE0001.vpk` to the Vita. In VitaShell, open it and press X to install.
5. Start Marie from the home screen.

When a file is missing or cut short, Marie says so at start and asks you to run the converter again. A second run only writes
what is missing.

## Your saves

Saves live in `ux0:data/marie/saves`. Reinstalling the VPK keeps them. To back them up, copy that folder.

## When something breaks

Marie writes what went wrong to `ux0:data/marie/log.txt`. Send that file with your report, and say what you were doing just
before. A run that ends cleanly writes nothing there.

Please do not post screenshots of the story in reports: other readers may not have reached it yet.

## Licence

Marie is free software under the GNU General Public License, version 3 ([LICENSE](LICENSE)). The VPK carries a `NOTICES` file
with the licences of everything it includes. Dies irae belongs to light; Marie includes none of its files.
