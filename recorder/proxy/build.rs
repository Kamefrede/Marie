//! Links the forwarded exports and checks the smoke stub's allow-list entry, which `build-smoke.sh` passes in.

const SMOKE_VARS: [&str; 3] = [
    "MARIE_SMOKE_SHA256",
    "MARIE_SMOKE_CDECL_RVA",
    "MARIE_SMOKE_STDCALL_RVA",
];

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    // MARIE_PROXY_EXPORTS=minimal forwards only the three functions the exe imports, as slices 1 to 6 did. It is the
    // control for the Direct3D failure: a driver DLL importing any other VERSION.dll function binds to this proxy.
    println!("cargo:rerun-if-env-changed=MARIE_PROXY_EXPORTS");
    let exports = match std::env::var("MARIE_PROXY_EXPORTS").as_deref() {
        Ok("minimal") => "exports-minimal.def",
        Ok("full") | Err(_) => "exports.def",
        Ok(other) => panic!("MARIE_PROXY_EXPORTS must be full or minimal, not {other}"),
    };
    println!("cargo:rustc-cdylib-link-arg={dir}/{exports}");
    println!("cargo:rerun-if-changed={exports}");
    // MinGW names the DLL entry `_DllMain` and Rust emits the stdcall `_DllMain@12`; the fixup links the two on purpose.
    println!("cargo:rustc-cdylib-link-arg=-Wl,--enable-stdcall-fixup");

    let values = SMOKE_VARS.map(|name| {
        println!("cargo:rerun-if-env-changed={name}");
        std::env::var(name).ok()
    });
    match values {
        [None, None, None] => {}
        [Some(sha256), Some(cdecl), Some(stdcall)] => {
            assert!(
                sha256.len() == 64
                    && sha256
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "MARIE_SMOKE_SHA256 must be 64 lowercase hex digits"
            );
            for rva in [cdecl, stdcall] {
                assert!(
                    u32::from_str_radix(&rva, 16).is_ok(),
                    "smoke RVA {rva} is not hex"
                );
            }
        }
        _ => panic!("set all of {SMOKE_VARS:?} or none"),
    }
}
