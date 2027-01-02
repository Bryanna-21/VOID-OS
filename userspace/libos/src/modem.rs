//! Talking to a modem with AT commands (3GPP 27.007 and 27.005, text mode). Numbers and
//! message text are checked before they go into a command, so that neither can add a
//! command of its own.
use crate::ui::Text;
use crate::*;

/// Longest phone number dialled or stored.
pub const NUMBER_MAX: usize = 20;
/// Characters in one text message.
pub const SMS_MAX: usize = 160;
/// Longest line kept from the modem.
const LINE: usize = 192;
/// Ticks a command may take to be answered.
const PATIENCE: usize = 300;

/// A number as it may be dialled: digits, `*`, `#`, and `+` in front.
pub fn valid_number(n: &[u8]) -> bool {
    let digits = n.strip_prefix(b"+").unwrap_or(n);
    !digits.is_empty()
        && n.len() <= NUMBER_MAX
        && digits
            .iter()
            .all(|&b| b.is_ascii_digit() || b == b'*' || b == b'#')
}

/// Message text as it may be sent: printable ASCII, which excludes the bytes that end or
/// cancel a message.
pub fn valid_text(t: &[u8]) -> bool {
    !t.is_empty() && t.len() <= SMS_MAX && t.iter().all(|&b| (0x20..0x7f).contains(&b))
}

/// The `n`th quoted part of a line, from 0.
pub fn quoted(line: &[u8], n: usize) -> Option<&[u8]> {
    line.split(|&b| b == b'"').nth(2 * n + 1)
}

/// The number that follows `+CMGL: ` or `+CMTI: "SM",`.
pub fn index_of(line: &[u8], prefix: &[u8]) -> Option<u32> {
    let rest = line.strip_prefix(prefix)?;
    let digits: &[u8] = rest.split(|b| !b.is_ascii_digit()).next()?;
    core::str::from_utf8(digits).ok()?.parse().ok()
}

/// Puts the modem's bytes together into lines.
pub struct Lines {
    buf: [u8; LINE],
    len: usize,
}

impl Default for Lines {
    fn default() -> Self {
        Lines {
            buf: [0; LINE],
            len: 0,
        }
    }
}

impl Lines {
    /// Take one byte; returns the line it completed, if any, which may be empty.
    /// Over-long lines are cut.
    pub fn push(&mut self, b: u8) -> Option<&[u8]> {
        if b == b'\n' {
            let len = core::mem::take(&mut self.len);
            return Some(&self.buf[..len]);
        }
        if b != b'\r' && self.len < LINE {
            self.buf[self.len] = b;
            self.len += 1;
        }
        None
    }

    /// True if an unfinished line is the modem asking for a message's text.
    pub fn prompted(&self) -> bool {
        self.len > 0 && self.buf[0] == b'>'
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
}

/// How a command ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failed {
    /// There is no modem, or no permission to use it.
    Absent,
    /// It answered `ERROR`.
    Refused,
    /// It did not answer.
    Silent,
    /// The number or text may not be sent.
    Invalid,
}

impl Failed {
    pub fn describe(self) -> &'static str {
        match self {
            Failed::Absent => "NO MODEM",
            Failed::Refused => "THE MODEM REFUSED",
            Failed::Silent => "NO ANSWER FROM MODEM",
            Failed::Invalid => "NOT A VALID NUMBER OR TEXT",
        }
    }
}

/// A modem reached through `handle`, which must carry `RIGHT_PHONE`.
pub struct Modem {
    handle: usize,
    lines: Lines,
}

impl Modem {
    pub fn new(handle: usize) -> Modem {
        Modem {
            handle,
            lines: Lines::default(),
        }
    }

    pub fn present(&self) -> bool {
        modem_present(self.handle) == 1
    }

    fn send(&self, bytes: &[u8]) -> Result<(), Failed> {
        if modem_write(self.handle, bytes) == bytes.len() as isize {
            Ok(())
        } else {
            Err(Failed::Absent)
        }
    }

    /// Give every whole line that has arrived to `f`, without waiting.
    pub fn poll(&mut self, mut f: impl FnMut(&[u8])) {
        let mut buf = [0u8; 128];
        // Bounded, so a chattering modem cannot hold a screen up.
        for _ in 0..64 {
            let got = modem_read(self.handle, &mut buf);
            if got <= 0 {
                break;
            }
            for &b in &buf[..got as usize] {
                if let Some(line) = self.lines.push(b) {
                    f(line);
                }
            }
        }
    }

    /// Read until the modem says how the command went, or asks for text.
    fn finish(&mut self, want_prompt: bool, f: &mut dyn FnMut(&[u8])) -> Result<(), Failed> {
        let start = ticks();
        let mut buf = [0u8; 64];
        // The line after a listed message's header is its text, whatever it says.
        let mut body = false;
        loop {
            let got = modem_read(self.handle, &mut buf);
            if got < 0 {
                return Err(Failed::Absent);
            }
            let mut result = None;
            for &b in &buf[..got as usize] {
                let Some(line) = self.lines.push(b) else {
                    continue;
                };
                if core::mem::take(&mut body) {
                    f(line);
                } else if result.is_none() && line == b"OK" {
                    result = Some(Ok(()));
                } else if result.is_none()
                    && (line == b"ERROR"
                        || line.starts_with(b"+CME ERROR")
                        || line.starts_with(b"+CMS ERROR"))
                {
                    result = Some(Err(Failed::Refused));
                } else if !line.is_empty() {
                    body = line.starts_with(b"+CMGL: ");
                    f(line);
                }
            }
            if let Some(r) = result {
                return r;
            }
            if want_prompt && self.lines.prompted() {
                self.lines.clear();
                return Ok(());
            }
            if ticks() - start > PATIENCE {
                return Err(Failed::Silent);
            }
            if got == 0 {
                sleep(2);
            }
        }
    }

    /// Send a command and wait for its answer; other lines go to `f`.
    pub fn command(&mut self, command: &[u8], mut f: impl FnMut(&[u8])) -> Result<(), Failed> {
        let mut line = [0u8; 64];
        if command.len() >= line.len() {
            return Err(Failed::Invalid);
        }
        line[..command.len()].copy_from_slice(command);
        line[command.len()] = b'\r';
        self.send(&line[..=command.len()])?;
        self.finish(false, &mut f)
    }

    /// Make the modem ready for these apps: no echo, text messages, caller numbers.
    pub fn start(&mut self) -> Result<(), Failed> {
        // Whatever was said while nobody listened is old.
        self.poll(|_| {});
        self.lines.clear();
        for c in [&b"ATE0"[..], b"AT+CMGF=1", b"AT+CLIP=1"] {
            self.command(c, |_| {})?;
        }
        Ok(())
    }

    pub fn dial(&mut self, number: &[u8]) -> Result<(), Failed> {
        if !valid_number(number) {
            return Err(Failed::Invalid);
        }
        let number = core::str::from_utf8(number).map_err(|_| Failed::Invalid)?;
        let text = Text::of(format_args!("ATD{number};"));
        self.command(text.get(), |_| {})
    }

    /// Send one text message.
    pub fn send_sms(&mut self, number: &[u8], text: &[u8]) -> Result<(), Failed> {
        if !valid_number(number) || !valid_text(text) {
            return Err(Failed::Invalid);
        }
        let number = core::str::from_utf8(number).map_err(|_| Failed::Invalid)?;
        let head = Text::of(format_args!("AT+CMGS=\"{number}\"\r"));
        self.send(head.get())?;
        self.finish(true, &mut |_| {})?;
        let mut body = [0u8; SMS_MAX + 1];
        body[..text.len()].copy_from_slice(text);
        body[text.len()] = 0x1a; // Ctrl-Z sends it
        self.send(&body[..=text.len()])?;
        self.finish(false, &mut |_| {})
    }

    pub fn delete_sms(&mut self, index: u32) -> Result<(), Failed> {
        let text = Text::of(format_args!("AT+CMGD={index}"));
        self.command(text.get(), |_| {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_or_text_cannot_carry_a_command() {
        assert!(valid_number(b"+254712345678") && valid_number(b"*100#"));
        for bad in [
            &b""[..],
            b"+",
            b"07;ATH",
            b"07\r",
            b"07\"",
            b"1+2",
            b"123456789012345678901",
        ] {
            assert!(!valid_number(bad), "{bad:?}");
        }
        assert!(valid_text(b"hello, \"you\""));
        for bad in [&b""[..], b"a\x1ab", b"a\rAT", b"a\x1b", &[b'a'; 161]] {
            assert!(!valid_text(bad), "{bad:?}");
        }
    }

    #[test]
    fn lines_are_put_together_and_read() {
        let mut lines = Lines::default();
        let mut seen = 0;
        for &b in b"\r\n+CMGL: 3,\"REC READ\",\"+254700\",,\"27/01/02\"\r\nhi\r\n> " {
            if let Some(line) = lines.push(b)
                && !line.is_empty()
            {
                seen += 1;
                if seen == 1 {
                    assert_eq!(index_of(line, b"+CMGL: "), Some(3));
                    assert_eq!(quoted(line, 0), Some(&b"REC READ"[..]));
                    assert_eq!(quoted(line, 1), Some(&b"+254700"[..]));
                    assert_eq!(quoted(line, 5), None);
                } else {
                    assert_eq!(line, b"hi");
                }
            }
        }
        assert_eq!(seen, 2);
        assert!(lines.prompted());
        assert_eq!(index_of(b"+CMTI: \"SM\",", b"+CMTI: \"SM\","), None);
    }
}
