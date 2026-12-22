use std::{env, fs, path::PathBuf};

fn main() {
    for (variable, name) in [("ZI_NATIVE_INIT", "init.elf"), ("ZI_NATIVE_APP", "app.elf")] {
        println!("cargo:rerun-if-env-changed={variable}");
        let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(name);
        if let Some(path) = env::var_os(variable) {
            let path = PathBuf::from(path);
            println!("cargo:rerun-if-changed={}", path.display());
            fs::copy(path, output).expect("cannot embed native ELF");
        } else {
            // Library tests and builds without an optional application use an empty image.
            fs::write(output, []).unwrap();
        }
    }
}
