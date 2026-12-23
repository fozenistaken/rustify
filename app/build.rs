use vergen as _;

fn main() {
    #[cfg(windows)]
    windows_resources();
}

#[cfg(windows)]
fn windows_resources() {
    let var = |name: &str| std::env::var(name).unwrap();
    let version = var("CARGO_PKG_VERSION");
    let numbers = version.replace('.', ",");
    let icon = std::path::Path::new(&var("CARGO_MANIFEST_DIR")).join("assets").join("app.ico");
    let icon = icon.display().to_string().replace('\\', "/");
    let script = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Rustify"
      VALUE "ProductName", "Rustify"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let file = std::path::Path::new(&var("OUT_DIR")).join("app.rc");
    std::fs::write(&file, script).expect("resource script");
    println!("cargo::rerun-if-changed=assets/app.ico");
    println!("cargo::rerun-if-changed=build.rs");
    embed_resource::compile(&file, embed_resource::NONE).manifest_optional().expect("app resources");
}
