//! Bounded environment for the interactive shell and sourced scripts.
const SLOTS: usize = 16;
const NAME: usize = 32;
const VALUE: usize = 96;

#[derive(Clone, Copy)]
struct Entry {
    name: [u8; NAME],
    value: [u8; VALUE],
    name_len: usize,
    value_len: usize,
}

impl Entry {
    const EMPTY: Self = Self { name: [0; NAME], value: [0; VALUE], name_len: 0, value_len: 0 };
}

pub struct Environment { entries: [Entry; SLOTS] }

fn first(b: u8) -> bool { b.is_ascii_alphabetic() || b == b'_' }
fn rest(b: u8) -> bool { first(b) || b.is_ascii_digit() }
fn valid(name: &[u8]) -> bool {
    !name.is_empty() && name.len() <= NAME && first(name[0]) && name[1..].iter().copied().all(rest)
}

impl Environment {
    pub fn new() -> Self {
        let mut env = Self { entries: [Entry::EMPTY; SLOTS] };
        let _ = env.set(b"HOME", b"/data");
        let _ = env.set(b"USER", b"user");
        let _ = env.set(b"PWD", b"/data");
        env
    }
    pub fn set(&mut self, name: &[u8], value: &[u8]) -> Result<(), &'static [u8]> {
        if !valid(name) || value.len() > VALUE { return Err(b"Invalid variable name or value"); }
        let index = self.entries.iter().position(|e| &e.name[..e.name_len] == name)
            .or_else(|| self.entries.iter().position(|e| e.name_len == 0))
            .ok_or(b"Environment is full".as_slice())?;
        let e = &mut self.entries[index];
        *e = Entry::EMPTY;
        e.name[..name.len()].copy_from_slice(name); e.name_len = name.len();
        e.value[..value.len()].copy_from_slice(value); e.value_len = value.len();
        Ok(())
    }
    pub fn remove(&mut self, name: &[u8]) -> Result<(), &'static [u8]> {
        if !valid(name) { return Err(b"Invalid variable name"); }
        if let Some(e) = self.entries.iter_mut().find(|e| &e.name[..e.name_len] == name) { *e = Entry::EMPTY; }
        Ok(())
    }
    pub fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.entries.iter().find(|e| e.name_len != 0 && &e.name[..e.name_len] == name)
            .map(|e| &e.value[..e.value_len])
    }
    pub fn iter(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.entries.iter().filter(|e| e.name_len != 0)
            .map(|e| (&e.name[..e.name_len], &e.value[..e.value_len]))
    }
    /// Expand variables into a caller-provided buffer. Unknown names expand to empty.
    pub fn expand(&self, input: &[u8], output: &mut [u8]) -> Result<usize, &'static [u8]> {
        let (mut i, mut n) = (0, 0);
        while i < input.len() {
            let bytes = if input[i] == b'\\' && input.get(i + 1) == Some(&b'$') {
                i += 2; b"$".as_slice()
            } else if input[i] == b'$' && input.get(i + 1).is_some_and(|&b| b == b'{' || first(b)) {
                i += 1;
                let braced = input[i] == b'{';
                if braced { i += 1; }
                let start = i;
                while i < input.len() && rest(input[i]) { i += 1; }
                let name = &input[start..i];
                if !valid(name) || (braced && input.get(i) != Some(&b'}')) {
                    return Err(b"Invalid variable expansion");
                }
                if braced { i += 1; }
                self.get(name).unwrap_or(b"")
            } else {
                i += 1; &input[i - 1..i]
            };
            if bytes.len() > output.len() - n { return Err(b"Expanded command is too long"); }
            output[n..n + bytes.len()].copy_from_slice(bytes); n += bytes.len();
        }
        Ok(n)
    }
}

impl Default for Environment { fn default() -> Self { Self::new() } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variables_expand_and_update() {
        let mut env = Environment::new();
        env.set(b"NAME", b"Ziyou").unwrap();
        let mut out = [0; 64];
        let n = env.expand(br"$NAME ${HOME} $MISSING \$NAME", &mut out).unwrap();
        assert_eq!(&out[..n], b"Ziyou /data  $NAME");
        env.set(b"NAME", b"new").unwrap();
        assert_eq!(env.get(b"NAME"), Some(b"new".as_slice()));
        env.remove(b"NAME").unwrap();
        assert_eq!(env.get(b"NAME"), None);
    }
    #[test]
    fn rejects_invalid_and_oversized_values() {
        let mut env = Environment::new();
        assert!(env.set(b"1bad", b"x").is_err());
        assert!(env.set(b"A", &[0; VALUE + 1]).is_err());
        assert!(env.expand(b"${HOME", &mut [0; 20]).is_err());
        assert!(env.expand(b"$HOME", &mut [0; 2]).is_err());
    }
}
