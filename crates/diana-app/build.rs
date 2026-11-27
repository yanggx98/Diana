//! Embeds the app icon in the Windows executable (resource id 1, which gpui loads for the window
//! and the taskbar). Nothing to do on other platforms.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        if let Err(e) = res.compile() {
            // the app works without an icon; do not fail the build over it
            println!("cargo:warning=could not embed the app icon: {e}");
        }
    }
}
