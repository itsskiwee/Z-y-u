use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=ZI_NATIVE_KERNEL");
    let path = PathBuf::from(
        env::var_os("ZI_NATIVE_KERNEL").expect("set ZI_NATIVE_KERNEL to the native kernel ELF"),
    );
    let path = path
        .canonicalize()
        .expect("native kernel ELF does not exist");
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rustc-env=ZI_NATIVE_KERNEL={}", path.display());
}
