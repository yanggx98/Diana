//! Single-file binary emoji image pack (`*.pack`) reader and writer.
//!
//! Layout:
//! - 8 bytes: magic `"DIANAEP1"`
//! - 4 bytes: `u32` LE entry count
//! - `count` index records: `u16` LE key len + UTF-8 emoji + `u64` LE file offset + `u32` LE byte len
//! - concatenated PNG image payloads

use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Mutex,
};

const MAGIC: &[u8; 8] = b"DIANAEP1";

/// Random-access reader for a downloaded emoji pack file.
pub struct EmojiPack {
    file: Mutex<BufReader<File>>,
    index: HashMap<String, (u64, u32)>,
}

impl std::fmt::Debug for EmojiPack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmojiPack")
            .field("entries", &self.index.len())
            .finish()
    }
}

impl EmojiPack {
    /// Opens an existing pack file and reads only its index into memory.
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut reader = BufReader::new(File::open(path)?);
        let mut magic = [0u8; 8];
        reader.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid emoji pack header",
            ));
        }
        let count = read_u32(&mut reader)? as usize;
        let mut index = HashMap::with_capacity(count);
        for _ in 0..count {
            let key_len = read_u16(&mut reader)? as usize;
            let mut key_buf = vec![0u8; key_len];
            reader.read_exact(&mut key_buf)?;
            let key = String::from_utf8(key_buf)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            let offset = read_u64(&mut reader)?;
            let len = read_u32(&mut reader)?;
            index.insert(key, (offset, len));
        }
        Ok(Self {
            file: Mutex::new(reader),
            index,
        })
    }

    /// Writes `(emoji, png_bytes)` entries to `path`.
    pub fn write_pack<I>(path: &Path, entries: I) -> io::Result<()>
    where
        I: IntoIterator<Item = (String, Vec<u8>)>,
    {
        let items: Vec<(String, Vec<u8>)> = entries.into_iter().collect();
        let count = u32::try_from(items.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many emoji entries"))?;

        // Header (12 bytes) + index table size
        let mut header_size: u64 = 12;
        for (key, _) in &items {
            let key_len = u16::try_from(key.len())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "emoji key too long"))?;
            header_size += 2 + u64::from(key_len) + 8 + 4;
        }

        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut writer = BufWriter::new(File::create(path)?);
        writer.write_all(MAGIC)?;
        writer.write_all(&count.to_le_bytes())?;

        let mut offset = header_size;
        for (key, bytes) in &items {
            let key_len = key.len() as u16;
            let data_len = u32::try_from(bytes.len()).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "emoji image too large")
            })?;
            writer.write_all(&key_len.to_le_bytes())?;
            writer.write_all(key.as_bytes())?;
            writer.write_all(&offset.to_le_bytes())?;
            writer.write_all(&data_len.to_le_bytes())?;
            offset += u64::from(data_len);
        }
        for (_, bytes) in &items {
            writer.write_all(bytes)?;
        }
        writer.flush()?;
        Ok(())
    }

    /// Number of emojis in this pack.
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// Whether this pack has no entries.
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Whether the pack contains an image for `emoji`.
    pub fn contains(&self, emoji: &str) -> bool {
        self.index.contains_key(emoji)
    }

    /// Reads the PNG bytes for `emoji`, if present.
    pub fn get(&self, emoji: &str) -> Option<Vec<u8>> {
        let &(offset, len) = self.index.get(emoji)?;
        let mut reader = self.file.lock().ok()?;
        reader.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0u8; len as usize];
        reader.read_exact(&mut buf).ok()?;
        Some(buf)
    }
}

/// Formats `emoji` as lowercase hex codepoints joined by `_` without `U+FE0F` (Noto Emoji style).
pub fn noto_codepoints(emoji: &str) -> String {
    emoji
        .chars()
        .filter(|&c| c != '\u{FE0F}')
        .map(|c| format!("{:x}", c as u32))
        .collect::<Vec<_>>()
        .join("_")
}

/// Formats `emoji` as lowercase hex codepoints joined by `-` (Twemoji style).
pub fn twemoji_codepoints(emoji: &str) -> String {
    let has_zwj = emoji.contains('\u{200D}');
    emoji
        .chars()
        .filter(|&c| has_zwj || c != '\u{FE0F}')
        .map(|c| format!("{:x}", c as u32))
        .collect::<Vec<_>>()
        .join("-")
}

fn read_u16(r: &mut impl Read) -> io::Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}

fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64(r: &mut impl Read) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn write_and_read_pack_roundtrips() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("test.pack");
        EmojiPack::write_pack(
            &path,
            [
                ("🚀".to_owned(), vec![1, 2, 3, 4]),
                ("📚".to_owned(), vec![5, 6, 7]),
            ],
        )
        .unwrap();

        let pack = EmojiPack::open(&path).unwrap();
        assert_eq!(pack.len(), 2);
        assert!(pack.contains("🚀"));
        assert_eq!(pack.get("🚀").as_deref(), Some(&[1, 2, 3, 4][..]));
        assert_eq!(pack.get("📚").as_deref(), Some(&[5, 6, 7][..]));
        assert_eq!(pack.get("😀"), None);
    }

    #[test]
    fn invalid_header_is_rejected() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("bad.pack");
        std::fs::write(&path, b"not a pack").unwrap();
        assert!(EmojiPack::open(&path).is_err());
    }

    #[test]
    fn codepoint_formatters_match_upstream_names() {
        assert_eq!(noto_codepoints("🚀"), "1f680");
        assert_eq!(noto_codepoints("❤️"), "2764");
        assert_eq!(noto_codepoints("👨‍👩‍👧"), "1f468_200d_1f469_200d_1f467");

        assert_eq!(twemoji_codepoints("🚀"), "1f680");
        assert_eq!(twemoji_codepoints("❤️"), "2764");
        assert_eq!(twemoji_codepoints("👨‍👩‍👧"), "1f468-200d-1f469-200d-1f467");
    }
}
