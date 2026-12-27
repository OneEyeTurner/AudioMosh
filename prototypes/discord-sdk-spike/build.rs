// DISCORD_SDK_DIR is the unzipped `discord_social_sdk` folder (include/cdiscord.h and
// lib/release/<library>), or one flat folder that holds both. The SDK is never in the repo.
use std::{env, path::PathBuf, process::exit};

fn find(sdk: &PathBuf, dirs: &[&str], file: &str) -> PathBuf {
    for d in dirs {
        let dir = sdk.join(d);
        if dir.join(file).is_file() {
            return dir;
        }
    }
    eprintln!("error: no {file} under {} (looked in: {})", sdk.display(), dirs.join(", "));
    exit(1);
}

fn main() {
    println!("cargo:rerun-if-env-changed=DISCORD_SDK_DIR");
    let Some(sdk) = env::var_os("DISCORD_SDK_DIR").map(PathBuf::from) else {
        eprintln!("error: set DISCORD_SDK_DIR to the unzipped discord_social_sdk folder (see README.md)");
        exit(1);
    };
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    // What the linker reads: the import library on Windows, the shared library elsewhere.
    let lib = match os.as_str() {
        "macos" => "libdiscord_partner_sdk.dylib",
        "windows" => "discord_partner_sdk.lib",
        _ => "libdiscord_partner_sdk.so",
    };
    let include = find(&sdk, &[".", "include"], "cdiscord.h");
    let libdir = find(&sdk, &[".", "lib/release", "lib/debug"], lib);
    println!("cargo:rustc-link-search=native={}", libdir.display());
    println!("cargo:rustc-link-lib=dylib=discord_partner_sdk");
    if os != "windows" {
        // Linux and macOS find the library at run time through this path. On Windows, put
        // bin/release/discord_partner_sdk.dll on PATH instead.
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", libdir.display());
    }
    bindgen::Builder::default()
        .header(include.join("cdiscord.h").to_str().unwrap())
        .allowlist_function("Discord_.*")
        .allowlist_type("Discord_.*")
        .prepend_enum_name(false)
        .generate()
        .expect("bindgen")
        .write_to_file(PathBuf::from(env::var("OUT_DIR").unwrap()).join("sdk.rs"))
        .unwrap();
}
