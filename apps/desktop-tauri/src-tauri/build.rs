fn main() {
    println!("cargo:rerun-if-changed=src/startup.rc");
    let windows =
        tauri_build::WindowsAttributes::new().append_rc_content(include_str!("src/startup.rc"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("无法生成桌面资源");
}
