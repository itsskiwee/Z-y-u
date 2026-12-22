#![no_std]
#![no_main]
use aunivra_tiny_abi::{
    entry,
    user::{self, Args},
};
use zi_ui::*;
use zi_apps::settings_data as settings;
entry!(main);

fn main(_: Args) -> u8 {
    let mut prefs = preferences(&[]);
    let mut desktop_page = false;
    let mut extra = 0;
    let mut startup = { let mut b = [0;1]; if user::read(b"data/zi-startup", &mut b) == Ok(1) { settings::startup_mask(b[0]) } else { 0 } };
    let mut message: &[u8] = b"";
    let mut confirm_import = false;
    let mut failed = false;
    let mut devices = [zi_apps::hardware::EMPTY; 64];
    let mut device_count = 0;
    let mut truncated = false;
    let mut device_page = 0usize;
    let mut log_page = 0usize;
    loop {
        let mut stored = [0; PREF_BYTES];
        if let Ok(n) = user::read(b"data/prefs", &mut stored) { prefs = preferences(&stored[..n]); }
        let mut c = Canvas::new();
        if extra == 4 {
            c.text(12, 6, BLACK, b"System log");
            c.text(12, 26, MUTED, b"Recent kernel events, newest first");
            for row in 0..6 {
                let mut entry = aunivra_tiny_abi::LogEntry::default();
                if user::log_entry(log_page * 6 + row, &mut entry) != Ok(true) { break; }
                let y = 48 + row as u16 * 20;
                let label: &[u8] = match entry.kind {
                    aunivra_tiny_abi::LOG_BOOT => b"Boot", aunivra_tiny_abi::LOG_START => b"Start",
                    aunivra_tiny_abi::LOG_EXIT => b"Exit", aunivra_tiny_abi::LOG_FAULT => b"Fault", _ => b"Event",
                };
                c.text(12, y, BLACK, label);
                let n = entry.name.iter().position(|&b| b == 0).unwrap_or(16).min(16);
                c.text(64, y, BLACK, &entry.name[..n]);
                let mut digits = [0; 10];
                c.text(200, y, MUTED, decimal(entry.ticks / aunivra_tiny_abi::TICKS_PER_SECOND, &mut digits));
                let mut detail = [0; 10];
                c.text(254, y, MUTED, decimal(entry.detail, &mut detail));
            }
            c.button(12, 175, 80, b"Back"); c.button(106, 175, 80, b"Prev"); c.button(200, 175, 80, b"Next");
            c.present();
            match event() {
                Some(Event::Key(27)) | Some(Event::Click(12..=92, 175..=200)) => extra = 0,
                Some(Event::Key(0x82)) | Some(Event::Click(106..=186, 175..=200)) => log_page = log_page.saturating_sub(1),
                Some(Event::Key(0x83)) | Some(Event::Click(200..=280, 175..=200)) => {
                    let mut entry = aunivra_tiny_abi::LogEntry::default();
                    if user::log_entry((log_page + 1) * 6, &mut entry) == Ok(true) { log_page += 1; }
                }
                _ => {}
            }
            continue;
        }
        if extra == 3 {
            c.text(12, 6, BLACK, b"Hardware information");
            let cpu = zi_apps::hardware::cpu_name();
            c.text(12, 28, MUTED, &cpu[..35]);
            c.text(12, 44, MUTED, &cpu[35..]);
            c.text(12, 62, BLACK, b"Free KiB");
            let mut digits = [0; 10];
            c.text(92, 62, BLACK, decimal(user::free_pages().saturating_mul(4), &mut digits));
            c.text(12, 82, BLACK, b"PCI bus 0  BDF  Vendor Device Class");
            for (i, d) in devices.iter().take(device_count).skip(device_page * 4).take(4).enumerate() {
                let y = 99 + i as u16 * 17;
                c.text(12, y, BLACK, &zi_apps::hardware::hex16(u16::from(d.bdf)));
                c.text(72, y, BLACK, &zi_apps::hardware::hex16(d.vendor));
                c.text(128, y, BLACK, &zi_apps::hardware::hex16(d.device));
                c.text(184, y, BLACK, &zi_apps::hardware::hex16(d.class));
            }
            if truncated { c.text(228, 150, RED, b"Limited"); }
            c.button(12, 175, 80, b"Back");
            c.button(106, 175, 80, b"Prev");
            c.button(200, 175, 80, b"Next");
            c.present();
            match event() {
                Some(Event::Key(27)) | Some(Event::Click(12..=92, 175..=200)) => extra = 0,
                Some(Event::Key(0x82)) | Some(Event::Click(106..=186, 175..=200)) => device_page = device_page.saturating_sub(1),
                Some(Event::Key(0x83)) | Some(Event::Click(200..=280, 175..=200)) => {
                    if (device_page + 1) * 4 < device_count { device_page += 1; }
                }
                _ => {}
            }
            continue;
        }
        if extra == 1 {
            c.text(12, 6, BLACK, b"Startup applications");
            for (i, name) in APP_NAMES.iter().enumerate() {
                let y = 27 + i as u16 * 20;
                c.bevel(12, y, 17, 17, true);
                if startup & (1 << i) != 0 { c.text(17, y, BLACK, b"x"); }
                c.text(36, y, BLACK, name);
            }
            c.button(204, 148, 88, b"Back");
            if !message.is_empty() { c.text(12, 160, RED, message); }
            c.present();
            let toggle = match event() {
                Some(Event::Key(27)) | Some(Event::Click(204..=292, 148..=173)) => { extra = 0; message = b""; None }
                Some(Event::Key(k @ b'1'..=b'7')) => Some((k-b'1') as usize),
                Some(Event::Click(x, y)) if x < 190 && (27..167).contains(&y) => Some(usize::from((y-27)/20)),
                _ => None,
            };
            if let Some(i) = toggle.filter(|i| *i < APP_COUNT) {
                let next = startup ^ (1 << i);
                if user::save(b"data/zi-startup", &[next]).is_ok() { startup = next; message = b""; }
                else { message = b"Save failed"; }
            }
            continue;
        }
        if extra == 2 {
            c.text(12, 8, BLACK, b"Settings backup");
            c.text(12, 34, MUTED, b"Preferences and startup apps");
            if confirm_import {
                c.text(12, 66, BLACK, b"Apply saved settings?");
                c.button(12, 96, 88, b"Apply"); c.button(106, 96, 88, b"Cancel");
            } else {
                c.button(12, 64, 88, b"Export"); c.button(106, 64, 88, b"Import");
                c.button(12, 112, 88, b"Back");
            }
            c.text(12, 150, if failed { RED } else { MUTED }, message); c.present();
            match event() {
                Some(Event::Key(27)) if confirm_import => confirm_import = false,
                Some(Event::Key(27)) => { extra = 0; message = b""; }
                Some(Event::Key(b'e' | b'E')) | Some(Event::Click(12..=100, 64..=89)) if !confirm_import => {
                    failed = user::save(b"data/zi-settings-backup", &settings::backup(prefs, startup)).is_err();
                    message = if failed { b"Export failed" } else { b"Backup saved" };
                }
                Some(Event::Key(b'i' | b'I')) | Some(Event::Click(106..=194, 64..=89)) if !confirm_import => {
                    confirm_import = true; message = b"";
                }
                Some(Event::Click(12..=100, 112..=137)) if !confirm_import => { extra = 0; message = b""; }
                Some(Event::Key(b'n' | b'N')) | Some(Event::Click(106..=194, 96..=121)) if confirm_import => confirm_import = false,
                Some(Event::Key(b'\n' | b'y' | b'Y')) | Some(Event::Click(12..=100, 96..=121)) if confirm_import => {
                    confirm_import = false;
                    let mut bytes = [0;settings::BACKUP_BYTES];
                    let restored = user::read(b"data/zi-settings-backup", &mut bytes).ok()
                        .filter(|n| *n == bytes.len()).and_then(|_| settings::restore(&bytes));
                    if let Some((new_prefs, new_startup)) = restored {
                        let a = user::save(b"data/zi-startup", &[new_startup]);
                        if a.is_ok() { startup = new_startup; }
                        let b = user::save(b"data/prefs", &new_prefs);
                        failed = a.is_err() || b.is_err();
                        if b.is_ok() { prefs = new_prefs; }
                        message = if failed { b"Import incomplete. Check settings." } else { b"Settings restored" };
                    } else { failed = true; message = b"Backup missing or invalid"; }
                }
                _ => {}
            }
            continue;
        }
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
            c.button(12, 148, 88, b"Back");
            c.button(106, 148, 90, b"Startup");
            c.button(202, 148, 90, b"Backup");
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
        c.button(116, 148, 120, b"Hardware");
        c.button(240, 148, 64, b"Log");
        }
        if failed { c.text(118, 150, RED, b"Save failed"); }
        c.present();
        let input = event();
        if desktop_page {
            let flag = match input {
                Some(Event::Click(x, y)) if x < 280 && (32..140).contains(&y) =>
                    [DARK, AUTO_HIDE, RESOURCE, MINIMAL].get(((y - 32) / 27) as usize).copied(),
                Some(Event::Key(k @ b'1'..=b'4')) => Some([DARK, AUTO_HIDE, RESOURCE, MINIMAL][(k - b'1') as usize]),
                Some(Event::Click(x, y)) if (148..173).contains(&y) && x >= 202 => { extra = 2; failed = false; message = b""; None }
                Some(Event::Click(x, y)) if (148..173).contains(&y) && x >= 106 => { extra = 1; message = b""; None }
                Some(Event::Key(b's' | b'S')) => { extra = 1; message = b""; None }
                Some(Event::Key(b'b' | b'B')) => { extra = 2; failed = false; message = b""; None }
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
            Some(Event::Key(b'l' | b'L')) | Some(Event::Click(240..=304, 148..=173)) => {
                log_page = 0; extra = 4; continue;
            }
            Some(Event::Key(b'h' | b'H')) | Some(Event::Click(116..=236, 148..=173)) => {
                (device_count, truncated) = zi_apps::hardware::devices(&mut devices);
                device_page = 0; extra = 3; continue;
            }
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
