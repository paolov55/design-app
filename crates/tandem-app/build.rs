//! Embeds the icon and version details into `kinwell-design.exe`.

fn main() {
    let icon = "../tandem-icons/app-icon/kinwell.ico";
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon(icon)
        .set("ProductName", "Kinwell Design")
        .set("FileDescription", "Kinwell Design");
    resource.compile().expect("compile Windows resources");
}
