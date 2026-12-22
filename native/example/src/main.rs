#![no_std]
#![no_main]
#![cfg_attr(feature = "syscall-policy-test", allow(dead_code))]

use core::panic::PanicInfo;
#[cfg(not(feature = "fault-test"))]
use core::sync::atomic::{AtomicU64, Ordering};
use ziy_native_sdk as sys;

#[cfg(feature = "network-test")]
mod network_test;

#[cfg(feature = "real-model-test")]
mod real_model;

#[cfg(feature = "syscall-fuzz")]
mod syscall_fuzz;

#[cfg(not(feature = "fault-test"))]
static SHARED: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "transformer-test")]
fn kquant_check() -> Result<(), zi_native_tensor::Error> {
    use zi_native_tensor::{read_row, Bytes, Error, Kind, Tensor};
    const REFERENCE: &[u8] = include_bytes!("../../../tests/fixtures/native-kquant-reference.bin");
    let mut offset = 0;
    for (kind, size) in [(Kind::Q4K, 144), (Kind::Q5K, 176), (Kind::Q6K, 210)] {
        for _ in 0..2 {
            let block = &REFERENCE[offset..offset + size];
            offset += size;
            let expected = &REFERENCE[offset..offset + 1024];
            offset += 1024;
            let tensor = Tensor { kind, dimensions: [256, 1, 1, 1], rank: 2, offset: 0, bytes: size as u64 };
            let mut values = [0.0; 256];
            read_row(&mut Bytes(block), &tensor, 0, &mut values)?;
            for (value, bytes) in values.iter().zip(expected.chunks_exact(4)) {
                if *value != f32::from_le_bytes(bytes.try_into().map_err(|_| Error::Invalid)?) {
                    return Err(Error::Invalid);
                }
            }
        }
    }
    Ok(())
}

#[cfg(feature = "transformer-test")]
fn transformer_test() -> u64 {
    use zi_native_tensor::{self as tensor, decoder::{self, Decoder, Model},
        tokenizer::{Piece, Token, Vocabulary}, Error, ReadAt};
    const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/native-llama.gguf");
    const PATH: &str = "/native-llama.gguf";
    struct Source { file: sys::File, size: u32 }
    impl ReadAt for Source {
        fn len(&self) -> u64 { u64::from(self.size) }
        fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), Error> {
            self.file.seek(u32::try_from(offset).map_err(|_| Error::Overflow)?)
                .map_err(|_| Error::Io)?;
            for chunk in buffer.chunks_mut(4096) {
                if self.file.read(chunk).map_err(|_| Error::Io)? != chunk.len() {
                    return Err(Error::Io);
                }
            }
            Ok(())
        }
    }
    fn run() -> Result<(), Error> {
        kquant_check()?;
        let mut file = sys::File::open(PATH, sys::OpenMode::Write).map_err(|_| Error::Io)?;
        if file.write(FIXTURE).map_err(|_| Error::Io)? != FIXTURE.len() { return Err(Error::Io); }
        file.close().map_err(|_| Error::Io)?;
        let file = sys::File::open(PATH, sys::OpenMode::Read).map_err(|_| Error::Io)?;
        let size = file.size().map_err(|_| Error::Io)?;
        let mut source = Source { file, size };
        let model = Model::<2>::load(&mut source)?;
        let mut tokens = [Token::default(); 5];
        let mut token_bytes = [0u8; 32];
        let vocabulary = Vocabulary::load(&mut source, &mut tokens, &mut token_bytes)?;
        let mut ids = [0; 8];
        let count = vocabulary.encode("ab", false, &mut [0; 16], &mut [Piece::default(); 8], &mut ids)?;
        if &ids[..count] != [0, 4] { return Err(Error::Invalid); }
        let (work, kv) = model.memory(4)?;
        let mut scratch = [0.0; 256];
        let mut cache = [0.0; 256];
        let mut decoder = Decoder::new(&model, 4, &mut scratch, &mut cache,
            (work + kv) * 4, tensor::best_backend())?;
        const EXPECTED: [[f32; 5]; 3] = [
            [1.0880835, -0.7168878, 0.2588781, 0.9262411, -0.3711956],
            [0.6051213, 0.0260390, 0.3753106, 1.1002914, -0.6311603],
            [1.0123259, -0.6406791, -0.0848019, 0.9728178, -0.3716467],
        ];
        let start = sys::monotonic_ns();
        for (token, expected) in [1, 3, 2].into_iter().zip(EXPECTED) {
            let logits = decoder.step(&mut source, token)?;
            if logits.len() != expected.len() || logits.iter().zip(expected)
                .any(|(&a, b)| (a - b).abs() > 0.0001)
            { return Err(Error::Invalid); }
            let _ = decoder::greedy(logits)?;
        }
        let elapsed = sys::monotonic_ns().saturating_sub(start);
        decoder.reset();
        let prefill_start = sys::monotonic_ns();
        let mut next = 0;
        for &token in &ids[..count] {
            next = decoder::greedy(decoder.step(&mut source, token as usize)?)?;
        }
        let prefill_ns = sys::monotonic_ns().saturating_sub(prefill_start);
        let generation_start = sys::monotonic_ns();
        let _ = sys::write(b"ZIYOU native: streamed text=");
        for index in 0..2 {
            let mut text = [0; 32];
            let n = vocabulary.decode_piece(next as u32, &mut text)?;
            let _ = sys::write(&text[..n]);
            if index == 0 { next = decoder::greedy(decoder.step(&mut source, next)?)?; }
        }
        let generation_ns = sys::monotonic_ns().saturating_sub(generation_start);
        let _ = sys::write(b"\n");
        fn number(value: u64) {
            let mut digits = [0u8; 20];
            let (mut n, mut i) = (value, digits.len());
            loop {
                i -= 1;
                digits[i] = b'0' + (n % 10) as u8;
                n /= 10;
                if n == 0 { break; }
            }
            let _ = sys::write(&digits[i..]);
        }
        let _ = sys::write(b"ZIYOU native: three decoder steps nanoseconds=");
        number(elapsed);
        let _ = sys::write(b"\n");
        // Machine-readable measurements for host-side benchmark collection.
        let backend: &[u8] = match tensor::best_backend() {
            tensor::Backend::Scalar => b"scalar",
            tensor::Backend::Sse2 => b"sse2",
            tensor::Backend::Avx2 => b"avx2",
        };
        let _ = sys::write(b"ZIYOU_BENCH {\"schema\":1,\"model\":\"synthetic-llama-2l\",\"backend\":\"");
        let _ = sys::write(backend);
        let _ = sys::write(b"\",\"prompt_tokens\":"); number(count as u64);
        let _ = sys::write(b",\"generated_tokens\":2,\"prefill_ns\":"); number(prefill_ns);
        let _ = sys::write(b",\"generation_ns\":"); number(generation_ns);
        let _ = sys::write(b",\"workspace_bytes\":"); number((work * 4) as u64);
        let _ = sys::write(b",\"kv_bytes\":"); number((kv * 4) as u64);
        let _ = sys::write(b"}\n");
        source.file.close().map_err(|_| Error::Io)?;
        Ok(())
    }
    if run().is_ok() {
        if tensor::best_backend() == tensor::Backend::Avx2 {
            let _ = sys::write(b"ZIYOU native: AVX2 tensor backend selected\n");
        }
        let _ = sys::write(b"ZIYOU native: GGUF Llama decoder reference verified\n");
        0
    } else { 51 }
}

#[cfg(feature = "inference-test")]
fn inference_test() -> u64 {
    use zi_native_tensor::{self as tensor, Error, ReadAt};
    const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/native-q4.gguf");
    const PATH: &str = "/native-inference.gguf";
    struct Source {
        file: sys::File,
        size: u32,
    }
    impl ReadAt for Source {
        fn len(&self) -> u64 {
            u64::from(self.size)
        }
        fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), Error> {
            let offset = u32::try_from(offset).map_err(|_| Error::Overflow)?;
            self.file.seek(offset).map_err(|_| Error::Io)?;
            for chunk in buffer.chunks_mut(4096) {
                if self.file.read(chunk).map_err(|_| Error::Io)? != chunk.len() {
                    return Err(Error::Io);
                }
            }
            Ok(())
        }
    }
    fn run() -> Result<(), Error> {
        let mut file = sys::File::open(PATH, sys::OpenMode::Write).map_err(|_| Error::Io)?;
        if file.write(FIXTURE).map_err(|_| Error::Io)? != FIXTURE.len() {
            return Err(Error::Io);
        }
        file.close().map_err(|_| Error::Io)?;
        let file = sys::File::open(PATH, sys::OpenMode::Read).map_err(|_| Error::Io)?;
        let size = file.size().map_err(|_| Error::Io)?;
        let mapped = sys::map_file(&file, 1, 0).ok_or(Error::Io)?;
        if unsafe { core::ptr::read_volatile(mapped) } != b'G' {
            return Err(Error::Invalid);
        }
        unsafe { sys::unmap(mapped as *mut u8, 1) }.map_err(|_| Error::Io)?;
        let mut source = Source { file, size };
        let tensor = tensor::find_tensor(&mut source, "test.weight")?;
        for backend in [
            tensor::Backend::Scalar,
            tensor::Backend::Sse2,
            tensor::best_backend(),
        ] {
            let mut result = [0.0; 2];
            tensor::matvec(&mut source, &tensor, &[1.0; 32], &mut result, backend)?;
            if result != [48.0, 16.0] {
                return Err(Error::Invalid);
            }
        }
        source.file.close().map_err(|_| Error::Io)?;
        Ok(())
    }
    if run().is_ok() {
        if tensor::best_backend() == tensor::Backend::Avx2 {
            let _ = sys::write(b"ZIYOU native: AVX2 tensor backend selected\n");
        }
        let _ = sys::write(b"ZIYOU native: GGUF quantized matrix-vector inference verified\n");
        0
    } else {
        50
    }
}
#[cfg(not(feature = "fault-test"))]
extern "C" fn thread_entry(argument: u64) -> ! {
    if sys::process_id() != 1 || sys::thread_id() != 2 {
        sys::exit_thread(1);
    }
    SHARED.store(argument, Ordering::Release);
    sys::yield_now();
    sys::exit_thread(73)
}
#[cfg(not(feature = "fault-test"))]
fn thread_test() -> bool {
    for value in [41, 42] {
        SHARED.store(0, Ordering::Relaxed);
        let Ok(id) = sys::spawn_thread(thread_entry, value) else {
            return false;
        };
        if id != 2 || sys::spawn_thread(thread_entry, value).is_ok() {
            return false;
        }
        if value == 42 {
            if sys::join_thread(id) != Ok(73) || SHARED.load(Ordering::Acquire) != value {
                return false;
            }
            continue;
        }
        let mut joined = false;
        for _ in 0..1000 {
            match sys::try_join_thread(id) {
                Ok(Some(73)) => {
                    joined = true;
                    break;
                }
                Ok(None) => sys::yield_now(),
                _ => return false,
            }
        }
        if !joined || SHARED.load(Ordering::Acquire) != value {
            return false;
        }
    }
    true
}

#[cfg(not(feature = "fault-test"))]
fn memory_test() -> bool {
    let Ok(profile_before) = sys::memory_profile() else { return false; };
    let (used, limit) = sys::memory_info();
    if used + 2 > limit || sys::set_memory_limit(used - 1).is_ok() {
        return false;
    }
    let _ = sys::memory_events();
    if sys::set_memory_limit(used + 2).is_err() {
        return false;
    }
    if sys::memory_events() & sys::MEMORY_PRESSURE == 0 {
        return false;
    }
    let Some(pages) = sys::map_anonymous(2) else {
        return false;
    };
    unsafe {
        pages.write_volatile(1);
        pages.add(4096).write_volatile(2);
    }
    if sys::spawn_thread(thread_entry, 0).is_ok()
        || sys::memory_events() & sys::MEMORY_ALLOCATION_FAILED == 0
    {
        return false;
    }
    if unsafe { sys::unmap(pages, 2) }.is_err() || sys::set_memory_limit(limit).is_err() {
        return false;
    }
    let Ok(profile_after) = sys::memory_profile() else { return false; };
    profile_after.current_pages == profile_before.current_pages
        && profile_after.peak_pages >= profile_after.current_pages
        && profile_after.allocated_pages >= profile_before.allocated_pages + 2
        && profile_after.released_pages >= profile_before.released_pages + 2
        && profile_after.failed_requests > profile_before.failed_requests
}

#[cfg(not(feature = "fault-test"))]
fn security_test() -> bool {
    if sys::video_init().is_ok() || sys::audit_next_sequence().is_ok()
        || sys::File::open("/private", sys::OpenMode::Read).is_ok()
        || unsafe { sys::raw_call(sys::RANDOM_BYTES, 0, 1) } != -1
    { return false; }
    let mut bytes = [0; 32];
    let has_rdrand = core::arch::x86_64::__cpuid(1).ecx & (1 << 30) != 0;
    let result = sys::random(&mut bytes);
    if has_rdrand { result.is_ok() && bytes.iter().any(|&b| b != 0) }
    else { result.is_err() && bytes == [0; 32] }
}

#[cfg(not(feature = "fault-test"))]
fn region_test() -> bool {
    let before = sys::memory_info();
    let Some(base) = sys::map_region(core::ptr::null_mut(), 1025, sys::MAP_READ | sys::MAP_WRITE)
    else { return false; };
    if sys::map_region(base, 1, sys::MAP_READ).is_some()
        || sys::map_region(core::ptr::null_mut(), 1, sys::MAP_READ | sys::MAP_WRITE | sys::MAP_EXECUTE).is_some()
    { return false; }
    unsafe {
        for (i, page) in [0, 511, 512, 1024].into_iter().enumerate() {
            let p = base.add(page * 4096);
            if p.read_volatile() != 0 { return false; }
            p.write_volatile(i as u8 + 1);
        }
        if sys::protect_region(base.add(512 * 4096), 1, sys::MAP_READ).is_err()
            || base.add(512 * 4096).read_volatile() != 3
            || sys::protect_region(base, 1, sys::MAP_READ | sys::MAP_WRITE | sys::MAP_EXECUTE).is_ok()
            || sys::unmap_region(base, 512).is_err()
            || sys::unmap_region(base.add(512 * 4096), 1).is_err()
            || sys::unmap_region(base.add(513 * 4096), 512).is_err()
        { return false; }
        let Some(reused) = sys::map_region(base, 1, sys::MAP_READ | sys::MAP_WRITE) else { return false; };
        if reused.read_volatile() != 0 || sys::unmap_region(reused, 1).is_err() { return false; }
    }
    sys::memory_info() == before
}

#[cfg(feature = "region-fault-test")]
fn region_fault() -> ! {
    let Some(page) = sys::map_region(core::ptr::null_mut(), 1, sys::MAP_READ | sys::MAP_WRITE)
    else { sys::exit(60); };
    unsafe {
        page.write_volatile(1);
        if sys::protect_region(page, 1, sys::MAP_READ).is_err() { sys::exit(60); }
        page.write_volatile(2); // The kernel must terminate this process.
    }
    sys::exit(61)
}

#[cfg(feature = "oom-test")]
fn exhaust_budget() -> ! {
    let (used, _) = sys::memory_info();
    if sys::set_memory_limit(used + 2).is_err() { sys::exit(62); }
    let Some(pages) = sys::map_region(core::ptr::null_mut(), 2, sys::MAP_READ | sys::MAP_WRITE)
    else { sys::exit(62); };
    unsafe {
        pages.write_volatile(1); // One data page and one page-table page.
        pages.add(4096).write_volatile(2); // Exceeds the process budget.
    }
    sys::exit(63)
}

#[cfg(feature = "storage-test")]
fn storage_test() -> u64 {
    const PATH: &str = "/Documents/Long native storage test.txt";
    fn directory_test() -> bool {
        let mut entry = sys::DirectoryEntry::empty();
        sys::directory_entry("/Many", 15, &mut entry) == Ok(true)
            && &entry.name[..entry.name_bytes as usize] == b"Item15"
            && sys::directory_entry("/Many", 16, &mut entry) == Ok(false)
    }
    fn verify() -> bool {
        let Ok(mut file) = sys::File::open(PATH, sys::OpenMode::Read) else {
            return false;
        };
        if file.size() != Ok(12000) || file.seek(9000).is_err() {
            return false;
        }
        let Some(mapped) = sys::map_file(&file, 3, 0) else {
            return false;
        };
        for offset in [0, 4095, 4096, 8191, 8192, 11999] {
            if unsafe { core::ptr::read_volatile(mapped.add(offset)) } != (offset % 251) as u8 {
                return false;
            }
        }
        if unsafe { core::ptr::read_volatile(mapped.add(12000)) } != 0
            || unsafe { sys::unmap(mapped as *mut u8, 3) }.is_err()
        {
            return false;
        }
        let mut tail = [0; 512];
        if file.read(&mut tail) != Ok(512)
            || tail
                .iter()
                .enumerate()
                .any(|(i, &b)| b != ((9000 + i) % 251) as u8)
        {
            return false;
        }
        if file.seek(0).is_err() {
            return false;
        }
        let mut buf = [0; 512];
        for offset in (0..12000).step_by(buf.len()) {
            let n = (12000 - offset).min(buf.len());
            if file.read(&mut buf[..n]) != Ok(n)
                || buf[..n]
                    .iter()
                    .enumerate()
                    .any(|(i, &b)| b != ((offset + i) % 251) as u8)
            {
                return false;
            }
        }
        file.read(&mut buf) == Ok(0) && file.close().is_ok()
    }
    if verify() {
        let mut entry = sys::DirectoryEntry::empty();
        if !directory_test() || sys::File::open(PATH, sys::OpenMode::CreateNew).is_ok()
            || sys::copy_file(PATH, PATH).is_ok()
            || sys::directory_entry("/Documents", 0, &mut entry) != Ok(true)
            || &entry.name[..entry.name_bytes as usize] != b"Long native storage test.txt"
            || entry.size != 12000
            || sys::directory_entry("/Documents", 1, &mut entry) != Ok(false)
        {
            return 34;
        }
        let _ = sys::write(b"ZIYOU native: persisted FAT32 file verified\n");
        return 0;
    }
    if sys::create_directory("/Documents").is_err() {
        return 30;
    }
    let Ok(mut file) = sys::File::open(PATH, sys::OpenMode::Write) else {
        return 31;
    };
    if sys::File::open(PATH, sys::OpenMode::Read).is_ok() {
        return 35;
    }
    let mut buf = [0; 512];
    for offset in (0..12000).step_by(buf.len()) {
        let n = (12000 - offset).min(buf.len());
        for (i, b) in buf[..n].iter_mut().enumerate() {
            *b = ((offset + i) % 251) as u8;
        }
        if file.write(&buf[..n]) != Ok(n) {
            return 32;
        }
    }
    if file.close().is_err() || !verify() {
        return 33;
    }
    if sys::create_directory("/Many").is_err() { return 37; }
    for index in 0..16 {
        let mut path = *b"/Many/Item00";
        path[10] = b'0' + index / 10;
        path[11] = b'0' + index % 10;
        let Ok(path) = core::str::from_utf8(&path) else { return 37; };
        if sys::create_directory(path).is_err() { return 37; }
    }
    if !directory_test() { return 38; }
    let _ = sys::write(b"ZIYOU native: FAT32 streaming write and read verified\n");
    0
}

#[cfg(feature = "crypto-test")]
fn crypto_test() -> u64 {
    fn run() -> Result<(), ()> {
        const PLAIN: &str = "/plain.bin";
        const SEALED: &str = "/sealed.bin";
        const OUTPUT: &str = "/output.bin";
        const WRONG: &str = "/wrong.bin";
        let mut key = [0; 32];
        sys::random(&mut key)?;
        let result = (|| {
            let mut file = sys::File::open(PLAIN, sys::OpenMode::CreateNew)?;
            let mut bytes = [0u8; 512];
            for offset in (0..9000).step_by(bytes.len()) {
                let n = (9000 - offset).min(bytes.len());
                for (i, byte) in bytes[..n].iter_mut().enumerate() { *byte = ((offset + i) % 251) as u8; }
                if file.write(&bytes[..n])? != n { return Err(()); }
            }
            file.close()?;
            sys::file_crypto::encrypt(PLAIN, SEALED, &key)?;
            if sys::file_crypto::decrypt(SEALED, WRONG, &[0; 32]).is_ok()
                || sys::File::open(WRONG, sys::OpenMode::Read).is_ok() { return Err(()); }
            sys::file_crypto::decrypt(SEALED, OUTPUT, &key)?;
            let mut file = sys::File::open(OUTPUT, sys::OpenMode::Read)?;
            if file.size()? != 9000 { return Err(()); }
            for offset in (0..9000).step_by(bytes.len()) {
                let n = (9000 - offset).min(bytes.len());
                if file.read(&mut bytes[..n])? != n || bytes[..n].iter().enumerate()
                    .any(|(i, &b)| b != ((offset + i) % 251) as u8) { return Err(()); }
            }
            file.close()?;
            for path in [PLAIN, SEALED, OUTPUT] { sys::remove_path(path)?; }
            Ok(())
        })();
        sys::file_crypto::clear_secret(&mut key);
        result
    }
    if run().is_ok() {
        let _ = sys::write(b"ZIYOU native: encrypted file round trip verified\n");
        0
    } else { 60 }
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
#[allow(unreachable_code)] // Fault-injection builds deliberately diverge.
extern "C" fn _start() -> ! {
    #[cfg(feature = "region-fault-test")]
    region_fault();
    #[cfg(feature = "oom-test")]
    exhaust_budget();
    #[cfg(all(not(feature = "fault-test"), not(feature = "syscall-policy-test")))]
    if !security_test() || !memory_test() || !region_test() || !thread_test() {
        sys::exit(40);
    }
    #[cfg(feature = "storage-test")]
    sys::exit(storage_test());
    #[cfg(feature = "crypto-test")]
    sys::exit(crypto_test());
    #[cfg(feature = "syscall-fuzz")]
    sys::exit(syscall_fuzz::run());
    #[cfg(feature = "inference-test")]
    sys::exit(inference_test());
    #[cfg(feature = "transformer-test")]
    sys::exit(transformer_test());
    #[cfg(feature = "real-model-test")]
    sys::exit(real_model::test());
    #[cfg(feature = "network-test")]
    sys::exit(network_test::run());
    #[cfg(not(any(feature = "storage-test", feature = "crypto-test", feature = "syscall-fuzz", feature = "syscall-policy-test", feature = "inference-test", feature = "transformer-test", feature = "real-model-test", feature = "network-test")))]
    {
        if cfg!(feature = "fault-test") {
            unsafe {
                core::arch::asm!("ud2", options(nomem, nostack));
            }
        }
        let message = b"Hello from a native Ziyou application.\n";
        let status = if sys::write(message) == Ok(message.len()) {
            0
        } else {
            1
        };
        sys::exit(status)
    }
    #[cfg(feature = "syscall-policy-test")]
    {
        if sys::ticks() != u64::MAX || sys::process_id() != 1 { sys::exit(62); }
        let message = b"ZIYOU native: syscall allowlist verified\n";
        if sys::write(message) != Ok(message.len()) { sys::exit(62); }
        sys::exit(0)
    }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    sys::exit(255)
}
