#![no_std]
#![no_main]
#![feature(alloc_error_handler)]

extern crate alloc;
use linked_list_allocator::LockedHeap;

#[global_allocator]
static HEAP: LockedHeap = LockedHeap::empty();

#[alloc_error_handler]
fn allocation_failed(_: core::alloc::Layout) -> ! { user::exit(102) }

mod render;
use aunivra_tiny_abi::{
    TICKS_PER_SECOND, entry, key as shortcut,
    user::{self, Args},
};
use render::{BAR, Rect, Renderer, SCREEN};
use zi_desktop::workspace::{DESKTOPS, HEIGHT, LAYOUT_BYTES, Layout, Tile, Viewport, WIDTH};
use zi_ui::*;
entry!(main);

struct ClipboardHistory {
    entries: [[u8; 1024]; 5],
    lengths: [usize; 5],
    count: usize,
}
impl ClipboardHistory {
    const fn new() -> Self { Self { entries: [[0; 1024]; 5], lengths: [0; 5], count: 0 } }
    fn remember(&mut self, text: &[u8]) {
        if text.is_empty() || self.count != 0 && &self.entries[0][..self.lengths[0]] == text { return; }
        self.entries.copy_within(0..4, 1); self.lengths.copy_within(0..4, 1);
        self.entries[0].fill(0); self.entries[0][..text.len()].copy_from_slice(text);
        self.lengths[0] = text.len(); self.count = (self.count + 1).min(5);
    }
    fn clear(&mut self) { *self = Self::new(); }
}

struct Window {
    id: usize,
    scroll_x: u16,
    scroll_y: u16,
    minimized: bool,
    frame: [u8; FRAME_SIZE],
    frame_len: usize,
    incoming: [u8; FRAME_SIZE],
    received: usize,
    keys: [u8; 64],
    key_len: usize,
}

impl Window {
    const fn empty() -> Self {
        Self {
            id: 0,
            scroll_x: 0,
            scroll_y: 0,
            minimized: false,
            frame: [0; FRAME_SIZE],
            frame_len: 0,
            incoming: [0; FRAME_SIZE],
            received: 0,
            keys: [0; 64],
            key_len: 0,
        }
    }
    fn enqueue(&mut self, bytes: &[u8]) {
        if self.key_len + bytes.len() <= self.keys.len() {
            self.keys[self.key_len..self.key_len + bytes.len()].copy_from_slice(bytes);
            self.key_len += bytes.len();
        }
    }
    fn poll(&mut self, clipboard: &mut [u8; 1024], clip_len: &mut usize, image: &mut Option<([u8; 37], usize)>,
        close_request: &mut Option<(u32, [u8; 16])>, terminal: &mut Option<([u8; 38], usize)>,
        allow_terminal: bool, history: &mut ClipboardHistory) -> bool {
        if self.key_len != 0 && user::send(self.id, self.keys[0]).is_ok() {
            self.keys.copy_within(1..self.key_len, 0);
            self.key_len -= 1;
        }
        let mut buf = [0; 512];
        // Drain a complete display list in one cycle so input can be delivered
        // promptly while an application redraws.
        for _ in 0..FRAME_SIZE.div_ceil(buf.len()) {
            let Ok(n) = user::receive(self.id, &mut buf) else { return false; };
            if n == 0 { return false; }
            if self.received + n > FRAME_SIZE {
                self.received = 0;
                return false;
            }
            self.incoming[self.received..self.received + n].copy_from_slice(&buf[..n]);
            self.received += n;
            if self.received < 2 { continue; }
            let len = u16::from_le_bytes([self.incoming[0], self.incoming[1]]) as usize;
            if !(2..=FRAME_SIZE).contains(&len) || self.received > len {
                self.received = 0;
            } else if self.received == len {
                if len >= 4 && len <= 41 && self.incoming[2] == 0xf9 {
                    if allow_terminal {
                        let mut path = [0; 38];
                        path[..len - 3].copy_from_slice(&self.incoming[3..len]);
                        *terminal = Some((path, len - 3));
                    }
                    self.received = 0; return false;
                }
                if len == 23 && self.incoming[2] == 0xfa {
                    let id = u32::from_le_bytes(self.incoming[3..7].try_into().unwrap());
                    let mut name = [0; 16]; name.copy_from_slice(&self.incoming[7..23]);
                    *close_request = Some((id, name)); self.received = 0; return false;
                }
                if len >= 3 && self.incoming[2] == 0xfb && len <= 40 {
                    let mut path = [0; 37];
                    path[..len - 3].copy_from_slice(&self.incoming[3..len]);
                    *image = Some((path, len - 3));
                    self.received = 0;
                    return false;
                }
                if len >= 3 && self.incoming[2] == 0xfe {
                    let n = (len - 3).min(clipboard.len());
                    history.remember(&self.incoming[3..3+n]);
                    clipboard.fill(0);
                    clipboard[..n].copy_from_slice(&self.incoming[3..3 + n]);
                    *clip_len = n;
                    self.received = 0;
                    return false;
                }
                self.frame[..len].copy_from_slice(&self.incoming[..len]);
                self.frame_len = len;
                self.received = 0;
                return true;
            }
        }
        false
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Move(usize, u16, u16),
    Resize(usize, u16, u16),
    Scroll(usize, bool, u16),
    Client(usize, u16, u16),
    Icon(usize, u16, u16),
}

#[derive(Clone, Copy)]
enum Target { Desktop, App(usize), Window(usize) }

#[derive(Clone, Copy)]
struct Context { target: Target, x: u16, y: u16 }

#[derive(Clone, Copy)]
enum Action {
    Open(usize), Pin(usize), Move(usize), Maximize(usize), Minimize(usize), Close(usize),
    Search, ShowDesktop, NextDesktop, Settings, Lock, Clipboard, Screenshot(bool),
}

struct Desktop {
    buffers: *mut u8,
    windows: [Window; APP_COUNT],
    order: [usize; APP_COUNT],
    menu: bool,
    searching: bool,
    query: [u8; 24],
    query_len: usize,
    search_index: usize,
    context: Option<Context>,
    quick: bool,
    clipboard_panel: bool,
    clipboard: [u8; 1024],
    clip_len: usize,
    clip_history: ClipboardHistory,
    clip_selected: usize,
    paste: Option<(usize, usize)>,
    lock: SessionLock,
    capture: CaptureMode,
    capture_heap: bool,
    hide_cursor: bool,
    image_request: Option<([u8; 37], usize)>,
    close_request: Option<(u32, [u8; 16])>,
    terminal_request: Option<([u8; 38], usize)>,
    cpu_percent: u8,
    ram_percent: u8,
    image: Option<zi_desktop::png::Image>,
    image_name: [u8; 37],
    image_name_len: usize,
    hidden: u8,
    workspace: u8,
    layout: Layout,
    mouse: (u16, u16),
    buttons: u8,
    drag: Option<Drag>,
    drag_dirty: bool,
    last_title: Option<(usize, u32)>,
    prefs: [u8; PREF_BYTES],
    notice: &'static [u8],
    notice_until: u32,
    time: [u8; 8],
}

static mut STATE: Desktop = Desktop {
    buffers: core::ptr::null_mut(),
    windows: [const { Window::empty() }; APP_COUNT],
    order: [0, 1, 2, 3, 4, 5, 6],
    menu: false,
    searching: false,
    query: [0; 24],
    query_len: 0,
    search_index: 0,
    context: None,
    quick: false,
    clipboard_panel: false,
    clipboard: [0; 1024],
    clip_len: 0,
    clip_history: ClipboardHistory::new(),
    clip_selected: 0,
    paste: None,
    lock: SessionLock::new(),
    capture: CaptureMode::Off,
    capture_heap: false,
    hide_cursor: false,
    image_request: None,
    close_request: None,
    terminal_request: None,
    cpu_percent: 0,
    ram_percent: 0,
    image: None,
    image_name: [0; 37],
    image_name_len: 0,
    hidden: 0,
    workspace: 0,
    layout: Layout::new(),
    mouse: (320, 240),
    buttons: 0,
    drag: None,
    drag_dirty: false,
    last_title: None,
    prefs: [1, 0, 0, 0, 0, 0, 0, 0],
    notice: b"",
    notice_until: 0,
    time: *b"00:00:00",
};

// Compose all changes from one input cycle before presenting a single frame.
fn damage(pending: &mut Option<Rect>, rect: Rect) {
    *pending = Some(pending.map_or(rect, |old| old.union(rect)));
}

fn palette_colors(prefs: [u8; PREF_BYTES]) -> [(u8, u8, u8); 16] {
    let mut colors = [
        (0, 0, 0),
        (82, 79, 75),
        (135, 130, 124),
        (198, 194, 186),
        (230, 227, 220),
        (255, 255, 255),
        (75, 75, 75),
        (132, 67, 34),
        (198, 120, 66),
        (48, 77, 79),
        (38, 60, 103),
        (76, 140, 193),
        (180, 45, 38),
        (52, 154, 73),
        (230, 186, 70),
        (110, 104, 95),
    ];
    if prefs[1] != 0 {
        colors[DESKTOP as usize] = (64, 73, 94);
    }
    if prefs[DARK] != 0 {
        colors[BLACK as usize] = (235, 235, 235);
        colors[SHADOW as usize] = (23, 23, 23);
        colors[BORDER as usize] = (65, 65, 65);
        colors[FACE as usize] = (52, 52, 52);
        colors[LIGHT as usize] = (79, 79, 79);
        colors[WHITE as usize] = (255, 255, 255);
        colors[MUTED as usize] = (192, 192, 192);
        colors[TITLE as usize] = (83, 62, 40);
        colors[SELECT as usize] = (35, 51, 86);
    }
    if prefs[2] != 0 {
        colors[BLACK as usize] = (0, 0, 0);
        colors[SHADOW as usize] = (45, 45, 45);
        colors[BORDER as usize] = (75, 75, 75);
        colors[FACE as usize] = (255, 255, 255);
        colors[LIGHT as usize] = (255, 255, 255);
        colors[WHITE as usize] = (255, 255, 255);
        colors[MUTED as usize] = (0, 0, 0);
        colors[TITLE as usize] = (0, 0, 0);
        colors[DESKTOP as usize] = (0, 0, 0);
        colors[SELECT as usize] = (0, 0, 0);
    }
    colors
}

fn palette(prefs: [u8; PREF_BYTES]) {
    for (i, (r, g, b)) in palette_colors(prefs).into_iter().enumerate() {
        let _ = user::palette(i as u8, r, g, b);
    }
}

include!("session.rs");
include!("desktop_main.rs");
