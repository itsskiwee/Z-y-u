//! Host-side memory measurements for representative Zìyóu components.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    mem::{size_of, size_of_val},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};
use zi_apps::{archive::Writer, file_store::Name};
use zi_browser::{body::Body, page::Page};
use zi_native_kernel::{
    elf::{Image, USER_BASE},
    frames::Frames,
};

struct TrackingAllocator;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn account_add(bytes: usize) {
    let live = LIVE.fetch_add(bytes, Relaxed) + bytes;
    PEAK.fetch_max(live, Relaxed);
}

unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            account_add(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe {
            System.dealloc(p, layout);
        }
        LIVE.fetch_sub(layout.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let result = unsafe { System.realloc(p, layout, size) };
        if !result.is_null() {
            LIVE.fetch_sub(layout.size(), Relaxed);
            account_add(size);
        }
        result
    }
}
#[global_allocator]
static ALLOCATOR: TrackingAllocator = TrackingAllocator;

fn measure(name: &str, iterations: usize, workspace: usize, mut action: impl FnMut()) {
    let baseline = LIVE.load(Relaxed);
    PEAK.store(baseline, Relaxed);
    let start = Instant::now();
    for _ in 0..iterations {
        action();
    }
    let elapsed = start.elapsed().as_nanos();
    let peak = PEAK.load(Relaxed).saturating_sub(baseline);
    println!("{name},{iterations},{elapsed},{peak},{workspace}");
}

fn main() {
    println!("workload,iterations,elapsed_ns,peak_heap_delta_bytes,explicit_workspace_bytes");
    let mut frames = Frames::<128>::new();
    frames.add_region(0x100000, 4096 * 4096);
    measure("physical_frames", 10_000, size_of::<Frames<128>>(), || {
        let address = black_box(frames.allocate(16, 4)).unwrap();
        assert!(frames.release(address, 16));
    });
    eprintln!(
        "Frame workload peak: {} physical pages",
        frames.stats().peak_allocated
    );

    let mut elf = [0u8; 512];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    elf[16..18].copy_from_slice(&2u16.to_le_bytes());
    elf[18..20].copy_from_slice(&62u16.to_le_bytes());
    elf[20..24].copy_from_slice(&1u32.to_le_bytes());
    elf[24..32].copy_from_slice(&USER_BASE.to_le_bytes());
    elf[32..40].copy_from_slice(&64u64.to_le_bytes());
    elf[52..54].copy_from_slice(&64u16.to_le_bytes());
    elf[54..56].copy_from_slice(&56u16.to_le_bytes());
    elf[56..58].copy_from_slice(&1u16.to_le_bytes());
    elf[64..68].copy_from_slice(&1u32.to_le_bytes());
    elf[68..72].copy_from_slice(&5u32.to_le_bytes());
    elf[80..88].copy_from_slice(&USER_BASE.to_le_bytes());
    elf[96..104].copy_from_slice(&16u64.to_le_bytes());
    elf[104..112].copy_from_slice(&4096u64.to_le_bytes());
    measure("elf_validation", 100_000, size_of_val(&elf), || {
        black_box(Image::parse(black_box(&elf)).unwrap());
    });

    let input = [b'a'; 2048];
    let mut output = [0; 4096];
    measure(
        "zip_write_extract",
        1_000,
        input.len() + output.len() + 4096,
        || {
            let mut writer = Writer::new(&mut output);
            writer
                .add(Name::new(b"sample.txt").unwrap(), black_box(&input))
                .unwrap();
            let n = writer.finish().unwrap();
            let mut decoded = [0; 4096];
            black_box(
                zi_apps::archive::entry(&output[..n], 0)
                    .unwrap()
                    .extract(&mut decoded)
                    .unwrap(),
            );
        },
    );

    let html = b"<p>Hello <a href='/next'>world</a></p>".repeat(128);
    measure("browser_page", 1_000, html.len(), || {
        black_box(Page::plain(black_box(&html), true));
    });
    measure("http_body", 1_000, html.len(), || {
        let mut body = Body::new(true, Some(html.len()), false).unwrap();
        body.push(black_box(&html)).unwrap();
        black_box(body.finish().unwrap());
    });
}
