//! Versioned desktop settings backup and startup application selection.
pub const BACKUP_BYTES: usize = 17;
const MAGIC: &[u8; 8] = b"ZIPREF01";
const APP_MASK: u8 = 0x7f;

pub fn startup_mask(value: u8) -> u8 {
    value & APP_MASK
}

pub fn backup(prefs: [u8; 8], startup: u8) -> [u8; BACKUP_BYTES] {
    let mut bytes = [0; BACKUP_BYTES];
    bytes[..8].copy_from_slice(MAGIC);
    bytes[8..16].copy_from_slice(&prefs);
    bytes[16] = startup_mask(startup);
    bytes
}

pub fn restore(bytes: &[u8]) -> Option<([u8; 8], u8)> {
    if bytes.len() != BACKUP_BYTES
        || &bytes[..8] != MAGIC
        || bytes[8..16].iter().any(|&v| v > 1)
        || bytes[16] & !APP_MASK != 0
    {
        return None;
    }
    Some((bytes[8..16].try_into().ok()?, bytes[16]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backup_round_trip_and_validation() {
        let prefs = [1, 0, 1, 0, 0, 1, 0, 1];
        let mut bytes = backup(prefs, 0xff);
        assert_eq!(restore(&bytes), Some((prefs, 0x7f)));
        bytes[9] = 2;
        assert!(restore(&bytes).is_none());
        assert!(restore(&bytes[..16]).is_none());
    }
}
