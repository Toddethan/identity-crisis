//! Gives the Windows program its icon and name.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("assets/icon.ico");
    resource.set("ProductName", "Identity Crisis");
    resource.set("FileDescription", "Identity Crisis");
    // Only cosmetic, so a missing resource compiler shouldn't stop the build.
    if let Err(e) = resource.compile() {
        println!("cargo:warning=The program will have no icon: {e}");
    }
}
