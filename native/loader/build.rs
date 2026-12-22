use std::{env, fs, path::PathBuf};

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("uefi") {
        assert_eq!(env::var("CARGO_CFG_CURVE25519_DALEK_BACKEND").as_deref(), Ok("serial"),
            "native loader builds require --cfg curve25519_dalek_backend=\"serial\" (RUSTSEC-2026-0620)");
    }
    println!("cargo:rerun-if-env-changed=ZI_NATIVE_KERNEL");
    let path = PathBuf::from(
        env::var_os("ZI_NATIVE_KERNEL").expect("set ZI_NATIVE_KERNEL to the native kernel ELF"),
    );
    let path = path
        .canonicalize()
        .expect("native kernel ELF does not exist");
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rustc-env=ZI_NATIVE_KERNEL={}", path.display());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for (variable, name, size) in [
        ("ZI_BOOT_PUBLIC_KEY", "boot-key.bin", 32),
        ("ZI_BOOT_MANIFEST", "boot-manifest.bin", 120),
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
        let input = PathBuf::from(env::var_os(variable).expect(variable));
        println!("cargo:rerun-if-changed={}", input.display());
        let bytes = fs::read(&input).expect("cannot read boot trust input");
        assert_eq!(bytes.len(), size, "invalid boot trust input size");
        fs::write(out.join(name), bytes).unwrap();
    }
    for (variable, default) in [("ZI_BOOT_MIN_VERSION", "1"), ("ZI_BOOT_REQUIRE_SECURE", "0")] {
        println!("cargo:rerun-if-env-changed={variable}");
        let value = env::var(variable).unwrap_or_else(|_| default.into());
        if variable == "ZI_BOOT_MIN_VERSION" { assert!(value.parse::<u64>().unwrap() > 0); }
        else { assert!(value == "0" || value == "1"); }
        println!("cargo:rustc-env={variable}={value}");
    }
}
