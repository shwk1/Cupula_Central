use std::env;
use std::path::PathBuf;
use std::process::Command;

fn find_hcc() -> Option<PathBuf> {
    if let Ok(home) = env::var("HOME") {
        let local = PathBuf::from(home).join(".local/bin/hcc");
        if local.exists() {
            return Some(local);
        }
    }
    if Command::new("hcc")
        .arg("--help")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return Some(PathBuf::from("hcc"));
    }
    None
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(holyc_native)");
    println!("cargo:rerun-if-changed=holyc/god_oracle.HC");

    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if target_arch != "x86_64" {
        return;
    }
    let Some(hcc) = find_hcc() else {
        return;
    };

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR set by cargo"));
    let obj_path = out_dir.join("god_oracle.o");
    let lib_path = out_dir.join("libgod_oracle.a");

    let hcc_ok = Command::new(&hcc)
        .args(["-c", "-fPIC", "holyc/god_oracle.HC", "-o"])
        .arg(&obj_path)
        .status()
        .is_ok_and(|s| s.success());
    if !hcc_ok {
        panic!("Failed to compile holyc/god_oracle.HC with {}", hcc.display());
    }

    let ar_ok = Command::new("ar")
        .args(["rcs"])
        .arg(&lib_path)
        .arg(&obj_path)
        .status()
        .is_ok_and(|s| s.success());
    if !ar_ok {
        panic!("Failed to archive {}", lib_path.display());
    }

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=god_oracle");
    println!("cargo:rustc-cfg=holyc_native");
}
