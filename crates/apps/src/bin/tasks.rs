#![no_std]
#![no_main]
use aunivra_tiny_abi::{
    TICKS_PER_SECOND, TaskInfo, entry,
    user::{self, Args},
};
use zi_ui::*;
entry!(main);

fn main(_: Args) -> u8 {
    let mut previous = u32::MAX;
    loop {
        let mut tasks = [TaskInfo::default(); 12];
        let mut count = 0;
        let mut fingerprint = 0u32;
        for i in 0..tasks.len() {
            match user::task(i, &mut tasks[i]) {
                Ok(true) => {
                    count += 1;
                    fingerprint = fingerprint.wrapping_add(tasks[i].pages * 31 + tasks[i].state);
                }
                Ok(false) => {}
                Err(_) => break,
            }
        }
        let free = user::free_pages();
        fingerprint = fingerprint.wrapping_add(free);
        if fingerprint != previous {
            previous = fingerprint;
            let mut c = Canvas::new();
            c.bevel(8, 8, 336, 28, true);
            c.text(14, 14, BLACK, b"Task             KiB  State");
            let mut row = 0;
            for t in tasks.iter().filter(|t| t.name[0] != 0) {
                if row >= 8 {
                    break;
                }
                let y = 40 + row * 21;
                let n = t.name.iter().position(|&b| b == 0).unwrap_or(16).min(14);
                c.text(14, y, BLACK, &t.name[..n]);
                let mut digits = [0; 10];
                c.text(150, y, BLACK, decimal(t.pages * 4, &mut digits));
                let state: &[u8] = match t.state {
                    0 => b"Ready",
                    1 => b"Sleeping",
                    2 => b"Input",
                    _ => b"Output",
                };
                c.text(210, y, BLACK, state);
                row += 1;
            }
            let _ = count;
            c.text(14, 218, BLACK, b"Free KiB");
            let mut digits = [0; 10];
            c.text(100, 218, BLACK, decimal(free * 4, &mut digits));
            c.present();
        }
        let _ = user::sleep(TICKS_PER_SECOND);
    }
}
