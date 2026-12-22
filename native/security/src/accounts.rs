//! Read-only account database provisioned with the signed kernel image.
use pbkdf2::pbkdf2_hmac;
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

pub const ROUNDS: u32 = 600_000;
pub const RECORD_BYTES: usize = 96;
pub const NAME_BYTES: usize = 32;
pub const MAX_ACCOUNTS: usize = 32;
const MAGIC: &[u8; 8] = b"ZIYACCT1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub uid: u32,
    pub gid: u32,
    pub admin: bool,
    name: [u8; NAME_BYTES],
    length: usize,
}
impl Identity {
    pub fn name(&self) -> &[u8] {
        &self.name[..self.length]
    }

    /// Standard users are confined to their own home directory. Paths must be
    /// absolute and canonical before being passed to the filesystem.
    pub fn permits_path(&self, path: &[u8]) -> bool {
        if !canonical_path(path) {
            return false;
        }
        if self.admin {
            return true;
        }
        let Some(rest) = path.get(1..) else {
            return false;
        };
        let mut components = rest.split(|&b| b == b'/');
        let Some(home) = components.next() else {
            return false;
        };
        let Some(user) = components.next() else {
            return false;
        };
        if home.eq_ignore_ascii_case(b"home") && user.eq_ignore_ascii_case(self.name()) {
            return true;
        }
        // Shared group directories use the numeric primary GID as their name.
        if !home.eq_ignore_ascii_case(b"groups")
            || user.is_empty()
            || (user.len() > 1 && user[0] == b'0')
            || !user.iter().all(u8::is_ascii_digit)
        {
            return false;
        }
        let gid = user.iter().try_fold(0u32, |n, &b| {
            n.checked_mul(10)?.checked_add(u32::from(b - b'0'))
        });
        gid == Some(self.gid)
    }
}

pub fn canonical_path(path: &[u8]) -> bool {
    if path == b"/" {
        return true;
    }
    if path.len() > 255 || path.first() != Some(&b'/') || core::str::from_utf8(path).is_err() {
        return false;
    }
    path[1..].split(|&b| b == b'/').all(|part| {
        !part.is_empty()
            && part != b"."
            && part != b".."
            && !matches!(part.last(), Some(b'.' | b' '))
            && !part
                .iter()
                .any(|&b| b < 32 || b == 127 || b == b'\\' || b == b':')
    })
}

pub fn clear_secret(bytes: &mut [u8]) {
    bytes.zeroize();
}

fn valid_name(name: &[u8]) -> bool {
    (1..=24).contains(&name.len())
        && name
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

pub struct Database<'a> {
    records: &'a [u8],
}
impl<'a> Database<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.get(..8)? != MAGIC {
            return None;
        }
        let count = u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?) as usize;
        if count == 0 || count > MAX_ACCOUNTS || bytes.len() != 12 + count * RECORD_BYTES {
            return None;
        }
        let db = Self {
            records: &bytes[12..],
        };
        let mut has_root = false;
        for (i, record) in db.records.chunks_exact(RECORD_BYTES).enumerate() {
            let id = Self::identity(record)?;
            if record[48..64].iter().all(|&b| b == 0) {
                return None;
            }
            if id.uid == 0 {
                if !id.admin || id.gid != 0 {
                    return None;
                }
                has_root = true;
            }
            if id.gid == 0 && !id.admin {
                return None;
            }
            for other in db.records.chunks_exact(RECORD_BYTES).take(i) {
                let other = Self::identity(other)?;
                if other.uid == id.uid || other.name() == id.name() {
                    return None;
                }
            }
        }
        has_root.then_some(db)
    }
    fn identity(r: &[u8]) -> Option<Identity> {
        let uid = u32::from_le_bytes(r[0..4].try_into().ok()?);
        let gid = u32::from_le_bytes(r[4..8].try_into().ok()?);
        let flags = u32::from_le_bytes(r[8..12].try_into().ok()?);
        let rounds = u32::from_le_bytes(r[12..16].try_into().ok()?);
        if flags & !1 != 0 || rounds != ROUNDS {
            return None;
        }
        let name: [u8; NAME_BYTES] = r[16..48].try_into().ok()?;
        let length = name.iter().position(|&b| b == 0).unwrap_or(NAME_BYTES);
        if !valid_name(&name[..length]) || name[length..].iter().any(|&b| b != 0) {
            return None;
        }
        Some(Identity {
            uid,
            gid,
            admin: flags == 1,
            name,
            length,
        })
    }
    /// Always performs the password derivation, including for unknown names.
    pub fn authenticate(&self, name: &[u8], password: &[u8]) -> Option<Identity> {
        let record = self
            .records
            .chunks_exact(RECORD_BYTES)
            .find(|r| Self::identity(r).is_some_and(|id| id.name() == name));
        let salt = record.map_or(&[0x5au8; 16][..], |r| &r[48..64]);
        let mut derived = [0u8; 32];
        pbkdf2_hmac::<Sha256>(password, salt, ROUNDS, &mut derived);
        let valid = record.is_some_and(|r| bool::from(derived.as_slice().ct_eq(&r[64..96])));
        derived.zeroize();
        if valid { Self::identity(record?) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_and_database_fail_closed() {
        assert!(!canonical_path(b"//home/alice"));
        assert!(!canonical_path(b"/home/alice/../root"));
        assert!(!canonical_path(b"/home/alice\\root"));
        let mut db = [0u8; 12 + RECORD_BYTES];
        db[..8].copy_from_slice(MAGIC);
        db[8..12].copy_from_slice(&1u32.to_le_bytes());
        db[20..24].copy_from_slice(&1u32.to_le_bytes());
        db[24..28].copy_from_slice(&ROUNDS.to_le_bytes());
        db[28..32].copy_from_slice(b"root");
        db[60] = 1;
        let root = Database::parse(&db)
            .unwrap()
            .authenticate(b"root", b"wrong");
        assert!(root.is_none());
        let id = Database::parse(&db)
            .unwrap()
            .records
            .chunks_exact(RECORD_BYTES)
            .next()
            .and_then(Database::identity)
            .unwrap();
        assert!(id.permits_path(b"/system"));
        let user = Identity {
            uid: 1000,
            gid: 1000,
            admin: false,
            name: *b"alice\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
            length: 5,
        };
        assert!(user.permits_path(b"/HOME/Alice/file"));
        assert!(!user.permits_path(b"/home/alice2/file"));
        assert!(!user.permits_path(b"/home/alice/../root"));
        assert!(user.permits_path(b"/groups/1000/shared"));
        assert!(!user.permits_path(b"/groups/01000/shared"));
        assert!(!user.permits_path(b"/groups/1001/shared"));
    }
}
