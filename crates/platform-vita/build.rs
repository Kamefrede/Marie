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
    ] {
        println!("cargo:rustc-link-lib={stub}");
    }
}
