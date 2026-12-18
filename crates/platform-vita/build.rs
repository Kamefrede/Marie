fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("vita") {
        return;
    }
    for stub in [
        "SceDisplay_stub",
        "SceSysmem_stub",
        "SceLibKernel_stub",
        "SceKernelThreadMgr_stub",
        "SceGxm_stub",
        // Weak: libshacccg is loaded at run time, and the app boots without it.
        "SceShaccCg_stub_weak",
    ] {
        println!("cargo:rustc-link-lib={stub}");
    }
}
