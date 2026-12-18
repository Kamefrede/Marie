# open-shacccg output

`quad_v.gxp` and `quad_f.gxp` are `../quad_v.cg` and `../quad_f.cg` compiled on the host by
[open-shacccg](https://github.com/frangarcj/open-shacccg) (MIT) at `26da8eb`, built with glslang, SPIRV-Tools
and SPIRV-Cross (Khronos HEAD of 2026-12-17) and `-include array` for GCC 15:

    openshacccg_compile --stage vertex ../quad_v.cg quad_v.gxp
    openshacccg_compile --stage fragment ../quad_f.cg quad_f.gxp

No Sony code was used to produce them. Rebuild them when either source changes.
