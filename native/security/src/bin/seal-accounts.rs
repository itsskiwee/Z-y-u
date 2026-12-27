//! Read a bounded provisioning request on stdin and write the sealed database.
use std::io::{self, Read, Write};
use zeroize::Zeroizing;
use zi_native_security::sealed_accounts::{MAX_DATABASE, seal};

fn run() -> Option<()> {
    let mut buffer = Zeroizing::new([0u8; MAX_DATABASE + 257]);
    let mut stdin = io::stdin().lock();
    let mut used = 0;
    loop {
        let count = stdin.read(&mut buffer[used..]).ok()?;
        if count == 0 { break; }
        used += count;
        if used == buffer.len() { return None; }
    }
    let input = &buffer[..used];
    let length = u16::from_le_bytes(input.get(..2)?.try_into().ok()?) as usize;
    let password = input.get(2..2 + length)?;
    let salt = input.get(2 + length..18 + length)?.try_into().ok()?;
    let nonce = input.get(18 + length..42 + length)?.try_into().ok()?;
    let database = input.get(42 + length..)?;
    let mut output = [0; MAX_DATABASE + 64];
    let size = seal(database, password, salt, nonce, &mut output)?;
    io::stdout().write_all(&output[..size]).ok()
}

fn main() {
    if run().is_none() {
        eprintln!("Invalid account sealing request");
        std::process::exit(1);
    }
}
