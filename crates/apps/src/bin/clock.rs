#![no_std]
#![no_main]
use aunivra_tiny_abi::{
    entry,
    user::{self, Args},
};
use zi_apps::calendar::{Date, MONTHS, month_days};
use zi_ui::*;
entry!(main);

fn draw(time: u32, today: Date, month: Date) {
    let mut c = Canvas::new();
    c.text(12, 8, BLACK, b"Clock and calendar");
    c.bevel(12, 30, 192, 38, true);
    c.text(72, 41, BLACK, &clock_bytes(time, true));
    let mut year_buf = [0; 10];
    let year = decimal(u32::from(month.year), &mut year_buf);
    let name = MONTHS[usize::from(month.month - 1)];
    c.text(12, 76, BLACK, name);
    c.text(20 + name.len() as u16 * 8, 76, BLACK, year);
    for (i, label) in [b"Su", b"Mo", b"Tu", b"We", b"Th", b"Fr", b"Sa"]
        .into_iter()
        .enumerate()
    {
        c.text(14 + i as u16 * 27, 96, MUTED, label);
    }
    let first = Date { day: 1, ..month }.weekday().unwrap_or(0);
    for day in 1..=month_days(month.year, month.month) {
        let cell = u16::from(first + day - 1);
        let x = 12 + (cell % 7) * 27;
        let y = 112 + (cell / 7) * 16;
        let selected = (month.year, month.month, day) == (today.year, today.month, today.day);
        if selected {
            c.fill(x, y, 24, 16, SELECT);
        }
        let mut buf = [0; 10];
        c.text(
            x + 3,
            y,
            if selected { WHITE } else { BLACK },
            decimal(u32::from(day), &mut buf),
        );
    }
    c.button(12, 210, 50, b"<");
    c.button(68, 210, 74, b"Today");
    c.button(148, 210, 56, b">");
    c.present();
}

fn main(_: Args) -> u8 {
    let mut today = Date::from_epoch(user::epoch());
    let mut month = today;
    let mut follow_today = true;
    let mut last = u32::MAX;
    let mut redraw = true;
    loop {
        let time = user::time();
        let date = Date::from_epoch(user::epoch());
        if date != today {
            today = date;
            if follow_today {
                month = today;
            }
            redraw = true;
        }
        if redraw || time != last {
            draw(time, today, month);
            last = time;
            redraw = false;
        }
        let direction = match try_event() {
            Some(Event::Key(0x82)) => -1,
            Some(Event::Key(0x83)) => 1,
            Some(Event::Click(x, y)) if (210..235).contains(&y) && (12..62).contains(&x) => -1,
            Some(Event::Click(x, y)) if (210..235).contains(&y) && (148..204).contains(&x) => 1,
            Some(Event::Key(b't' | b'T')) | Some(Event::Click(68..=142, 210..=234)) => {
                month = today;
                follow_today = true;
                redraw = true;
                0
            }
            _ => 0,
        };
        if direction != 0 {
            month = month.shift_month(direction);
            follow_today = false;
            redraw = true;
        }
        let _ = user::sleep(2);
    }
}
