# Sourced by the package scripts. `vita_cargo PACKAGE PROFILE [CARGO ARGS]` leaves the built ELF's path in $elf.
#
# PROFILE=vita3k is for Vita3K only. Its recompiler does not run NEON's `vqadd.u64` and `vqsub.u64`, which LLVM's
# vectorisers emit, so that profile builds without the vectorisers. A build that still holds one fails.
vita_cargo() {
    local package="$1" profile="$2" target=armv7-sony-vita-newlibeabihf dir="$2" flags=()
    shift 2
    [[ "$profile" == dev ]] && dir=debug
    [[ "$profile" == vita3k ]] && flags=(--config "target.$target.rustflags=['-Cno-vectorize-slp', '-Cno-vectorize-loops']")
    cargo build -q -p "$package" --profile "$profile" --target "$target" -Zbuild-std=std,panic_abort "${flags[@]}" "$@"
    elf="target/$target/$dir/$package.elf"
    [[ "$profile" == vita3k ]] || return 0
    arm-vita-eabi-objdump -d "$elf" >"${elf%.elf}.s"
    if grep -E 'vq(add|sub)\.[us]64' "${elf%.elf}.s"; then
        echo "vita_cargo: Vita3K does not run the instructions above" >&2
        return 1
    fi
}
