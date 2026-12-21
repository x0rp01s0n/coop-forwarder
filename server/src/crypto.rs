#[cfg(unix)]
use std::fs::File;
#[cfg(unix)]
use std::io::Read;

const ROOM_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const ROOM_CODE_LEN: usize = 6;

/// Fill `buf` with cryptographically random bytes from `/dev/urandom` on Unix,
/// with a mixed fallback on non-Unix platforms.
pub fn random_bytes(buf: &mut [u8]) {
    #[cfg(unix)]
    {
        if let Ok(mut f) = File::open("/dev/urandom") {
            if f.read_exact(buf).is_ok() {
                return;
            }
        }
    }

    fallback_random_bytes(buf);
}

fn fallback_random_bytes(buf: &mut [u8]) {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let mut i = 0;
    while i < buf.len() {
        let mut h = RandomState::new().build_hasher();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        h.write_u128(now);
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        let bytes = h.finish().to_le_bytes();
        let take = (buf.len() - i).min(bytes.len());
        buf[i..i + take].copy_from_slice(&bytes[..take]);
        i += take;
    }
}

/// Generate a 6-character uppercase room code using an unambiguous alphabet.
pub fn generate_room_code() -> [u8; ROOM_CODE_LEN] {
    let mut raw = [0u8; ROOM_CODE_LEN];
    random_bytes(&mut raw);
    let mut code = [0u8; ROOM_CODE_LEN];
    for i in 0..ROOM_CODE_LEN {
        code[i] = ROOM_CODE_ALPHABET[(raw[i] as usize) % ROOM_CODE_ALPHABET.len()];
    }
    code
}

pub fn generate_session_token() -> [u8; 16] {
    let mut token = [0u8; 16];
    random_bytes(&mut token);
    token
}

pub fn generate_punch_token() -> [u8; 8] {
    let mut token = [0u8; 8];
    random_bytes(&mut token);
    token
}
