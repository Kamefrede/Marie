# open-shacccg output

`quad_v.gxp` and `quad_f.gxp` are `../quad_v.cg` and `../quad_f.cg` compiled on the host by
[open-shacccg](https://github.com/frangarcj/open-shacccg) (MIT). No Sony code was used to produce them.

`tools/build-shaders.sh` builds open-shacccg and its Khronos dependencies at pinned commits and rewrites these
files. Run it when a `.cg` source changes. `tools/build-shaders.sh --check` rebuilds them elsewhere and compares.
