#![no_std]
#![no_main]
use aunivra_tiny_abi::{
    entry,
    user::{self, Args},
};
use zi_ui::*;
entry!(main);

fn main(_: Args) -> u8 {
    let mut prefs = [1, 0, 0];
    let mut stored = [1, 0, 0];
    if matches!(user::read(b"data/prefs", &mut stored), Ok(2 | 3)) {
        prefs = stored;
    }
    loop {
        let mut c = Canvas::new();
        c.text(12, 8, BLACK, b"Desktop settings");
        c.bevel(12, 34, 18, 18, true);
        if prefs[0] != 0 {
            c.text(17, 35, BLACK, b"x");
        }
        c.text(38, 35, BLACK, b"Show seconds on taskbar");
        c.text(12, 66, BLACK, b"Desktop color");
        c.button(12, 88, 88, b"Teal");
        c.button(106, 88, 88, b"Slate");
        c.text(
            204,
            92,
            MUTED,
            if prefs[1] == 0 { b"Teal" } else { b"Slate" },
        );
        c.bevel(12, 123, 18, 18, true);
        if prefs[2] != 0 {
            c.text(17, 124, BLACK, b"x");
        }
        c.text(38, 124, BLACK, b"High contrast (3)");
        c.present();
        match event() {
            Some(Event::Click(x, y)) if (32..56).contains(&y) && x < 270 => prefs[0] ^= 1,
            Some(Event::Click(x, y)) if (88..113).contains(&y) && (12..194).contains(&x) => {
                prefs[1] = if x < 103 { 0 } else { 1 };
            }
            Some(Event::Click(x, y)) if (121..144).contains(&y) && x < 200 => prefs[2] ^= 1,
            Some(Event::Key(b'1')) => prefs[0] ^= 1,
            Some(Event::Key(b'2')) => prefs[1] = (prefs[1] + 1) % 2,
            Some(Event::Key(b'3')) => prefs[2] ^= 1,
            _ => continue,
        }
        let _ = user::save(b"data/prefs", &prefs);
    }
}
