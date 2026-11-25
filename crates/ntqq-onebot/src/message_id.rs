use sha1::{Digest, Sha1};

/// Generates a deterministic non-zero signed 32-bit OneBot `message_id`
/// matching SnowLuma's `message-id.ts` (`SHA1("{seq}:{session_id}:{event_name}")[0..4]`).
pub fn compute_message_id(seq: u64, session_id: i64, event_name: &str) -> i32 {
    let key = format!("{seq}:{session_id}:{event_name}");
    let digest = Sha1::digest(key.as_bytes());
    let id = i32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    if id == 0 { 1 } else { id }
}

pub fn group_message_id(group_id: i64, seq: u64) -> i32 {
    compute_message_id(seq, group_id, "group_message")
}

pub fn private_message_id(peer_uin: i64, seq: u64) -> i32 {
    compute_message_id(seq, peer_uin, "private_message_nt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_message_id_deterministic_and_nonzero() {
        let id1 = group_message_id(888_001, 1024);
        let id2 = group_message_id(888_001, 1024);
        let id3 = private_message_id(20001, 1024);
        assert_eq!(id1, id2);
        assert_ne!(id1, 0);
        assert_ne!(id1, id3);
    }
}
