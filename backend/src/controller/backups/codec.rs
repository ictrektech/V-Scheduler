// VSB1: random salt, ordered authenticated frames and a mandatory sealed EOF.
// No nonce is reused within a package. Data is never written before authentication.
use anyhow::{Result, ensure};
use ring::{
    aead::*,
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    io::{Read, Write},
    num::NonZeroU32,
};
pub const BLOCK: usize = 1024 * 1024;
pub struct Stream<T> {
    io: T,
    key: LessSafeKey,
    index: u64,
}
impl<T> Stream<T> {
    fn new(io: T, password: &str, salt: &[u8]) -> Result<Self> {
        ensure!(password.chars().count() >= 12, "password");
        let mut key = [0; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(600000).unwrap(),
            salt,
            password.as_bytes(),
            &mut key,
        );
        Ok(Self {
            io,
            key: LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).unwrap()),
            index: 0,
        })
    }
    fn nonce(&mut self) -> Result<Nonce> {
        self.index = self
            .index
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("sequence"))?;
        let mut n = [0; 12];
        n[4..].copy_from_slice(&self.index.to_be_bytes());
        Ok(Nonce::assume_unique_for_key(n))
    }
}
impl<T: Write> Stream<T> {
    pub fn writer(mut io: T, password: &str) -> Result<Self> {
        let mut salt = [0; 32];
        SystemRandom::new()
            .fill(&mut salt)
            .map_err(|_| anyhow::anyhow!("rng"))?;
        io.write_all(b"VSB1")?;
        io.write_all(&salt)?;
        Self::new(io, password, &salt)
    }
    pub fn send(&mut self, data: &[u8]) -> Result<()> {
        ensure!(data.len() <= BLOCK, "block");
        let nonce = self.nonce()?;
        let mut bytes = data.to_vec();
        self.key
            .seal_in_place_append_tag(nonce, Aad::from(b"VSB1"), &mut bytes)
            .map_err(|_| anyhow::anyhow!("seal"))?;
        self.io.write_all(&(bytes.len() as u32).to_be_bytes())?;
        self.io.write_all(&bytes)?;
        Ok(())
    }
    pub fn json(&mut self, v: &serde_json::Value) -> Result<()> {
        let bytes = serde_json::to_vec(v)?;
        self.send(&(bytes.len() as u64).to_be_bytes())?;
        for b in bytes.chunks(BLOCK) {
            self.send(b)?
        }
        Ok(())
    }
}
impl<T: Read> Stream<T> {
    pub fn reader(mut io: T, password: &str) -> Result<Self> {
        let mut header = [0; 36];
        io.read_exact(&mut header)?;
        ensure!(&header[..4] == b"VSB1", "invalid format");
        Self::new(io, password, &header[4..])
    }
    pub fn next(&mut self) -> Result<Vec<u8>> {
        let mut n = [0; 4];
        self.io.read_exact(&mut n)?;
        let len = u32::from_be_bytes(n) as usize;
        ensure!((16..=BLOCK + 16).contains(&len), "frame");
        let mut data = vec![0; len];
        self.io.read_exact(&mut data)?;
        let nonce = self.nonce()?;
        self.key
            .open_in_place(nonce, Aad::from(b"VSB1"), &mut data)
            .map_err(|_| anyhow::anyhow!("authentication"))?;
        data.truncate(len - 16);
        Ok(data)
    }
    pub fn metadata(&mut self) -> Result<Option<serde_json::Value>> {
        let n = self.next()?;
        if n.is_empty() {
            ensure!(self.io.read(&mut [0])? == 0, "trailing data");
            return Ok(None);
        }
        let size =
            u64::from_be_bytes(n.try_into().map_err(|_| anyhow::anyhow!("length"))?) as usize;
        let mut bytes = Vec::new();
        while bytes.len() < size {
            let b = self.next()?;
            ensure!(!b.is_empty() && b.len() <= size - bytes.len(), "metadata");
            bytes.extend(b)
        }
        Ok(Some(serde_json::from_slice(&bytes)?))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticated_roundtrip() -> Result<()> {
        let pass = "test fixture 1234";
        let mut buf = vec![];
        let mut w = Stream::writer(&mut buf, pass)?;
        let v = serde_json::json!({"v":"a".repeat(BLOCK+1)});
        w.json(&v)?;
        w.send(&[])?;
        let mut r = Stream::reader(&buf[..], pass)?;
        assert_eq!(r.metadata()?, Some(v));
        assert!(r.metadata()?.is_none());
        assert!(
            Stream::reader(&buf[..], "wrong password")?
                .metadata()
                .is_err()
        );
        buf.pop();
        let mut r = Stream::reader(&buf[..], pass)?;
        r.metadata()?;
        assert!(r.metadata().is_err());
        buf[50] ^= 1;
        assert!(Stream::reader(&buf[..], pass)?.metadata().is_err());
        Ok(())
    }
}
