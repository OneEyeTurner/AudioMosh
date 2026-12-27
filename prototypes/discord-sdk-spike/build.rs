// DISCORD_SDK_DIR holds cdiscord.h and libdiscord_partner_sdk.so. The SDK is never in the repo.
use std::{env, path::PathBuf};

fn main() {
    let sdk = PathBuf::from(env::var("DISCORD_SDK_DIR").expect("set DISCORD_SDK_DIR"));
    println!("cargo:rerun-if-env-changed=DISCORD_SDK_DIR");
    println!("cargo:rustc-link-search=native={}", sdk.display());
    println!("cargo:rustc-link-lib=dylib=discord_partner_sdk");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", sdk.display());
    bindgen::Builder::default()
        .header(sdk.join("cdiscord.h").to_str().unwrap())
        .allowlist_function("Discord_.*")
        .allowlist_type("Discord_.*")
        .prepend_enum_name(false)
        .generate()
        .expect("bindgen")
        .write_to_file(PathBuf::from(env::var("OUT_DIR").unwrap()).join("sdk.rs"))
        .unwrap();
}
