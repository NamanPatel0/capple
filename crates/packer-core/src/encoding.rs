//! Text encoding classification and safe read helpers.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

/// Reason content cannot be treated as UTF-8 text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodingRejection {
    /// Content contains NUL bytes and looks like binary data.
    Binary,
    /// Content is not valid UTF-8 text.
    InvalidEncoding,
}

/// Validate a complete byte buffer as UTF-8 text.
///
/// NUL bytes are treated as binary. Any invalid UTF-8 sequence is reported as
/// an encoding diagnostic rather than a generic I/O failure.
pub fn decode_text(bytes: &[u8]) -> Result<&str, EncodingRejection> {
    if bytes.contains(&0) {
        return Err(EncodingRejection::Binary);
    }
    std::str::from_utf8(bytes).map_err(|_| EncodingRejection::InvalidEncoding)
}

/// Validate an owned byte buffer as UTF-8 text without copying it again.
pub fn into_text(bytes: Vec<u8>) -> Result<String, EncodingRejection> {
    if bytes.contains(&0) {
        return Err(EncodingRejection::Binary);
    }
    String::from_utf8(bytes).map_err(|_| EncodingRejection::InvalidEncoding)
}

/// Classify a bounded prefix that may end in an incomplete UTF-8 sequence.
pub fn classify_prefix(bytes: &[u8]) -> Result<(), EncodingRejection> {
    if bytes.contains(&0) {
        return Err(EncodingRejection::Binary);
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => Ok(()),
        // A truncated multi-byte sequence at the end of the prefix is fine;
        // reading the rest of the file will reveal a real encoding error.
        Err(error) if error.error_len().is_none() => Ok(()),
        Err(_) => Err(EncodingRejection::InvalidEncoding),
    }
}

/// Sniff the first 8 KiB of a file for binary data or invalid UTF-8.
pub fn sniff_file(path: &Path) -> io::Result<Result<(), EncodingRejection>> {
    let mut file = fs::File::open(path)?;
    let mut buffer = [0u8; 8192];
    let count = file.read(&mut buffer)?;
    Ok(classify_prefix(&buffer[..count]))
}

/// Error returned while reading a text file.
#[derive(Debug)]
pub enum ReadTextError {
    /// The file could not be opened or read.
    Io(io::Error),
    /// The file contents were rejected as binary or non-UTF-8.
    Rejected(EncodingRejection),
    /// The file exceeded the caller-provided byte limit.
    TooLarge,
}

/// Read an entire file and validate it as UTF-8 text.
pub fn read_text_file(path: &Path) -> Result<String, ReadTextError> {
    let bytes = fs::read(path).map_err(ReadTextError::Io)?;
    into_text(bytes).map_err(ReadTextError::Rejected)
}

/// Read a file as UTF-8 text with a hard byte cap and a single early prefix check.
///
/// The file is opened once. Its declared size and the bounded prefix are checked
/// before reading the rest of the body so binary or oversized files exit early.
pub fn read_text_file_bounded(path: &Path, max_bytes: u64) -> Result<String, ReadTextError> {
    let mut file = File::open(path).map_err(ReadTextError::Io)?;
    let declared_size = file.metadata().map_err(ReadTextError::Io)?.len();
    if declared_size > max_bytes {
        return Err(ReadTextError::TooLarge);
    }

    let mut prefix = [0u8; 8192];
    let mut filled = 0usize;
    while filled < prefix.len() {
        match file.read(&mut prefix[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(ReadTextError::Io(error)),
        }
    }
    if filled as u64 > max_bytes {
        return Err(ReadTextError::TooLarge);
    }
    classify_prefix(&prefix[..filled]).map_err(ReadTextError::Rejected)?;

    let capacity = usize::try_from(
        declared_size
            .min(max_bytes.saturating_add(1))
            .max(filled as u64),
    )
    .unwrap_or(usize::MAX);
    let mut bytes = Vec::with_capacity(capacity);
    bytes.extend_from_slice(&prefix[..filled]);

    let remaining = max_bytes.saturating_add(1).saturating_sub(filled as u64);
    let mut limited = file.take(remaining);
    limited
        .read_to_end(&mut bytes)
        .map_err(ReadTextError::Io)?;
    if bytes.len() as u64 > max_bytes {
        return Err(ReadTextError::TooLarge);
    }
    into_text(bytes).map_err(ReadTextError::Rejected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_text_accepts_valid_utf8() {
        assert_eq!(
            decode_text("hello café\n".as_bytes()).unwrap(),
            "hello café\n"
        );
        assert_eq!(decode_text(b"").unwrap(), "");
    }

    #[test]
    fn decode_text_distinguishes_binary_and_invalid_encoding() {
        assert_eq!(decode_text(b"\x00\x01\x02"), Err(EncodingRejection::Binary));
        assert_eq!(
            decode_text(&[0xff, 0xfe, 0xfd]),
            Err(EncodingRejection::InvalidEncoding)
        );
    }

    #[test]
    fn prefix_classification_allows_truncated_utf8_tail() {
        // First two bytes of a three-byte sequence are an incomplete prefix.
        assert_eq!(classify_prefix(&[0xe2, 0x82]), Ok(()));
        assert_eq!(
            classify_prefix(&[0xff, 0xfe]),
            Err(EncodingRejection::InvalidEncoding)
        );
        assert_eq!(classify_prefix(b"text\0binary"), Err(EncodingRejection::Binary));
    }
}
