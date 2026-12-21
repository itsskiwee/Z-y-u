#![no_std]
#![no_main]
use aunivra_tiny_abi::{
    TICKS_PER_SECOND, entry,
    user::{self, Args},
};
use zi_ui::*;
entry!(main);

fn main(_: Args) -> u8 {
    let mut last = u32::MAX;
    loop {
        let time = user::time();
        if time != last {
            last = time;
            let mut c = Canvas::new();
            c.text(12, 8, BLACK, b"RTC time");
            c.bevel(12, 30, 184, 38, true);
            c.text(72, 41, BLACK, &clock_bytes(time, true));
            c.present();
        }
        let _ = user::sleep(TICKS_PER_SECOND / 2);
    }
}
