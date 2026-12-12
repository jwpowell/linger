//! Stable 64-bit hashing for state hashes and frame hashes. The output never depends on the
//! platform, the Rust version or process state, so hashes from different runs can be compared.

const K: u64 = 0x9E37_79B9_7F4A_7C15;

#[derive(Clone)]
pub struct StableHasher(u64);

impl Default for StableHasher {
    fn default() -> Self {
        Self(0x243F_6A88_85A3_08D3)
    }
}

impl StableHasher {
    #[inline]
    pub fn u64(&mut self, w: u64) {
        self.0 = (self.0 ^ w).rotate_left(23).wrapping_mul(K);
    }
    pub fn bytes(&mut self, b: &[u8]) {
        let mut chunks = b.chunks_exact(8);
        for c in &mut chunks {
            self.u64(u64::from_le_bytes(c.try_into().unwrap()));
        }
        let rem = chunks.remainder();
        let mut last = [0u8; 8];
        last[..rem.len()].copy_from_slice(rem);
        self.u64(u64::from_le_bytes(last) ^ ((rem.len() as u64) << 56));
        self.u64(b.len() as u64);
    }
    pub fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    pub fn f32(&mut self, v: f32) {
        self.u64(v.to_bits() as u64);
    }
    pub fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
    pub fn finish(&self) -> u64 {
        let mut x = self.0;
        x ^= x >> 33;
        x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        x ^= x >> 33;
        x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
        x ^ (x >> 33)
    }
}

pub fn hash_bytes(b: &[u8]) -> u64 {
    let mut h = StableHasher::default();
    h.bytes(b);
    h.finish()
}

pub fn hex(h: u64) -> String {
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn hashes_are_stable_across_builds() {
        // Pinned values: a change here breaks comparisons with logged sessions.
        assert_eq!(super::hex(super::hash_bytes(b"")), "0451b0fd57574acc");
        assert_eq!(super::hex(super::hash_bytes(b"linger")), "b3ccf0dd794646e1");
        assert_ne!(super::hash_bytes(b"ab"), super::hash_bytes(b"ba"));
    }
}
