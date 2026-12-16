//! Build script embedding the native Windows `.ico` resource (#1) into `mathrix-app.exe`.
//!
//! `gpui_platform_windows` automatically loads Win32 icon resource `#1` via
//! `LoadImageW(module, MAKEINTRESOURCEW(1), IMAGE_ICON, ...)` when registering its `WNDCLASSEXW`,
//! so Explorer, Taskbar, Alt-Tab, and the native window titlebar all show the Porcelain Prism
//! M-Saddle + Coral Dot icon with zero `unsafe` code in `mathrix-app`.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/mathrix-app.rc");
    println!("cargo:rerun-if-changed=../../assets/icons/mathrix-icon.ico");

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest_dir = std::path::PathBuf::from(
            std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by Cargo"),
        );
        let rc_file = manifest_dir.join("resources").join("mathrix-app.rc");
        let icons_dir = manifest_dir
            .join("..")
            .join("..")
            .join("assets")
            .join("icons");
        embed_resource::compile(rc_file, embed_resource::ParamsIncludeDirs([icons_dir]))
            .manifest_required()
            .expect("failed to compile Windows icon resource mathrix-app.rc");
    }
}
