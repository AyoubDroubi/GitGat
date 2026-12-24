//! What this program and the supervisor of a command say to each other.
//!
//! The supervisor gets a random word on its command line. When the command has
//! ended it writes that word and the exit code to both output pipes. So the end
//! of the command is known also while other programs hold the pipes open, and a
//! supervisor that was killed cannot be taken for a command that has failed.

use std::{
    ffi::OsString,
    hash::{BuildHasher as _, RandomState},
    path::{Path, PathBuf},
};

/// Followed by the mode, the random word, the number of bytes meant for the
/// command's stdin ([`NO_STDIN`] if it has none), the command and its arguments.
pub(crate) const FLAG: &str = "--barrage-supervise";
pub(crate) const NO_STDIN: &str = "-";
/// Mode: end only when everything the command started has ended.
pub(crate) const STAY: &str = "stay";
/// Mode: end with the command.
pub(crate) const LEAVE: &str = "leave";

/// Most digits of an exit code, with sign and line end.
const CODE_LEN: usize = 12;

/// How one command is watched over.
pub(crate) struct Supervision {
    pub(crate) program: PathBuf,
    pub(crate) mode: &'static str,
    word: String,
}

impl Supervision {
    pub(crate) fn new(program: PathBuf, mode: &'static str) -> Self {
        let random = || RandomState::new().hash_one(std::process::id());
        let word = format!("{:016x}{:016x}", random(), random());
        Self {
            program,
            mode,
            word,
        }
    }

    pub(crate) fn arguments(
        &self,
        program: &Path,
        args: &[OsString],
        stdin: Option<usize>,
    ) -> Vec<OsString> {
        let stdin = stdin.map_or_else(|| NO_STDIN.to_owned(), |len| len.to_string());
        let own: [OsString; 5] = [
            FLAG.into(),
            self.mode.into(),
            (&self.word).into(),
            stdin.into(),
            program.into(),
        ];
        own.into_iter().chain(args.iter().cloned()).collect()
    }

    /// Finds the end of the command in one of its pipes.
    pub(crate) fn end(&self) -> End {
        End {
            mark: mark(&self.word),
            code: None,
        }
    }
}

fn mark(word: &str) -> Vec<u8> {
    format!("\0barrage-end {word} ").into_bytes()
}

/// What the supervisor writes when the command has ended.
pub(crate) fn end_line(word: &str, code: i32) -> Vec<u8> {
    [mark(word), format!("{code}\n").into_bytes()].concat()
}

#[derive(Clone)]
pub(crate) struct End {
    mark: Vec<u8>,
    /// The exit code, once the end was found.
    pub(crate) code: Option<i32>,
}

impl End {
    /// Looks at the last `new` bytes of `output`. If the command has ended
    /// there, cuts that off and is `true`.
    pub(crate) fn take_from(&mut self, output: &mut Vec<u8>, new: usize) -> bool {
        // It can have arrived in parts.
        let before = self.mark.len() + CODE_LEN;
        let from = output.len().saturating_sub(new + before);
        let Some(at) = output[from..]
            .windows(self.mark.len())
            .position(|w| w == self.mark)
        else {
            return false;
        };
        let at = from + at;
        let rest = &output[at + self.mark.len()..];
        self.code = rest
            .iter()
            .position(|b| *b == b'\n')
            .and_then(|end| std::str::from_utf8(&rest[..end]).ok()?.parse().ok());
        if self.code.is_some() {
            output.truncate(at);
        }
        self.code.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_is_found_in_any_number_of_parts() {
        let supervision = Supervision::new(PathBuf::from("x"), STAY);
        let line = end_line(&supervision.word, -1_073_741_510);
        for size in 1..=line.len() {
            let mut end = supervision.end();
            let mut output = b"text\0barrage-end ".to_vec();
            let mut found = false;
            for part in line.chunks(size) {
                assert!(!found);
                output.extend_from_slice(part);
                found = end.take_from(&mut output, part.len());
            }
            assert_eq!(end.code, Some(-1_073_741_510));
            assert_eq!(output, b"text\0barrage-end ");
        }
    }

    #[test]
    fn a_command_cannot_end_another_one() {
        let supervision = Supervision::new(PathBuf::from("x"), STAY);
        let other = Supervision::new(PathBuf::from("x"), STAY);
        let mut output = end_line(&other.word, 0);
        let new = output.len();
        assert!(!supervision.end().take_from(&mut output, new));
        assert_eq!(output.len(), new);
    }
}
