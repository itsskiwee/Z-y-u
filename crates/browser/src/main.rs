#![no_std]
#![no_main]
#![feature(alloc_error_handler)]
extern crate alloc;
mod crypto;
mod http;
mod net;
use zi_browser::page;

use alloc::string::String;
use aunivra_tiny_abi::{
    entry, key as shortcut,
    user::{self, Args},
};
use linked_list_allocator::LockedHeap;
use zi_ui::*;
entry!(main);

#[global_allocator]
static HEAP: LockedHeap = LockedHeap::empty();
#[alloc_error_handler]
fn allocation_failed(_: core::alloc::Layout) -> ! {
    user::exit(102)
}

struct Browser {
    address: [u8; 512],
    len: usize,
    selected: bool,
    current: String,
    page: page::Page,
    first: usize,
    link_focus: Option<usize>,
    status: &'static [u8],
}

impl Browser {
    fn new() -> Self {
        let mut address = [0; 512];
        let initial = b"https://example.com/";
        address[..initial.len()].copy_from_slice(initial);
        Self {
            address,
            len: initial.len(),
            selected: true,
            current: String::new(),
            page: page::Page::plain(b"Enter an HTTPS address and press Go.", false),
            first: 0,
            link_focus: None,
            status: b"Ready",
        }
    }
    fn draw(&self) {
        let mut c = Canvas::new();
        c.bevel(8, 6, 352, 27, true);
        let start = self.len.saturating_sub(42);
        if self.selected {
            c.fill(12, 10, 344, 19, SELECT);
        }
        c.text(
            14,
            11,
            if self.selected { WHITE } else { BLACK },
            &self.address[start..self.len],
        );
        c.button(366, 7, 84, b"Go");
        c.text(10, 38, MUTED, self.status);
        c.bevel(8, 59, 444, 241, true);
        for (row, line) in self
            .page
            .lines
            .iter()
            .skip(self.first)
            .take(page::ROWS)
            .enumerate()
        {
            let focused = self.link_focus.is_some_and(|i| i == self.first + row);
            if focused {
                c.fill(12, 63 + row as u16 * 18, 418, 18, SELECT);
            }
            c.text(
                14,
                64 + row as u16 * 18,
                if focused { WHITE } else if line.link.is_empty() { BLACK } else { SELECT },
                &line.text[..line.len],
            );
        }
        c.button(432, 64, 17, b"^");
        c.button(432, 270, 17, b"v");
        c.present();
    }
    fn go(&mut self, url: &str) {
        self.status = b"Connecting...";
        self.selected = false;
        self.link_focus = None;
        self.draw();
        match http::load(url) {
            Ok((address, page, truncated)) => {
                self.current = address;
                self.len = self.current.len().min(self.address.len());
                self.address[..self.len].copy_from_slice(&self.current.as_bytes()[..self.len]);
                self.page = page;
                self.first = 0;
                self.status = if truncated { b"HTTPS verified (partial)" } else { b"HTTPS verified" };
            }
            Err(message) => {
                self.status = message;
            }
        }
    }
    fn navigate(&mut self) {
        if let Ok(url) = core::str::from_utf8(&self.address[..self.len]) {
            let mut buf = [0; 512];
            let n = url.len();
            buf[..n].copy_from_slice(url.as_bytes());
            if let Ok(url) = core::str::from_utf8(&buf[..n]) {
                self.go(url);
            }
        }
    }
    fn key(&mut self, key: u8) {
        match key {
            12 => { self.selected = true; self.link_focus = None; } // Ctrl+L
            shortcut::SELECT_ALL => { self.selected = true; self.link_focus = None; }
            shortcut::COPY | shortcut::CUT if self.selected => {
                copy_text(&self.address[..self.len]);
                if key == shortcut::CUT { self.len = 0; self.selected = false; }
            }
            0x89 | 0x8a => { // Ctrl+J and Ctrl+K move between links.
                if let Some(i) = self.page.next_link(self.link_focus, self.first, key == 0x89) {
                    self.selected = false;
                    self.link_focus = Some(i);
                    if i < self.first { self.first = i; }
                    if i >= self.first + page::ROWS { self.first = i + 1 - page::ROWS; }
                }
            }
            b'\n' => {
                if let Some(i) = self.link_focus {
                    if let Ok(next) = http::follow(&self.current, &self.page.lines[i].link) {
                        self.go(&next);
                    }
                } else {
                    self.navigate();
                }
            }
            0x80 => { self.link_focus = None; self.first = self.first.saturating_sub(1); }
            0x81 => {
                self.link_focus = None;
                self.first = (self.first + 1).min(self.page.lines.len().saturating_sub(page::ROWS))
            }
            8 => {
                self.link_focus = None;
                if self.selected {
                    self.len = 0;
                    self.selected = false;
                } else {
                    self.len = self.len.saturating_sub(1);
                }
            }
            b if (33..=126).contains(&b) => {
                self.link_focus = None;
                if self.selected {
                    self.len = 0;
                    self.selected = false;
                }
                if self.len < self.address.len() {
                    self.address[self.len] = b;
                    self.len += 1;
                }
            }
            _ => {}
        }
    }
    fn click(&mut self, x: u16, y: u16) {
        if y < 35 {
            if x >= 365 {
                self.navigate();
            } else {
                self.selected = true;
            }
        } else if x >= 430 && y >= 60 {
            if y < 165 {
                self.key(0x80);
            } else {
                self.key(0x81);
            }
        } else if y >= 64 {
            let row = self.first + ((y - 64) / 18) as usize;
            if let Some(line) = self.page.lines.get(row)
                && !line.link.is_empty()
                && let Ok(next) = http::follow(&self.current, &line.link)
            {
                self.go(&next);
            }
        }
    }
}

fn main(_: Args) -> u8 {
    let Ok(base) = (unsafe { user::pages(256) }) else {
        return 1;
    };
    unsafe {
        HEAP.lock().init(base, 256 * 4096);
    }
    let mut b = Browser::new();
    loop {
        b.draw();
        match event() {
            Some(Event::Key(k)) => b.key(k),
            Some(Event::Paste(k)) if (33..=126).contains(&k) => b.key(k),
            Some(Event::Click(x, y)) => b.click(x, y),
            _ => {}
        }
    }
}
