//! What the written-out protocols are made of: each field put into a
//! message or got from one, at `at`, little-endian. A put that does not
//! fit, or a get past the end or of text that is not UTF-8, is None.

fn put(out: &mut [u8], at: &mut usize, bytes: &[u8]) -> Option<()> {
    out.get_mut(*at..at.checked_add(bytes.len())?)?.copy_from_slice(bytes);
    *at += bytes.len();
    Some(())
}

fn get<'a>(message: &'a [u8], at: &mut usize, length: usize) -> Option<&'a [u8]> {
    let bytes = message.get(*at..at.checked_add(length)?)?;
    *at += length;
    Some(bytes)
}

pub fn put_u8(out: &mut [u8], at: &mut usize, value: u8) -> Option<()> {
    put(out, at, &[value])
}

pub fn put_u16(out: &mut [u8], at: &mut usize, value: u16) -> Option<()> {
    put(out, at, &value.to_le_bytes())
}

pub fn put_u32(out: &mut [u8], at: &mut usize, value: u32) -> Option<()> {
    put(out, at, &value.to_le_bytes())
}

pub fn put_u64(out: &mut [u8], at: &mut usize, value: u64) -> Option<()> {
    put(out, at, &value.to_le_bytes())
}

pub fn put_i64(out: &mut [u8], at: &mut usize, value: i64) -> Option<()> {
    put(out, at, &value.to_le_bytes())
}

pub fn put_bytes8(out: &mut [u8], at: &mut usize, value: &[u8]) -> Option<()> {
    put_u8(out, at, u8::try_from(value.len()).ok()?)?;
    put(out, at, value)
}

pub fn put_text8(out: &mut [u8], at: &mut usize, value: &str) -> Option<()> {
    put_bytes8(out, at, value.as_bytes())
}

pub fn put_text16(out: &mut [u8], at: &mut usize, value: &str) -> Option<()> {
    put_u16(out, at, u16::try_from(value.len()).ok()?)?;
    put(out, at, value.as_bytes())
}

pub fn put_bytes(out: &mut [u8], at: &mut usize, value: &[u8]) -> Option<()> {
    put(out, at, value)
}

pub fn put_text(out: &mut [u8], at: &mut usize, value: &str) -> Option<()> {
    put(out, at, value.as_bytes())
}

pub fn get_u8(message: &[u8], at: &mut usize) -> Option<u8> {
    Some(get(message, at, 1)?[0])
}

pub fn get_u16(message: &[u8], at: &mut usize) -> Option<u16> {
    Some(u16::from_le_bytes(get(message, at, 2)?.try_into().ok()?))
}

pub fn get_u32(message: &[u8], at: &mut usize) -> Option<u32> {
    Some(u32::from_le_bytes(get(message, at, 4)?.try_into().ok()?))
}

pub fn get_u64(message: &[u8], at: &mut usize) -> Option<u64> {
    Some(u64::from_le_bytes(get(message, at, 8)?.try_into().ok()?))
}

pub fn get_i64(message: &[u8], at: &mut usize) -> Option<i64> {
    Some(i64::from_le_bytes(get(message, at, 8)?.try_into().ok()?))
}

pub fn get_bytes8<'a>(message: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let length = usize::from(get_u8(message, at)?);
    get(message, at, length)
}

pub fn get_text8<'a>(message: &'a [u8], at: &mut usize) -> Option<&'a str> {
    core::str::from_utf8(get_bytes8(message, at)?).ok()
}

pub fn get_text16<'a>(message: &'a [u8], at: &mut usize) -> Option<&'a str> {
    let length = usize::from(get_u16(message, at)?);
    core::str::from_utf8(get(message, at, length)?).ok()
}

pub fn get_bytes<'a>(message: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let length = message.len().checked_sub(*at)?;
    get(message, at, length)
}

pub fn get_text<'a>(message: &'a [u8], at: &mut usize) -> Option<&'a str> {
    core::str::from_utf8(get_bytes(message, at)?).ok()
}

/// `words`: texts each ending in a zero byte, to the end - as bytes; read
/// them with `abi::arguments::decode`, or `words`.
pub fn put_words(out: &mut [u8], at: &mut usize, value: &[u8]) -> Option<()> {
    put(out, at, value)
}

pub fn get_words<'a>(message: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let bytes = get_bytes(message, at)?;
    // Each must end in a zero byte, and be text.
    (bytes.is_empty() || bytes.last() == Some(&0)).then_some(())?;
    words(bytes).all(|word| word.is_some()).then_some(bytes)
}

/// The texts of a `words` field.
pub fn words(bytes: &[u8]) -> impl Iterator<Item = Option<&str>> {
    bytes.split(|&b| b == 0).take(bytes.iter().filter(|&&b| b == 0).count()).map(|word| core::str::from_utf8(word).ok())
}
