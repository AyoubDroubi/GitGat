//! How far git and Git LFS are, read from what they write to stderr.

use std::{fmt, sync::Arc};

/// What a command is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Counting and packing, here or on the server.
    Preparing,
    Receiving,
    ReceivingAssets,
    Sending,
    SendingAssets,
    /// Working out the files that were sent as differences.
    Unpacking,
    /// Replacing the files in the folder.
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub step: Step,
    pub percent: Option<u8>,
    /// Objects or files.
    pub done: u64,
    pub total: Option<u64>,
    /// Transferred so far. Nobody says how much there will be.
    pub bytes: Option<u64>,
}

/// Hears every [`Progress`] of a command, on the thread that runs it.
#[derive(Clone)]
pub struct OnProgress(Arc<dyn Fn(Progress) + Send + Sync>);

impl OnProgress {
    pub fn new(hear: impl Fn(Progress) + Send + Sync + 'static) -> Self {
        Self(Arc::new(hear))
    }

    /// Reports the last whole piece of `text` from `from` on, and returns
    /// where the next look starts.
    pub(crate) fn look(&self, text: &[u8], from: usize) -> usize {
        // The end of a supervised command is cut off again.
        let from = from.min(text.len());
        let new = &text[from..];
        let Some(end) = new.iter().rposition(|b| matches!(b, b'\r' | b'\n')) else {
            return from;
        };
        let found = String::from_utf8_lossy(&new[..end])
            .rsplit(['\r', '\n'])
            .find_map(parse);
        if let Some(progress) = found {
            (self.0)(progress);
        }
        from + end + 1
    }
}

impl fmt::Debug for OnProgress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OnProgress")
    }
}

/// `text` without the lines about progress: what is left is for a person.
pub(crate) fn without(text: &str) -> String {
    let kept: Vec<&str> = text
        .split(['\r', '\n'])
        .filter(|line| !line.trim().is_empty() && parse(line).is_none())
        .map(str::trim_end)
        .collect();
    if kept.is_empty() {
        return String::new();
    }
    kept.join("\n") + "\n"
}

/// `Receiving objects:  45% (412/900), 12.00 MiB | 2.00 MiB/s`.
fn parse(line: &str) -> Option<Progress> {
    let line = line.trim();
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    let (title, rest) = line.split_once(": ")?;
    let step = match title {
        "Enumerating objects" | "Counting objects" | "Compressing objects" => Step::Preparing,
        "Receiving objects" | "Unpacking objects" => Step::Receiving,
        "Filtering content" | "Downloading LFS objects" => Step::ReceivingAssets,
        "Writing objects" => Step::Sending,
        "Uploading LFS objects" => Step::SendingAssets,
        "Resolving deltas" => Step::Unpacking,
        "Updating files" | "Checking out LFS objects" => Step::Files,
        _ => return None,
    };
    let rest = rest.trim_start();
    let Some((percent, rest)) = rest.split_once("% (") else {
        // `Enumerating objects: 5, done.`
        let done = rest.split([',', ' ']).next()?.parse().ok()?;
        return Some(Progress {
            step,
            percent: None,
            done,
            total: None,
            bytes: None,
        });
    };
    let (count, rest) = rest.split_once(')')?;
    let (done, total) = count.split_once('/')?;
    Some(Progress {
        step,
        percent: Some(percent.trim().parse::<u8>().ok()?.min(100)),
        done: done.parse().ok()?,
        total: Some(total.parse().ok()?),
        bytes: rest.strip_prefix(", ").and_then(size),
    })
}

/// `12.00 MiB` of git, `12 MB` of Git LFS.
fn size(text: &str) -> Option<u64> {
    let mut words = text.split([' ', '|', ',']).filter(|w| !w.is_empty());
    let number: f64 = words.next()?.parse().ok()?;
    let unit = match words.next()? {
        "bytes" | "byte" | "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some((number * unit) as u64)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn reads_what_git_and_lfs_write() {
        let all = |line: &str| {
            let p = parse(line).unwrap();
            (p.step, p.percent, p.done, p.total, p.bytes)
        };
        assert_eq!(
            all("Receiving objects:  45% (412/900), 12.00 MiB | 2.00 MiB/s"),
            (Step::Receiving, Some(45), 412, Some(900), Some(12 << 20))
        );
        assert_eq!(
            all("Writing objects: 100% (3/3), 245 bytes | 245.00 KiB/s, done."),
            (Step::Sending, Some(100), 3, Some(3), Some(245))
        );
        assert_eq!(
            all("Uploading LFS objects:  50% (1/2), 10 MB | 1.2 MB/s"),
            (Step::SendingAssets, Some(50), 1, Some(2), Some(10_000_000))
        );
        assert_eq!(
            all("Updating files:  7% (70/1000)"),
            (Step::Files, Some(7), 70, Some(1000), None)
        );
        assert_eq!(
            all("remote: Enumerating objects: 5, done."),
            (Step::Preparing, None, 5, None, None)
        );
        for other in [
            "error: unable to unlink old 'Receiving objects': Permission denied",
            "remote: error: File big.bin is 120.00 MB; this exceeds the limit",
            "Receiving objects: soon",
            "",
        ] {
            assert_eq!(parse(other), None, "{other}");
        }
    }

    #[test]
    fn what_is_left_is_for_a_person() {
        let text = "remote: Counting objects:  50% (1/2)\rremote: Counting objects: 100% (2/2), done.\n\
                    Updating files:  50% (1/2)\rerror: unable to create file a: Permission denied\r\nfatal: stopped\n";
        assert_eq!(
            without(text),
            "error: unable to create file a: Permission denied\nfatal: stopped\n"
        );
        assert_eq!(without("Updating files: 100% (2/2), done.\n"), "");
    }

    #[test]
    fn a_piece_that_is_not_whole_yet_waits() {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let into = heard.clone();
        let on = OnProgress::new(move |p| into.lock().unwrap().push(p.percent));
        let mut text =
            b"Updating files:  1% (1/100)\rUpdating files:  2% (2/100)\rUpdating fi".to_vec();
        let at = on.look(&text, 0);
        text.extend_from_slice(b"les:  3% (3/100)");
        assert_eq!(on.look(&text, at), at);
        text.push(b'\r');
        assert_eq!(on.look(&text, at), text.len());
        assert_eq!(*heard.lock().unwrap(), [Some(2), Some(3)]);
    }
}
