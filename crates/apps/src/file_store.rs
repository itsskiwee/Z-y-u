//! Names and reversible operations for the small writable data volume.
const SLOTS: usize = 12;
const MANIFEST_BYTES: usize = 1 + SLOTS * 33;
pub type Failure = &'static [u8];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name { bytes: [u8; 32], len: u8 }

impl Name {
    pub const EMPTY: Self = Self { bytes: [0; 32], len: 0 };
    pub fn new(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > 32 || bytes[0] == b'.'
            || !bytes.iter().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(b)) { return None; }
        let mut out = Self::EMPTY;
        out.bytes[..bytes.len()].copy_from_slice(bytes); out.len = bytes.len() as u8;
        Some(out)
    }
    pub fn from_path(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > 32 || bytes.split(|&b| b == b'/').any(|part| Self::new(part).is_none()) { return None; }
        let mut out = Self::EMPTY;
        out.bytes[..bytes.len()].copy_from_slice(bytes); out.len = bytes.len() as u8;
        Some(out)
    }
    pub fn parent(self) -> Option<Self> {
        let n = self.bytes().iter().rposition(|&b| b == b'/')?;
        Self::from_path(&self.bytes()[..n])
    }
    pub fn join(self, leaf: &[u8]) -> Option<Self> {
        if self.empty() { return Self::new(leaf); }
        Self::new(leaf)?;
        let mut bytes = [0; 32]; let n = self.bytes().len();
        if n + 1 + leaf.len() > bytes.len() { return None; }
        bytes[..n].copy_from_slice(self.bytes()); bytes[n] = b'/';
        bytes[n+1..n+1+leaf.len()].copy_from_slice(leaf);
        Self::from_path(&bytes[..n+1+leaf.len()])
    }
    pub fn bytes(&self) -> &[u8] { &self.bytes[..usize::from(self.len)] }
    pub fn empty(self) -> bool { self.len == 0 }
    pub fn reserved(&self) -> bool {
        self.bytes().split(|&b| b == b'/').any(|part| part.eq_ignore_ascii_case(b"prefs") || part.get(..3).is_some_and(|p| p.eq_ignore_ascii_case(b"zi-")))
    }
    pub fn path(self) -> ([u8; 37], usize) {
        let mut path = [0; 37]; path[..5].copy_from_slice(b"data/");
        path[5..5 + self.bytes().len()].copy_from_slice(self.bytes());
        (path, 5 + self.bytes().len())
    }
    pub fn prefixed(self, prefix: &[u8]) -> Option<Self> {
        let mut bytes = [0; 32];
        let start = self.bytes().iter().rposition(|&b| b == b'/').map_or(0, |n| n + 1);
        let len = prefix.len().checked_add(self.bytes().len())?;
        if len > bytes.len() { return None; }
        bytes[..start].copy_from_slice(&self.bytes()[..start]);
        bytes[start..start+prefix.len()].copy_from_slice(prefix);
        bytes[start+prefix.len()..len].copy_from_slice(&self.bytes()[start..]);
        Self::from_path(&bytes[..len]).filter(|n| !n.reserved())
    }
}

#[derive(Clone, Copy)]
pub struct Trash { pub names: [Name; SLOTS] }
impl Trash {
    pub const fn new() -> Self { Self { names: [Name::EMPTY; SLOTS] } }
    pub fn encode(self) -> [u8; MANIFEST_BYTES] {
        let mut out = [0; MANIFEST_BYTES]; out[0] = 1;
        for (n, row) in self.names.iter().zip(out[1..].chunks_exact_mut(33)) {
            row[0] = n.len; row[1..].copy_from_slice(&n.bytes);
        }
        out
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != MANIFEST_BYTES || bytes[0] != 1 { return None; }
        let mut out = Self::new();
        for (name, row) in out.names.iter_mut().zip(bytes[1..].chunks_exact(33)) {
            let n = usize::from(row[0]);
            if n > 32 || row[1+n..].iter().any(|&b| b != 0) { return None; }
            if n != 0 { *name = Name::from_path(&row[1..1+n]).filter(|v| !v.reserved())?; }
        }
        Some(out)
    }
    pub fn slot(i: usize) -> Name {
        let bytes = [b'z', b'i', b'-', b't', b'0' + (i / 10) as u8, b'0' + (i % 10) as u8];
        Name::new(&bytes).unwrap()
    }
}

#[cfg(target_arch = "x86")]
pub mod disk {
    use super::*;
    use aunivra_tiny_abi::{error, user};

    pub fn exists(name: Name) -> Result<bool, Failure> {
        let mut list = [0; 1024];
        let (path, n, leaf) = if let Some(parent) = name.parent() {
            let (path, n) = parent.path(); (path, n, &name.bytes()[parent.bytes().len()+1..])
        } else {
            let mut path = [0; 37]; path[..4].copy_from_slice(b"data"); (path, 4, name.bytes())
        };
        let n = user::list(&path[..n], &mut list).map_err(|_| b"Cannot read parent directory" as Failure)?;
        Ok(list[..n].split(|&b| b == b'\n').any(|s| s.strip_suffix(b"/").unwrap_or(s).eq_ignore_ascii_case(leaf)))
    }

    /// Copy a file without replacing an existing destination.
    pub fn copy_file(source: Name, destination: Name) -> Result<(), Failure> {
        if source.empty() || destination.empty() || source.bytes().eq_ignore_ascii_case(destination.bytes()) {
            return Err(b"Choose a different destination");
        }
        if exists(destination)? { return Err(b"Destination already exists"); }
        let (src, sn) = source.path(); let (dst, dn) = destination.path();
        let mode = user::file_mode(&src[..sn]).map_err(|_| b"Cannot inspect source" as Failure)?;
        let mut data = [0; 4096];
        let n = user::read(&src[..sn], &mut data).map_err(|_| b"Cannot read source" as Failure)?;
        user::save(&dst[..dn], &data[..n]).map_err(|_| b"Cannot write destination. Check free slots." as Failure)?;
        if user::chmod(&dst[..dn], mode).is_err() {
            let _ = user::remove(&dst[..dn]);
            return Err(b"Cannot preserve destination permissions");
        }
        Ok(())
    }

    /// Copy first and remove the source only after the destination is durable.
    pub fn move_file(source: Name, destination: Name) -> Result<(), Failure> {
        copy_file(source, destination)?;
        let (src, sn) = source.path(); let (dst, dn) = destination.path();
        if user::remove(&src[..sn]).is_err() {
            let _ = user::remove(&dst[..dn]);
            return Err(b"Cannot remove source; check both files");
        }
        Ok(())
    }

    /// Move an empty directory without changing its contents.
    pub fn move_directory(source: Name, destination: Name) -> Result<(), Failure> {
        if source.empty() || destination.empty() || exists(destination)? { return Err(b"Destination already exists"); }
        let (src, sn) = source.path(); let (dst, dn) = destination.path();
        let mode = user::file_mode(&src[..sn]).map_err(|_| b"Cannot inspect source" as Failure)?;
        let mut children = [0; 1024];
        if user::list(&src[..sn], &mut children).map_err(|_| b"Cannot read directory" as Failure)? != 0 {
            return Err(b"Only empty folders can be renamed");
        }
        user::mkdir(&dst[..dn]).map_err(|_| b"Cannot create destination folder" as Failure)?;
        if user::chmod(&dst[..dn], mode).is_err() {
            let _ = user::remove(&dst[..dn]);
            return Err(b"Cannot preserve folder permissions");
        }
        if user::remove(&src[..sn]).is_err() {
            let _ = user::remove(&dst[..dn]);
            return Err(b"Cannot remove source folder");
        }
        Ok(())
    }

    pub fn load_trash() -> Result<Trash, Failure> {
        let mut bytes = [0; MANIFEST_BYTES];
        let mut trash = match user::read(b"data/zi-trash", &mut bytes) {
            Ok(n) => Trash::decode(&bytes[..n]).ok_or(b"Trash index is damaged" as Failure)?,
            Err(error::MISSING) => Trash::new(),
            Err(_) => return Err(b"Cannot read Trash index"),
        };
        for (i, name) in trash.names.iter_mut().enumerate() {
            if !name.empty() && !exists(Trash::slot(i))? { *name = Name::EMPTY; }
        }
        Ok(trash)
    }

    fn save_trash(trash: Trash) -> Result<(), Failure> {
        if trash.names.iter().all(|n| n.empty()) {
            match user::remove(b"data/zi-trash") {
                Ok(_) | Err(error::MISSING) => Ok(()),
                Err(_) => Err(b"Cannot update Trash index"),
            }
        } else { user::save(b"data/zi-trash", &trash.encode()).map(|_| ()).map_err(|_| b"Cannot save Trash index" as Failure) }
    }

    pub fn trash(name: Name) -> Result<usize, Failure> {
        if name.reserved() { return Err(b"System files are protected here"); }
        let mut trash = load_trash()?;
        if trash.names.iter().any(|n| !n.empty() && n.bytes().eq_ignore_ascii_case(name.bytes())) {
            return Err(b"A file with this name is already in Trash");
        }
        let mut slot = None;
        for (i, n) in trash.names.iter().enumerate() {
            if n.empty() && !exists(Trash::slot(i))? { slot = Some(i); break; }
        }
        let i = slot.ok_or(b"Trash is full" as Failure)?;
        trash.names[i] = name;
        save_trash(trash)?;
        if let Err(e) = move_file(name, Trash::slot(i)) {
            trash.names[i] = Name::EMPTY; let _ = save_trash(trash); return Err(e);
        }
        Ok(i)
    }

    pub fn restore(i: usize) -> Result<(), Failure> {
        let mut trash = load_trash()?;
        let name = *trash.names.get(i).ok_or(b"Invalid Trash item" as Failure)?;
        if name.empty() { return Err(b"Trash item is missing"); }
        move_file(Trash::slot(i), name)?;
        trash.names[i] = Name::EMPTY;
        save_trash(trash)
    }

    pub fn purge(i: usize) -> Result<(), Failure> {
        let mut trash = load_trash()?;
        if i >= SLOTS || trash.names[i].empty() { return Err(b"Trash item is missing"); }
        let (path, n) = Trash::slot(i).path();
        user::remove(&path[..n]).map_err(|_| b"Cannot delete Trash item" as Failure)?;
        trash.names[i] = Name::EMPTY;
        save_trash(trash)
    }

    pub fn trash_slot(name: Name) -> Result<usize, Failure> {
        load_trash()?.names.iter().position(|n| !n.empty() && n.bytes().eq_ignore_ascii_case(name.bytes()))
            .ok_or(b"Trash item is missing")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_manifest_are_bounded() {
        let n = Name::new(b"notes.txt").unwrap();
        assert_eq!(n.prefixed(b"old-").unwrap().bytes(), b"old-notes.txt");
        assert!(Name::new(b"../bad").is_none());
        let mut trash = Trash::new(); trash.names[3] = n;
        assert_eq!(Trash::decode(&trash.encode()).unwrap().names[3], n);
        let mut bad = trash.encode(); bad[1] = 33;
        assert!(Trash::decode(&bad).is_none());
    }
}
