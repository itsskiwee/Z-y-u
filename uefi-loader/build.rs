use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=ZI_BOOT_IMAGE");
    let image = env::var_os("ZI_BOOT_IMAGE").map(PathBuf::from).unwrap_or_else(||
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../build/ziy-boot.img"));
    println!("cargo:rerun-if-changed={}", image.display());
    let bytes = fs::read(&image).expect("build the BIOS image with scripts/build.ps1 first");
    assert!(bytes.len() >= 55 * 512 && bytes[510..512] == [0x55, 0xaa]);
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("kernel.bin");
    fs::write(&out, &bytes[512..55 * 512]).unwrap();
    let mut end = 55 * 512;
    loop {
        let header = bytes.get(end..end + 512).expect("truncated boot archive");
        if header.iter().all(|&b| b == 0) { end += 1024; break; }
        assert_eq!(&header[257..263], b"ustar\0");
        let size = std::str::from_utf8(&header[124..135]).unwrap().trim_matches(['\0', ' ']);
        let size = usize::from_str_radix(size, 8).expect("invalid archive size");
        end = end.checked_add(512 + size.div_ceil(512) * 512).unwrap();
    }
    fs::write(out.with_file_name("boot.tar"), &bytes[55 * 512..end]).unwrap();
}
