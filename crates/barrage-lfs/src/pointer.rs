//! Git LFS pointer files.

/// Largest file that can be a pointer (the limit git-lfs itself uses).
pub const MAX_POINTER_BYTES: u64 = 1024;

const VERSIONS: [&str; 3] = [
    "https://git-lfs.github.com/spec/v1",
    // Written by pre-1.0 releases; git-lfs still reads them.
    "https://hawser.github.com/spec/v1",
    "http://git-media.io/v/2",
];

/// Size of the real file if `bytes` is an LFS pointer, else `None`.
pub fn pointer_size(bytes: &[u8]) -> Option<u64> {
    if bytes.len() as u64 > MAX_POINTER_BYTES {
        return None;
    }
    let mut lines = std::str::from_utf8(bytes).ok()?.trim_end().lines();
    let version = lines.next()?.strip_prefix("version ")?;
    if !VERSIONS.contains(&version) {
        return None;
    }
    let (mut size, mut has_oid) = (None, false);
    for line in lines {
        let (key, value) = line.split_once(' ')?;
        match key {
            "oid" => {
                let hex = value.strip_prefix("sha256:")?;
                has_oid = hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit());
            }
            "size" if value.bytes().all(|b| b.is_ascii_digit()) => size = value.parse().ok(),
            _ if key.starts_with("ext-") => {}
            _ => return None,
        }
    }
    size.filter(|_| has_oid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pointer(size: &str) -> Vec<u8> {
        format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize {size}\n",
            "a".repeat(64)
        )
        .into_bytes()
    }

    #[test]
    fn only_complete_pointers_have_a_size() {
        assert_eq!(pointer_size(&pointer("0")), Some(0));
        assert_eq!(pointer_size(&pointer("5368709120")), Some(5_368_709_120));
        assert_eq!(pointer_size(&pointer("+5")), None);
        assert_eq!(pointer_size(&pointer("-5")), None);
        assert_eq!(pointer_size(&pointer("99999999999999999999999")), None);
        assert_eq!(pointer_size(b""), None);
        assert_eq!(pointer_size(b"size 5\n"), None);
        assert_eq!(
            pointer_size(b"version https://git-lfs.github.com/spec/v1\nsize 5\n"),
            None
        );
        let mut long = pointer("5");
        long.resize(2000, b'\n');
        assert_eq!(pointer_size(&long), None);
    }
}
