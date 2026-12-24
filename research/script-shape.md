# The real script's shape

Counts over `data4`'s `exec.dat`, from label `r_0_1_pro` to the code's end, by a linear disassembly. `crates/test-script` builds the
engine's tests in this shape.

- `main@adv` calls the function `maliescenario`. The story's labels stand inside it, and the title starts it afresh.
- A page is one message: 36,526 `_ms_message`, 57,233 `_ms_out`, 20,665 `_ms_pause`, 36,528 `_ms_page`, 36,528 `_ms_clear`. Each is a
  script function with its own label, so a page waits inside a function the story calls.
- Two `_ms_page` hold no message (`ka_10_10_z` opens on one). Eight story films play before their page's `_ms_clear`.
- 1,643 `MALIE_WAIT` and 109 `MALIE_MOVIE` are functions too. Tags are native calls from the story (26,495).
- Sent by the story itself: 27,334 voices (142), 20 choices (115, 51 options 116, 117).
- After a choice the pick goes to a variable, and each test of it stands between `$L` labels. 238 of the 816 labels are `$L`. 83 story
  labels hold some, and 227 pages have one as their nearest label.
- 42 offsets carry more than one label. 8 jumps go back to an earlier label.
- 493 story labels say their name through `MALIE_LABLE`. A scene ends by `MALIE_END` (72) or `MALIE_SCENE_END` (14).
