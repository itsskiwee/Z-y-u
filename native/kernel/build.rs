use std::{env, fs, path::PathBuf};

#[allow(dead_code)]
#[path = "../abi.rs"]
mod abi;
#[allow(dead_code)]
#[path = "src/syscall_policy.rs"]
mod syscall_policy;

#[allow(dead_code)]
#[path = "src/firewall.rs"]
mod firewall;

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        assert_eq!(env::var("CARGO_CFG_CURVE25519_DALEK_BACKEND").as_deref(), Ok("serial"),
            "native kernel builds require --cfg curve25519_dalek_backend=\"serial\" to keep vector registers out of kernel code");
    }
    println!("cargo:rerun-if-env-changed=ZI_SYSCALL_POLICY");
    let syscall_policy = if let Some(path) = env::var_os("ZI_SYSCALL_POLICY") {
        let path = PathBuf::from(path);
        println!("cargo:rerun-if-changed={}", path.display());
        assert!(fs::metadata(&path).unwrap().len() <= 4096, "syscall policy is too large");
        syscall_policy::Policy::parse(&fs::read(path).expect("cannot read syscall policy"))
            .expect("invalid syscall policy")
    } else { syscall_policy::Policy::default_policy() };
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("syscall-policy.bin"),
        syscall_policy.bytes()).unwrap();
    println!("cargo:rerun-if-env-changed=ZI_NETWORK_POLICY");
    let policy = if let Some(path) = env::var_os("ZI_NETWORK_POLICY") {
        let path = PathBuf::from(path);
        println!("cargo:rerun-if-changed={}", path.display());
        assert!(fs::metadata(&path).unwrap().len() <= 4096, "network policy is too large");
        fs::read(path).expect("cannot read network policy")
    } else { Vec::new() };
    assert!(firewall::Policy::parse(&policy).is_some(), "invalid network policy");
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("network.policy"), policy).unwrap();
    for (variable, name) in [("ZI_NATIVE_INIT", "init.elf"), ("ZI_NATIVE_APP", "app.elf"), ("ZI_NATIVE_ACCOUNTS", "accounts.bin")] {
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
    if env::var_os("CARGO_FEATURE_AUTHENTICATED").is_some() {
        assert!(env::var_os("ZI_NATIVE_ACCOUNTS").is_some(), "authenticated builds require an account database");
    }
    if env::var_os("CARGO_FEATURE_SEALED_ACCOUNTS").is_some() {
        let blob = fs::read(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("accounts.bin")).unwrap();
        assert!(blob.starts_with(b"ZIYSEAL1") && (76..=3148).contains(&blob.len()),
            "sealed accounts require a valid encrypted vault");
    }
}
