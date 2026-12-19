fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/macos.m")
            .flag("-fobjc-arc")
            // The oldest macOS of tauri.conf.json. Without it, Conch does not start on a Mac that
            // lacks a newer call, even when that call is never made.
            .flag("-mmacosx-version-min=11.0")
            .flag("-Werror=unguarded-availability")
            .compile("conch_macos");
        println!("cargo:rustc-link-lib=framework=AVFoundation");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=AudioToolbox");
        println!("cargo:rustc-link-lib=framework=CoreAudio");
        println!("cargo:rustc-link-lib=framework=ImageIO");
        println!("cargo:rustc-link-lib=framework=QuartzCore");
        println!("cargo:rerun-if-changed=src/macos.m");
    }
    tauri_build::build()
}
