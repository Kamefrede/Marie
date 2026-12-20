#!/usr/bin/env bash
# Rebuilds the shipped GXP files from their Cg sources with open-shacccg (MIT), built here from pinned sources.
# No Sony code takes part. The first run clones and builds the compiler into build/open-shacccg (a few minutes);
# later runs reuse it.
#
#   tools/build-shaders.sh            recompile every shaders/open-shacccg/NAME.gxp from crates/vita-app/shaders/NAME.cg
#   tools/build-shaders.sh --check    compile into build/shaders and compare with the committed GXP; exit 1 on a difference
#
# Only the shaders open-shacccg ships, the ones with a GXP in shaders/open-shacccg/. The draw-list shaders beside them
# use what open-shacccg 26da8eb refuses (several varyings, arithmetic on a sampled texel); tools/build-shaders-vita3k.sh
# compiles those into shaders/shacccg/.
# A shader's stage comes from its name: *_v.cg is a vertex shader, *_f.cg a fragment shader.
set -euo pipefail
cd "$(dirname "$0")/.."

open_shacccg=26da8ebc44717147d002c60d4a80cd6604aace7f
glslang=3bd74a3775e0a65710cbc2d40e9e5e1fc9046342
spirv_headers=ce4f29cd5a7b810166292fcf2bb0f7fb9918c60e
spirv_tools=233e5476792e94b8db96db8e6680e3d543537e91
spirv_cross=41c2648c7d1d45b9c97922af2f6ad75e26802c29

root="$PWD/build/open-shacccg"
prefix="$root/prefix"
compiler="$root/build/openshacccg_compile"
sources=crates/vita-app/shaders
shipped="$sources/open-shacccg"
jobs="$(nproc)"

fetch() {
    local repo="$1" commit="$2" dir="$root/src/$3"
    [[ -d "$dir/.git" ]] && return
    git init -q "$dir"
    git -C "$dir" fetch -q --depth 1 "https://github.com/$repo" "$commit"
    git -C "$dir" checkout -q FETCH_HEAD
}

install_cmake() {
    local name="$1"
    shift
    cmake -S "$root/src/$name" -B "$root/build-$name" -G Ninja -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_PREFIX_PATH="$prefix" "$@" >/dev/null
    cmake --build "$root/build-$name" -j "$jobs" >/dev/null
    cmake --install "$root/build-$name" >/dev/null
}

build_compiler() {
    fetch KhronosGroup/SPIRV-Headers "$spirv_headers" SPIRV-Headers
    fetch KhronosGroup/SPIRV-Tools "$spirv_tools" SPIRV-Tools
    fetch KhronosGroup/glslang "$glslang" glslang
    fetch KhronosGroup/SPIRV-Cross "$spirv_cross" SPIRV-Cross
    fetch frangarcj/open-shacccg "$open_shacccg" open-shacccg
    install_cmake SPIRV-Headers
    install_cmake SPIRV-Tools -DSPIRV-Headers_SOURCE_DIR="$root/src/SPIRV-Headers" -DSPIRV_SKIP_TESTS=ON \
        -DSPIRV_WERROR=OFF
    install_cmake glslang -DENABLE_OPT=OFF -DGLSLANG_TESTS=OFF -DENABLE_GLSLANG_BINARIES=OFF
    install_cmake SPIRV-Cross -DSPIRV_CROSS_CLI=OFF -DSPIRV_CROSS_ENABLE_TESTS=OFF -DSPIRV_CROSS_SHARED=OFF
    # GCC 15 no longer pulls <array> in transitively, and open-shacccg relies on that.
    cmake -S "$root/src/open-shacccg" -B "$root/build" -G Ninja -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_PREFIX_PATH="$prefix" -DCMAKE_CXX_FLAGS="-include array" -DOPENSHACCG_BUILD_TESTS=OFF \
        -DOPENSHACCG_ENABLE_GLSLANG=ON -DOPENSHACCG_ENABLE_SPIRV_TOOLS=ON -DOPENSHACCG_ENABLE_SPIRV_CROSS=ON >/dev/null
    cmake --build "$root/build" -j "$jobs" --target openshacccg_compile >/dev/null
}

[[ -x "$compiler" ]] || build_compiler

out="$shipped"
[[ "${1:-}" == --check ]] && out=build/shaders
mkdir -p "$out"
status=0
for gxp in "$shipped"/*.gxp; do
    name="$(basename "$gxp" .gxp)"
    source="$sources/$name.cg"
    case "$name" in
    *_v) stage=vertex ;;
    *_f) stage=fragment ;;
    *) echo "$source: name must end in _v or _f" >&2; exit 1 ;;
    esac
    "$compiler" --stage "$stage" "$source" "$out/$name.gxp"
    if [[ "$out" != "$shipped" ]]; then
        if cmp -s "$out/$name.gxp" "$shipped/$name.gxp"; then
            echo "$name.gxp matches the committed file ($(sha256sum <"$out/$name.gxp" | cut -c1-16))"
        else
            echo "$name.gxp differs from the committed file" >&2
            status=1
        fi
    fi
done
exit "$status"
