//! One JSON object per line, with the keys in the order the caller gave them.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub enum Field {
    Text(String),
    Number(u64),
    Flag(bool),
}

impl From<&str> for Field {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for Field {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<u64> for Field {
    fn from(value: u64) -> Self {
        Self::Number(value)
    }
}

impl From<bool> for Field {
    fn from(value: bool) -> Self {
        Self::Flag(value)
    }
}

fn quote(text: &str, out: &mut String) {
    out.push('"');
    for letter in text.chars() {
        match letter {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", u32::from(control)));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

/// The line for one event: the time in milliseconds, the event name, then the fields.
pub fn render(time: u64, event: &str, fields: &[(&str, Field)]) -> String {
    let mut line = format!("{{\"t\":{time},\"event\":");
    quote(event, &mut line);
    for (name, value) in fields {
        line.push(',');
        quote(name, &mut line);
        line.push(':');
        match value {
            Field::Text(text) => quote(text, &mut line),
            Field::Number(number) => line.push_str(&number.to_string()),
            Field::Flag(flag) => line.push_str(if *flag { "true" } else { "false" }),
        }
    }
    line.push('}');
    line
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// Where the lines go: standard output, or a file that is appended to.
pub struct Log {
    sink: Box<dyn Write>,
    failed: bool,
}

impl Log {
    pub fn stdout() -> Self {
        Self {
            sink: Box::new(io::stdout()),
            failed: false,
        }
    }

    pub fn file(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self {
            sink: Box::new(file),
            failed: false,
        })
    }

    /// Writes and flushes one line. A line that could not be written is
    /// remembered, so the command can fail instead of losing evidence quietly.
    pub fn write(&mut self, event: &str, fields: &[(&str, Field)]) {
        let line = render(now_millis(), event, fields);
        if writeln!(self.sink, "{line}")
            .and_then(|()| self.sink.flush())
            .is_err()
        {
            self.failed = true;
        }
    }

    pub fn failed(&self) -> bool {
        self.failed
    }
}
