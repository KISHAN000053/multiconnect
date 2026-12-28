use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo:rerun-if-env-changed=MULTICONNECT_ANDROID_OPUS_DIR");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        let abi = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("aarch64") => "arm64-v8a",
            Ok("arm") => "armeabi-v7a",
            other => panic!("Unsupported Android ABI: {other:?}"),
        };
        let lib_dir = PathBuf::from(
            env::var_os("MULTICONNECT_ANDROID_OPUS_DIR")
                .expect("Android requires a target-built libopus; use packaging/build-android.sh"),
        )
        .join(abi)
        .join("lib");
        let archive = lib_dir.join("libopus.a");
        assert!(
            archive.is_file(),
            "Missing target-built Opus archive: {}",
            archive.display()
        );
        println!("cargo:rerun-if-changed={}", archive.display());
        println!("cargo:rustc-link-search=native={}", lib_dir.display());
        println!("cargo:rustc-link-lib=static=opus");
        println!("cargo:rustc-link-lib=m");
    } else {
        pkg_config::Config::new()
            .atleast_version("1.3")
            .probe("opus")
            .expect("libopus (>= 1.3) must be installed and discoverable via pkg-config");
    }
}
