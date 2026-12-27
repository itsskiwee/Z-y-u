use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=ZI_BROWSER_CRL_DIR");
    println!("cargo:rerun-if-env-changed=ZI_BROWSER_REQUIRE_CRLS");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut files = Vec::new();
    if let Some(dir) = env::var_os("ZI_BROWSER_CRL_DIR") {
        let dir = PathBuf::from(dir);
        println!("cargo:rerun-if-changed={}", dir.display());
        for entry in fs::read_dir(&dir).expect("cannot read browser CRL directory") {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "der") && path.is_file() {
                files.push(path);
            }
        }
        files.sort();
    }
    if env::var_os("ZI_BROWSER_REQUIRE_CRLS").is_some_and(|v| v == "1") {
        assert!(!files.is_empty(), "browser revocation policy requires CRLs");
    }
    assert!(files.len() <= 8, "at most eight browser CRLs are supported");
    let mut total = 0;
    let mut generated = String::from("const CRL_BYTES: &[&[u8]] = &[\n");
    for (index, file) in files.iter().enumerate() {
        let data = fs::read(file).expect("cannot read browser CRL");
        total += data.len();
        assert!(
            !data.is_empty() && total <= 256 * 1024,
            "browser CRLs exceed size limit"
        );
        let dest = out.join(format!("crl-{index}.der"));
        fs::write(&dest, data).unwrap();
        generated.push_str(&format!("include_bytes!({dest:?}),\n"));
    }
    generated.push_str("];\n");
    fs::write(out.join("crls.rs"), generated).unwrap();
}
