//! The program's file details (Properties > Details): what it is, who makes it and its version, plugin.json's. Without
//! them an unsigned program says nothing of itself, to a player who looks nor to their antivirus.

fn main() {
    println!("cargo:rerun-if-changed=plugin.json");
    println!("cargo:rerun-if-changed=build.rs");
    let text = std::fs::read_to_string("plugin.json").expect("plugin.json");
    let plugin: serde_json::Value = serde_json::from_str(&text).expect("plugin.json reads");
    let version = plugin["version"].as_str().expect("plugin.json names a version");
    // (what the program says of itself: `alogs_sanctum::VERSION`)
    println!("cargo:rustc-env=SANCTUM_HELPER_VERSION={version}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut parts = version.split('.').map(|p| p.parse::<u64>().expect("a version of three numbers"));
    let mut next = || parts.next().expect("a version of three numbers");
    let number = (next() << 48) | (next() << 32) | (next() << 16);
    let mut details = winresource::WindowsResource::new();
    details.set("ProductName", "Sanctum Helper")
        .set("FileDescription", "Sanctum Helper: the Lost Sanctum map, an aLogs plug-in")
        .set("CompanyName", "AniiLogs")
        .set("LegalCopyright", "AniiLogs, MIT licence")
        .set("Comments", "https://github.com/AniiLogs/SanctumHelper")
        .set("InternalName", "SanctumHelper")
        .set("OriginalFilename", "SanctumHelper.exe")
        .set("FileVersion", version)
        .set("ProductVersion", version)
        .set_language(0x0409)
        .set_version_info(winresource::VersionInfo::FILEVERSION, number)
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION, number);
    details.compile().expect("the program's details");
}
