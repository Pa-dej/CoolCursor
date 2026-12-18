fn main() {
    let manifest = if cfg!(feature = "uiaccess") {
        "app.uiaccess.manifest"
    } else {
        "app.manifest"
    };
    println!("cargo:rerun-if-changed={manifest}");
    println!("cargo:rustc-link-arg-bin=CoolCursor=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bin=CoolCursor=/MANIFESTUAC:NO");
    println!("cargo:rustc-link-arg-bin=CoolCursor=/MANIFESTINPUT:{manifest}");
}
