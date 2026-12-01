use std::env;

fn main() {
    for (key, name) in [
        ("DEP_RILL_OWNERSHIP_ARCHIVE", "RILL_OWNERSHIP_ARCHIVE"),
        ("DEP_RILL_OWNERSHIP_TARGET", "RILL_ANALYSIS_TARGET"),
        ("DEP_RILL_OWNERSHIP_RUSTC", "RILL_OWNERSHIP_RUSTC"),
    ] {
        let value =
            env::var(key).unwrap_or_else(|_| panic!("the compiler build script sets {key}"));
        println!("cargo:rustc-env={name}={value}");
    }
}
