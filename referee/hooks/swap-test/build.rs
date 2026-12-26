fn main() {
    println!("cargo:rerun-if-env-changed=HN_HOOKS_LIB");
    if std::env::var_os("CARGO_FEATURE_DEFAULT_HOOKS").is_none() {
        let library = std::env::var("HN_HOOKS_LIB").expect("HN_HOOKS_LIB names the hook library");
        println!("cargo:rerun-if-changed={library}");
        println!("cargo:rustc-link-arg={library}");
    }
}
