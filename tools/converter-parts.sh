# Sourced by the scripts that build a release's converter. `converter_parts linux|windows` builds the FFmpeg it carries and
# its licences, and names them and the release VPK to `crates/converter/build.rs`. Without out/MARIE0001.vpk
# (tools/vita-package.sh --release) the converter is built without one, and says so when it runs.
converter_parts() {
    local target=x86_64-unknown-linux-gnu vpk="$PWD/out/MARIE0001.vpk"
    [[ "$1" == windows ]] && target=x86_64-pc-windows-gnu
    tools/build-encoder.sh "$1"
    export MARIE_ENCODER="$PWD/out/encoder" MARIE_NOTICES="$PWD/out/NOTICES-$target"
    tools/notices.sh converter "$target" "$MARIE_NOTICES"
    if [[ -f "$vpk" ]]; then
        export MARIE_VPK="$vpk"
    else
        echo "no $vpk: this converter will write no VPK. tools/vita-package.sh --release makes it." >&2
    fi
}
