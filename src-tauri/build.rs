use std::fs;
use std::path::PathBuf;

fn main() {
    tauri_build::build();
    copy_pdfium_to_target_profile();
}

/// Mirrors `src-tauri/libs/pdfium.dll` into `target/{debug,release}/libs/pdfium.dll`
/// so launching the built `.exe` directly always finds `pdfium.dll` beside it.
fn copy_pdfium_to_target_profile() {
    println!("cargo:rerun-if-changed=libs/pdfium.dll");
    let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") else {
        return;
    };
    let src = PathBuf::from(manifest_dir).join("libs").join("pdfium.dll");
    if !src.is_file() {
        return;
    }
    let Ok(out_dir) = std::env::var("OUT_DIR") else {
        return;
    };
    // `OUT_DIR` is `target/<profile>/build/<pkg>-<hash>/out` -> 3 ancestors up is `target/<profile>`
    let out_path = PathBuf::from(out_dir);
    let Some(profile_dir) = out_path.ancestors().nth(3) else {
        return;
    };
    let dst_dir = profile_dir.join("libs");
    if fs::create_dir_all(&dst_dir).is_err() {
        return;
    }
    let dst = dst_dir.join("pdfium.dll");
    let needs_copy = match (fs::metadata(&src), fs::metadata(&dst)) {
        (Ok(s), Ok(d)) => s.len() != d.len(),
        _ => true,
    };
    if needs_copy {
        let _ = fs::copy(&src, &dst);
    }
}
