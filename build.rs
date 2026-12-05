//! Build script: embeds the app icon into the Windows executable.
//!
//! Cargo runs this before compiling the crate. Linux executables have no embedded icon; there
//! the window icon set at runtime (from `assets/icon.png`) is used instead.

fn main() -> std::io::Result<()> {
    // Only re-run when the icon changes, not on every source edit.
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // `#[cfg(windows)]` compiles this block only when building on Windows, where the
    // `winresource` build dependency exists.
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .compile()?;
    Ok(())
}
