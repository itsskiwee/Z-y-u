#![no_std]
#![no_main]
use aunivra_tiny_abi::{entry, user::Args};
use zi_apps::Calculator;
use zi_ui::*;
entry!(main);

const KEYS: [[u8; 4]; 4] = [*b"789/", *b"456*", *b"123-", *b"0.=+"];

fn draw(calc: &Calculator) {
    let mut c = Canvas::new();
    c.bevel(8, 8, 208, 32, true);
    let mut buf = [0; 20];
    let text = calc.format(&mut buf);
    c.text(
        207u16.saturating_sub(text.len() as u16 * 8),
        16,
        BLACK,
        text,
    );
    c.button(8, 45, 48, b"C");
    for (row, keys) in KEYS.iter().enumerate() {
        for (col, key) in keys.iter().enumerate() {
            c.button(8 + col as u16 * 52, 76 + row as u16 * 34, 48, &[*key]);
        }
    }
    c.present();
}

fn main(_: Args) -> u8 {
    let mut calc = Calculator::new();
    loop {
        draw(&calc);
        let key = match event() {
            Some(Event::Key(k)) => k,
            Some(Event::Click(x, y)) if (45..70).contains(&y) && (8..56).contains(&x) => b'C',
            Some(Event::Click(x, y)) if x >= 8 && y >= 76 => {
                let col = (x - 8) / 52;
                let row = (y - 76) / 34;
                if row >= 4 || col >= 4 {
                    continue;
                }
                KEYS[row as usize][col as usize]
            }
            _ => continue,
        };
        calc.input(key);
    }
}
