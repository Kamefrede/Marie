# Saves across releases

A player's saves live in `ux0:data/marie/dies-irae/saves` (Vita) and survive a reinstall. They must also survive an update.

## What is frozen at a release

- **The story save**, `saves::Save::to_bytes`: the `MRSV` magic, `saves::VERSION`, then every field in its order. This covers the scene
  command tags (0 to 11) and the bytes of each, `LayerSource`'s tags and the camera's `Curve` bytes.
- **The system file**, `saves::system`: its own `VERSION`, the CRC-32 of every byte after it, and the sections it writes.
  The `picked` section holds each choice option ever picked: its label, its choice's bytes past the label's start and its place in the
  choice. A file without the section loads as no picks, and a build that does not know a section writes it back as read.
  A mark or a pick under a name that is no story label is dropped at the load: builds before 2026-12-24 filed all of them so.
  Each write keeps the file it replaces as `system-previous.msy`, by the same renames a slot's write takes. When `system.msy` is
  damaged or gone, the previous one loads, `log.txt` gets a line, and no box opens. The damaged bytes stay as
  `system-damaged-<n>.msy`. When neither reads, the game starts as new and one box (`engine::UNREAD_SYSTEM`) says so. Slot saves are
  files of their own and are not touched.
- **The slot file**, `saves::slot`: its name, then `MRSH`, `HEAD_VERSION`, the CRC-32 of every byte after it, the save's rank, its
  time, the head and the story save. The rank counts the saves of its kind: the `new` badge and Quick Load go by it, never by a
  clock, which goes back when summer time ends or a battery runs empty. The time is the player's local clock, in seconds since
  1970, for the screens' dates. Neither is the file's own, so saves copied back from a backup keep both. A file cut
  short or changed anywhere shows as unreadable. A load of one says so in a box (`engine::UNREAD_SAVE`, `engine::UNREAD_QUICK`)
  and the game stays where it was. Quick Load never takes an older save in its place.
- **What the bytes mean**: script memory and `ip`/`sp`/`fp` index the released scenario. An update that changes the compiled scenario
  the VM runs strands every save as surely as a layout change does.

A save holds a hash of its script's layout (`script_id` in `crates/engine/src/save.rs`), and a load refuses another script's. The
script is the spliced one (`install::script`), so a change to `format::splice` is a change of the scenario too.

Nothing is frozen yet. Until the release, a change bumps `VERSION` and re-records the stored file.

## The rule after the release

1. A change to what a save writes bumps `saves::VERSION`.
2. The released version's stored file (`crates/saves/tests/layout.bin`, kept as `layout-v<N>.bin`) never changes.
3. The bump ships a loader that reads version N into today's `Save`, and a test that loads `layout-v<N>.bin` with it.
4. A save is never written back in an old version: the next save writes the new one.

## The test that catches a missed bump

`crates/saves/tests/layout.rs` writes a made-up save that uses every field and every scene command, and compares the bytes with
`tests/layout.bin`. Changed bytes under the same `VERSION` fail the test. A new `VERSION` fails it too, until the file is re-recorded:

```
MARIE_RECORD_SAVE=1 cargo test -p saves --test layout
```

## The 18+ switch

- The switch is the script global `g_all_ages`: 0, the default, shows the 18+ scenes. The system file keeps it, and a slot's load leaves it.
- A slot saved inside one version plays that version to its way out. A turned switch counts from the next cut.
- Read marks: in a label that holds 18+ pages, the plain name marks those alone. `<label>#shared` marks the pages both ways show, `<label>#all-ages` the version played instead. An older file's plain mark still counts for shared pages.
- With the switch off, a slot whose label holds 18+ pages shows black for its thumbnail. The file is not changed. Pages both ways show in such a label are covered too.
