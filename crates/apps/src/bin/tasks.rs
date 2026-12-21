#![no_std]
#![no_main]
use aunivra_tiny_abi::{TICKS_PER_SECOND, TaskInfo, entry, user::{self, Args}};
use zi_ui::*;
entry!(main);

fn main(_: Args) -> u8 {
    let mut tasks = [TaskInfo::default(); 32];
    let mut count = 0;
    let mut selected = 0usize;
    let mut first = 0usize;
    let mut confirm: Option<TaskInfo> = None;
    let mut status: &[u8] = b"";
    let mut previous = u32::MAX;
    let mut sampled = 0u32;
    let mut free = 0;
    let mut dirty = true;
    loop {
        let now = user::ticks();
        if dirty || now.wrapping_sub(sampled) >= TICKS_PER_SECOND {
            sampled = now; count = 0;
            let mut fingerprint = 0u32;
            for i in 0..32 {
                let mut info = TaskInfo::default();
                match user::task(i, &mut info) {
                    Ok(true) => {
                        fingerprint = fingerprint.wrapping_mul(31).wrapping_add(info.pages * 31 + info.state + info.id);
                        if count < tasks.len() { tasks[count] = info; count += 1; }
                    }
                    Ok(false) => {}
                    Err(_) => break,
                }
            }
            free = user::free_pages(); fingerprint = fingerprint.wrapping_add(free);
            if fingerprint != previous { dirty = true; previous = fingerprint; }
            selected = selected.min(count.saturating_sub(1));
            first = first.min(selected);
            if selected >= first + 8 { first = selected - 7; }
        }
        if let Some(event) = try_event() {
            dirty = true;
            match (confirm, event) {
                (Some(task), Event::Key(b'\n')) => {
                    close_task(&task); confirm = None; status = b"Close requested";
                }
                (Some(task), Event::Click(x, y)) if (70..96).contains(&y) => {
                    if x < 105 { close_task(&task); status = b"Close requested"; }
                    confirm = None;
                }
                (Some(_), Event::Key(27)) => confirm = None,
                (None, Event::Key(0x80)) => selected = selected.saturating_sub(1),
                (None, Event::Key(0x81)) => selected = (selected + 1).min(count.saturating_sub(1)),
                (None, Event::Click(_, y)) if (40..208).contains(&y) => {
                    selected = (first + usize::from((y - 40) / 21)).min(count.saturating_sub(1));
                }
                (None, Event::Key(b'\n' | 0x84)) | (None, Event::Click(_, 244..=268)) => {
                    if count > 0 && tasks[selected].id != 0 { confirm = Some(tasks[selected]); }
                    else { status = b"System desktop cannot be closed"; }
                }
                _ => {}
            }
        }
        if dirty {
            let mut c = Canvas::new();
            if let Some(task) = confirm {
                c.text(12, 12, BLACK, b"Force close this task?");
                let n = task.name.iter().position(|&b| b == 0).unwrap_or(16);
                c.text(12, 38, BLACK, &task.name[..n]);
                c.button(12, 70, 88, b"Close"); c.button(108, 70, 88, b"Cancel");
            } else {
                c.bevel(8, 8, 336, 28, true);
                c.text(14, 14, BLACK, b"Task             KiB  State");
                for (row, t) in tasks[..count].iter().enumerate().skip(first).take(8) {
                    let y = 40 + (row - first) as u16 * 21;
                    if row == selected { c.fill(11, y, 330, 20, SELECT); }
                    let ink = if row == selected { WHITE } else { BLACK };
                    let n = t.name.iter().position(|&b| b == 0).unwrap_or(16).min(14);
                    c.text(14, y, ink, &t.name[..n]);
                    let mut digits = [0; 10]; c.text(150, y, ink, decimal(t.pages * 4, &mut digits));
                    let state: &[u8] = match t.state { 0 => b"Ready", 1 => b"Sleeping", 2 => b"Input", _ => b"Output" };
                    c.text(210, y, ink, state);
                }
                c.text(14, 218, BLACK, b"Free KiB");
                let mut digits = [0; 10]; c.text(100, 218, BLACK, decimal(free * 4, &mut digits));
                c.button(8, 244, 110, b"Force close"); c.text(126, 249, RED, status);
            }
            c.present(); dirty = false;
        }
        let _ = user::sleep(TICKS_PER_SECOND / 10);
    }
}
