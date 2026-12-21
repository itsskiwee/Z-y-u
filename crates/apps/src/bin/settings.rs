#![no_std]
#![no_main]
use aunivra_tiny_abi::{
    entry,
    user::{self, Args},
};
use zi_ui::*;
entry!(main);

fn main(_: Args) -> u8 {
    let mut prefs = preferences(&[]);
    let mut desktop_page = false;
    let mut failed = false;
    loop {
        let mut stored = [0; PREF_BYTES];
        if let Ok(n) = user::read(b"data/prefs", &mut stored) { prefs = preferences(&stored[..n]); }
        let mut c = Canvas::new();
        if desktop_page {
            c.text(12, 8, BLACK, b"Desktop controls");
            for (row, (flag, label)) in [
                (DARK, b"Dark mode" as &[u8]), (AUTO_HIDE, b"Hide taskbar"),
                (RESOURCE, b"CPU and RAM indicator"), (MINIMAL, b"Minimal desktop effects"),
            ].into_iter().enumerate() {
                let y = 32 + row as u16 * 27;
                c.bevel(12, y, 18, 18, true);
                if prefs[flag] != 0 { c.text(17, y + 1, BLACK, b"x"); }
                c.text(38, y + 1, BLACK, label);
            }
            c.button(12, 148, 96, b"Back");
        } else {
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
        c.button(12, 148, 96, b"More");
        }
        if failed { c.text(118, 150, RED, b"Save failed"); }
        c.present();
        let input = event();
        if desktop_page {
            let flag = match input {
                Some(Event::Click(x, y)) if x < 280 && (32..140).contains(&y) =>
                    [DARK, AUTO_HIDE, RESOURCE, MINIMAL].get(((y - 32) / 27) as usize).copied(),
                Some(Event::Key(k @ b'1'..=b'4')) => Some([DARK, AUTO_HIDE, RESOURCE, MINIMAL][(k - b'1') as usize]),
                Some(Event::Click(_, y)) if (148..173).contains(&y) => { desktop_page = false; None }
                Some(Event::Key(27)) => { desktop_page = false; None }
                _ => None,
            };
            if let Some(flag) = flag {
                prefs[flag] ^= 1;
                failed = user::save(b"data/prefs", &prefs).is_err();
            }
            continue;
        }
        match input {
            Some(Event::Click(x, y)) if (32..56).contains(&y) && x < 270 => prefs[0] ^= 1,
            Some(Event::Click(x, y)) if (88..113).contains(&y) && (12..194).contains(&x) => {
                prefs[1] = if x < 103 { 0 } else { 1 };
            }
            Some(Event::Click(x, y)) if (121..144).contains(&y) && x < 200 => prefs[2] ^= 1,
            Some(Event::Key(b'1')) => prefs[0] ^= 1,
            Some(Event::Key(b'2')) => prefs[1] = (prefs[1] + 1) % 2,
            Some(Event::Key(b'3')) => prefs[2] ^= 1,
            Some(Event::Click(_, y)) if (148..173).contains(&y) => { desktop_page = true; continue; }
            Some(Event::Key(b'4')) => { desktop_page = true; continue; }
            _ => continue,
        }
        failed = user::save(b"data/prefs", &prefs).is_err();
    }
}
