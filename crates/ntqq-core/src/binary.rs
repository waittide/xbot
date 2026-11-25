use crate::error::{NtqqError, Result};

/// Length prefix modes used in NTQQ binary framing (`BinaryPacket.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefix {
    /// 1-byte length = payload.len()
    U8Len,
    /// 1-byte length = payload.len() + 1
    U8WithPrefix,
    /// 2-byte BE length = payload.len()
    U16Len,
    /// 2-byte BE length = payload.len() + 2
    U16WithPrefix,
    /// 4-byte BE length = payload.len()
    U32Len,
    /// 4-byte BE length = payload.len() + 4
    U32WithPrefix,
}

#[derive(Debug, Clone, Default)]
pub struct BinaryWriter {
    buf: Vec<u8>,
    barriers: Vec<usize>,
}

impl BinaryWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
            barriers: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.buf
    }

    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    pub fn write_bytes_with_prefix(&mut self, data: &[u8], prefix: Prefix) {
        match prefix {
            Prefix::U8Len => self.write_u8(data.len() as u8),
            Prefix::U8WithPrefix => self.write_u8((data.len() + 1) as u8),
            Prefix::U16Len => self.write_u16(data.len() as u16),
            Prefix::U16WithPrefix => self.write_u16((data.len() + 2) as u16),
            Prefix::U32Len => self.write_u32(data.len() as u32),
            Prefix::U32WithPrefix => self.write_u32((data.len() + 4) as u32),
        }
        self.buf.extend_from_slice(data);
    }

    pub fn write_str_with_prefix(&mut self, s: &str, prefix: Prefix) {
        self.write_bytes_with_prefix(s.as_bytes(), prefix);
    }

    pub fn enter_barrier_u16(&mut self) {
        let pos = self.buf.len();
        self.write_u16(0);
        self.barriers.push(pos);
    }

    pub fn exit_barrier_u16(&mut self, include_prefix: bool, addition: usize) {
        let pos = self.barriers.pop().expect("unbalanced u16 length barrier");
        let payload_len = self.buf.len() - pos - 2;
        let written = (if include_prefix {
            payload_len + 2
        } else {
            payload_len
        }) + addition;
        let bytes = (written as u16).to_be_bytes();
        self.buf[pos..pos + 2].copy_from_slice(&bytes);
    }

    pub fn enter_barrier_u32(&mut self) {
        let pos = self.buf.len();
        self.write_u32(0);
        self.barriers.push(pos);
    }

    pub fn exit_barrier_u32(&mut self, include_prefix: bool, addition: usize) {
        let pos = self.barriers.pop().expect("unbalanced u32 length barrier");
        let payload_len = self.buf.len() - pos - 4;
        let written = (if include_prefix {
            payload_len + 4
        } else {
            payload_len
        }) + addition;
        let bytes = (written as u32).to_be_bytes();
        self.buf[pos..pos + 4].copy_from_slice(&bytes);
    }
}

#[derive(Debug, Clone)]
pub struct BinaryReader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> BinaryReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.offset)
    }

    pub fn remaining_slice(&self) -> &'a [u8] {
        &self.data[self.offset..]
    }

    fn ensure(&self, n: usize) -> Result<()> {
        if self.remaining() < n {
            return Err(NtqqError::Packet(format!(
                "unexpected EOF: needed {n} bytes at offset {}, remaining {}",
                self.offset,
                self.remaining()
            )));
        }
        Ok(())
    }

    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.ensure(n)?;
        self.offset += n;
        Ok(())
    }

    pub fn peek_u8(&self) -> Result<u8> {
        self.ensure(1)?;
        Ok(self.data[self.offset])
    }

    pub fn peek_u32(&self) -> Result<u32> {
        self.ensure(4)?;
        Ok(u32::from_be_bytes(
            self.data[self.offset..self.offset + 4].try_into().unwrap(),
        ))
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        let v = self.peek_u8()?;
        self.offset += 1;
        Ok(v)
    }

    pub fn read_u16(&mut self) -> Result<u16> {
        self.ensure(2)?;
        let v = u16::from_be_bytes(self.data[self.offset..self.offset + 2].try_into().unwrap());
        self.offset += 2;
        Ok(v)
    }

    pub fn read_i16(&mut self) -> Result<i16> {
        Ok(self.read_u16()? as i16)
    }

    pub fn read_u32(&mut self) -> Result<u32> {
        let v = self.peek_u32()?;
        self.offset += 4;
        Ok(v)
    }

    pub fn read_i32(&mut self) -> Result<i32> {
        Ok(self.read_u32()? as i32)
    }

    pub fn read_u64(&mut self) -> Result<u64> {
        self.ensure(8)?;
        let v = u64::from_be_bytes(self.data[self.offset..self.offset + 8].try_into().unwrap());
        self.offset += 8;
        Ok(v)
    }

    pub fn read_i64(&mut self) -> Result<i64> {
        Ok(self.read_u64()? as i64)
    }

    pub fn read_bytes(&mut self, n: usize) -> Result<Vec<u8>> {
        self.ensure(n)?;
        let out = self.data[self.offset..self.offset + n].to_vec();
        self.offset += n;
        Ok(out)
    }

    pub fn read_slice(&mut self, n: usize) -> Result<&'a [u8]> {
        self.ensure(n)?;
        let s = &self.data[self.offset..self.offset + n];
        self.offset += n;
        Ok(s)
    }

    pub fn read_bytes_with_prefix(&mut self, prefix: Prefix) -> Result<Vec<u8>> {
        let len = match prefix {
            Prefix::U8Len => self.read_u8()? as usize,
            Prefix::U8WithPrefix => {
                let raw = self.read_u8()? as usize;
                raw.checked_sub(1)
                    .ok_or_else(|| NtqqError::Packet("u8 WithPrefix < 1".to_string()))?
            }
            Prefix::U16Len => self.read_u16()? as usize,
            Prefix::U16WithPrefix => {
                let raw = self.read_u16()? as usize;
                raw.checked_sub(2)
                    .ok_or_else(|| NtqqError::Packet("u16 WithPrefix < 2".to_string()))?
            }
            Prefix::U32Len => self.read_u32()? as usize,
            Prefix::U32WithPrefix => {
                let raw = self.read_u32()? as usize;
                raw.checked_sub(4)
                    .ok_or_else(|| NtqqError::Packet("u32 WithPrefix < 4".to_string()))?
            }
        };
        self.read_bytes(len)
    }

    pub fn read_str_with_prefix(&mut self, prefix: Prefix) -> Result<String> {
        let bytes = self.read_bytes_with_prefix(prefix)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_binary_packet_matches_lagrange_test() {
        let mut w = BinaryWriter::with_capacity(200);
        w.enter_barrier_u32();
        w.write_i32(1);
        w.write_i32(2);
        w.write_i32(3);
        w.write_u32(4);
        w.write_i64(5);
        w.write_u64(6);
        w.write_str_with_prefix("Hello, World!", Prefix::U16WithPrefix);
        w.write_str_with_prefix("Awoo!", Prefix::U32WithPrefix);
        w.exit_barrier_u32(false, 0);

        let bytes = w.into_vec();
        let mut r = BinaryReader::new(&bytes);
        assert_eq!(r.read_u32().unwrap(), 56);
        assert_eq!(r.read_i32().unwrap(), 1);
        assert_eq!(r.read_u64().unwrap(), (2u64 << 32) | 3);
        assert_eq!(r.read_u32().unwrap(), 4);
        assert_eq!(r.read_i64().unwrap(), 5);
        assert_eq!(r.read_u64().unwrap(), 6);
        assert_eq!(
            r.read_str_with_prefix(Prefix::U16WithPrefix).unwrap(),
            "Hello, World!"
        );
        assert_eq!(
            r.read_str_with_prefix(Prefix::U32WithPrefix).unwrap(),
            "Awoo!"
        );
        assert_eq!(r.remaining(), 0);
    }
}
