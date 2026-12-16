#[cfg(target_os = "macos")]
fn main() {
    // The source ICNS includes a complete 256 px RGBA PNG for Tauri.
    println!("cargo:rerun-if-changed=../mac/Dueting.icns");
    let bytes = std::fs::read("../mac/Dueting.icns").unwrap();
    let mut at = 8;
    loop {
        let len = u32::from_be_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        assert!(len >= 8 && at + len <= bytes.len());
        if &bytes[at..at + 4] == b"ic08" {
            std::fs::create_dir_all("icons").unwrap();
            std::fs::write("icons/icon.png", &bytes[at + 8..at + len]).unwrap();
            break;
        }
        at += len;
    }
    tauri_build::build()
}
#[cfg(not(target_os = "macos"))]
fn main() {}
