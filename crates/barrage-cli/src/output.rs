//! What reaches stdout and stderr. A command builds its whole answer first and
//! it is written once, so stdout never holds half an answer or two.

use std::io::{self, Write};

use barrage_git::AffectedFile;
use barrage_process::redact;
use serde::Serialize;
use serde_json::ser::{CompactFormatter, Formatter};

use crate::codes::{FAILED, Failure};

/// The answer of a successful command: data for programs, text for people.
pub trait Reply: Send {
    fn json(&self) -> serde_json::Result<Vec<u8>>;
    fn text(&self) -> String;
}

/// A [`Reply`] from serialisable data and a function that words it.
pub struct View<T> {
    pub data: T,
    pub text: fn(&T) -> String,
}

impl<T: Serialize + Send> Reply for View<T> {
    fn json(&self) -> serde_json::Result<Vec<u8>> {
        #[derive(Serialize)]
        struct Envelope<'a, T> {
            ok: bool,
            data: &'a T,
        }
        ascii_json(&Envelope {
            ok: true,
            data: &self.data,
        })
    }

    fn text(&self) -> String {
        (self.text)(&self.data)
    }
}

pub fn reply<T: Serialize + Send + 'static>(data: T, text: fn(&T) -> String) -> Box<dyn Reply> {
    Box::new(View { data, text })
}

/// Everything the process still has to do.
#[derive(Debug, Default)]
pub struct Finished {
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub exit: u8,
}

pub fn finish(result: Result<Box<dyn Reply>, Failure>, json: bool) -> Finished {
    let result = result.and_then(|reply| {
        if json {
            reply.json().map_err(|e| {
                Failure::new(
                    crate::codes::Code::Internal,
                    format!("the answer could not be written as JSON: {e}"),
                )
            })
        } else {
            Ok(reply.text().into_bytes())
        }
    });
    match result {
        Ok(stdout) => Finished {
            stdout,
            ..Finished::default()
        },
        Err(failure) => failed(&failure, json),
    }
}

#[derive(Serialize)]
struct FailureEnvelope<'a> {
    ok: bool,
    error: ErrorBody<'a>,
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    code: &'a str,
    message: &'a str,
    hint: &'a str,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    files: &'a [AffectedFile],
}

pub fn failed(failure: &Failure, json: bool) -> Finished {
    let message = redact(&failure.message);
    let (code, hint) = (failure.code.as_str(), failure.code.hint());
    let exit = failure.code.exit();
    if json {
        let document = FailureEnvelope {
            ok: false,
            error: ErrorBody {
                code,
                message: &message,
                hint,
                files: &failure.files,
            },
        };
        Finished {
            // Strings and flags only: this cannot fail, and if it did the exit code
            // would still be right.
            stdout: ascii_json(&document).unwrap_or_default(),
            stderr: String::new(),
            exit,
        }
    } else {
        Finished {
            stdout: Vec::new(),
            stderr: format!("error[{code}]: {}\nhint: {hint}\n", clean_lines(&message)),
            exit,
        }
    }
}

impl Finished {
    /// Writes both streams and returns the exit code. A reader that went away
    /// (`barrage log | head`) changes nothing: the exit code still tells what
    /// the command did. Any other write error turns success into failure.
    pub fn write(mut self) -> u8 {
        if !self.stdout.is_empty() && !self.stdout.ends_with(b"\n") {
            self.stdout.push(b'\n');
        }
        let mut out = io::stdout().lock();
        let written = out.write_all(&self.stdout).and_then(|()| out.flush());
        if let Err(e) = written
            && e.kind() != io::ErrorKind::BrokenPipe
        {
            self.stderr
                .push_str(&format!("error[io]: could not write the answer: {e}\n"));
            self.exit = self.exit.max(FAILED);
        }
        note(&self.stderr);
        self.exit
    }
}

/// Writes to stderr; a closed stderr is not a reason to fail (or to panic, as
/// `eprintln!` would).
pub fn note(text: &str) {
    let _ = io::stderr().lock().write_all(text.as_bytes());
}

/// JSON in ASCII only: other characters become `\uXXXX`. Any JSON parser gives
/// the same text back, and it survives consoles that decode program output
/// with an old code page (Windows PowerShell 5.1), which would garble Arabic
/// file names in UTF-8.
pub fn ascii_json(value: &impl Serialize) -> serde_json::Result<Vec<u8>> {
    struct Ascii(CompactFormatter);
    impl Formatter for Ascii {
        fn write_string_fragment<W: ?Sized + Write>(
            &mut self,
            writer: &mut W,
            fragment: &str,
        ) -> io::Result<()> {
            let mut rest = fragment;
            while let Some(at) = rest.find(|c: char| !c.is_ascii()) {
                self.0.write_string_fragment(writer, &rest[..at])?;
                let Some(c) = rest[at..].chars().next() else {
                    break;
                };
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(writer, "\\u{unit:04x}")?;
                }
                rest = &rest[at + c.len_utf8()..];
            }
            self.0.write_string_fragment(writer, rest)
        }
    }
    let mut out = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, Ascii(CompactFormatter));
    value.serialize(&mut serializer)?;
    Ok(out)
}

/// One line of text for a terminal: control characters (a file name may hold
/// escape sequences) are shown, not sent.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() && c != '\t' {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// [`clean`], keeping the line structure.
pub fn clean_lines(text: &str) -> String {
    text.lines().map(clean).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_ascii_and_means_the_same() {
        let text = "Content/مستوى 1/\"v2\"\\\n\u{1}😀.uasset";
        let bytes = ascii_json(&[text]).unwrap();
        assert!(bytes.is_ascii());
        let back: Vec<String> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(back, [text]);
    }

    #[test]
    fn control_characters_never_reach_a_terminal() {
        assert_eq!(clean("a\u{1b}[31mb\nc"), "a\\u{1b}[31mb\\nc");
        assert_eq!(clean_lines("مستوى\r\nb"), "مستوى\nb");
    }
}
