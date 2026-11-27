//! Little-endian cursor over a byte slice. Reads past the end return an error, never panic.

use std::fmt;

#[derive(Debug, Clone)]
pub struct Eof(pub usize);
impl fmt::Display for Eof {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "unexpected end of data at byte {}", self.0)
    }
}
impl std::error::Error for Eof {}

pub type R<T> = Result<T, Eof>;

pub struct Cur<'a> {
    pub b: &'a [u8],
    pub p: usize,
}

impl<'a> Cur<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Cur { b, p: 0 }
    }
    pub fn at(b: &'a [u8], p: usize) -> Self {
        Cur { b, p }
    }
    pub fn left(&self) -> usize {
        self.b.len().saturating_sub(self.p)
    }
    /// Each entry needs at least `width` on-disk bytes before its count can size a buffer.
    pub(crate) fn check_count(&self, count: usize, width: usize) -> R<usize> {
        if count.checked_mul(width).is_none_or(|bytes| bytes > self.left()) {
            return Err(Eof(self.p));
        }
        Ok(count)
    }
    pub(crate) fn u32_count(&mut self, width: usize) -> R<usize> {
        let count = self.u32()? as usize;
        self.check_count(count, width)
    }
    pub(crate) fn entries(&mut self, count: usize, width: usize) -> R<&'a [u8]> {
        self.check_count(count, width)?;
        self.bytes(count * width)
    }
    pub fn bytes(&mut self, n: usize) -> R<&'a [u8]> {
        if self.p + n > self.b.len() {
            return Err(Eof(self.p));
        }
        let s = &self.b[self.p..self.p + n];
        self.p += n;
        Ok(s)
    }
    pub fn skip(&mut self, n: usize) -> R<()> {
        self.bytes(n).map(|_| ())
    }
    pub fn u8(&mut self) -> R<u8> {
        Ok(self.bytes(1)?[0])
    }
    pub fn i8(&mut self) -> R<i8> {
        Ok(self.u8()? as i8)
    }
    pub fn u16(&mut self) -> R<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }
    pub fn i16(&mut self) -> R<i16> {
        Ok(self.u16()? as i16)
    }
    pub fn u32(&mut self) -> R<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> R<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn u64(&mut self) -> R<u64> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> R<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn vec3(&mut self) -> R<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    pub fn tag(&mut self) -> R<[u8; 4]> {
        Ok(self.bytes(4)?.try_into().unwrap())
    }
    /// uint32 length + chars.
    pub fn sized_string(&mut self) -> R<String> {
        let n = self.u32()? as usize;
        Ok(latin1(self.bytes(n)?))
    }
    /// uint8 length (including a NUL) + chars.
    pub fn export_string(&mut self) -> R<String> {
        let n = self.u8()? as usize;
        Ok(latin1(self.bytes(n)?))
    }
}

/// Bytes to a string, stopping at the first NUL. Game data is Windows-1252; Latin-1 is close enough for paths.
pub fn latin1(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    b[..end].iter().map(|&c| c as char).collect()
}

pub fn half(h: u16) -> f32 {
    let s = ((h >> 15) & 1) as u32;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x3ff) as u32;
    let bits = if e == 0 {
        if m == 0 {
            s << 31
        } else {
            // Subnormal: normalise.
            let mut e2 = 127 - 15 + 1;
            let mut m2 = m;
            while m2 & 0x400 == 0 {
                m2 <<= 1;
                e2 -= 1;
            }
            (s << 31) | ((e2 as u32) << 23) | ((m2 & 0x3ff) << 13)
        }
    } else if e == 31 {
        (s << 31) | 0x7f80_0000 | (m << 13)
    } else {
        (s << 31) | ((e + 127 - 15) << 23) | (m << 13)
    };
    f32::from_bits(bits)
}

#[cfg(test)]
mod tests {
    #[test]
    fn half_floats() {
        assert_eq!(super::half(0x3c00), 1.0);
        assert_eq!(super::half(0xc000), -2.0);
        assert_eq!(super::half(0x3800), 0.5);
        assert_eq!(super::half(0), 0.0);
    }
}
