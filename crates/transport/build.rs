fn main() {
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    pkg_config::Config::new()
        .atleast_version("1.3")
        .probe("opus")
        .expect("libopus (>= 1.3) must be installed and discoverable via pkg-config");
}
