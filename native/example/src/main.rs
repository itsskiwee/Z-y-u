#![no_std]
#![no_main]

use core::panic::PanicInfo;
use core::sync::atomic::{AtomicU64, Ordering};
use ziy_native_sdk as sys;

static SHARED: AtomicU64 = AtomicU64::new(0);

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
extern "C" fn thread_entry(argument: u64) -> ! {
    if sys::process_id() != 1 || sys::thread_id() != 2 {
        sys::exit_thread(1);
    }
    SHARED.store(argument, Ordering::Release);
    sys::yield_now();
    sys::exit_thread(73)
}
fn thread_test() -> bool {
    for value in [41, 42] {
        SHARED.store(0, Ordering::Relaxed);
        let Ok(id) = sys::spawn_thread(thread_entry, value) else {
            return false;
        };
        if id != 2 || sys::spawn_thread(thread_entry, value).is_ok() {
            return false;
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

fn memory_test() -> bool {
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
    true
}

#[cfg(feature = "storage-test")]
fn storage_test() -> u64 {
    const PATH: &str = "/Documents/Long native storage test.txt";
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
        if sys::directory_entry("/Documents", 0, &mut entry) != Ok(true)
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
    let _ = sys::write(b"ZIYOU native: FAT32 streaming write and read verified\n");
    0
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
extern "C" fn _start() -> ! {
    #[cfg(not(feature = "fault-test"))]
    if !memory_test() || !thread_test() {
        sys::exit(40);
    }
    #[cfg(feature = "storage-test")]
    sys::exit(storage_test());
    #[cfg(feature = "inference-test")]
    sys::exit(inference_test());
    #[cfg(not(any(feature = "storage-test", feature = "inference-test")))]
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
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    sys::exit(255)
}
