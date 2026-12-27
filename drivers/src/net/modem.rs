//! Cellular modems that speak AT commands (3GPP TS 27.007 and 27.005) over a serial
//! line. Phones whose modem uses a maker's private interface are not covered.
use crate::{Error, Result};
use alloc::string::String;
use alloc::vec::Vec;

pub trait Serial {
    fn write(&mut self, data: &[u8]) -> Result<()>;
    /// The next byte, or `None` if none arrived within `timeout_ms`.
    fn read(&mut self, timeout_ms: u32) -> Result<Option<u8>>;
}

/// Longest reply line and number of lines accepted.
const LINE: usize = 512;
const LINES: usize = 64;
const SHORT: u32 = 2_000;
const LONG: u32 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    None,
    Home,
    Searching,
    Denied,
    Roaming,
    Unknown,
}

pub struct Modem<S> {
    pub serial: S,
}

/// Digits with an optional leading '+': nothing that could end the command early.
fn number(n: &str) -> Result<&str> {
    let digits = n.strip_prefix('+').unwrap_or(n);
    if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Invalid);
    }
    Ok(n)
}

impl<S: Serial> Modem<S> {
    fn line(&mut self, timeout: u32) -> Result<String> {
        let mut line = Vec::new();
        loop {
            match self.serial.read(timeout)? {
                None => return Err(Error::Timeout),
                Some(b'\n') if !line.is_empty() => {
                    return Ok(String::from_utf8_lossy(&line).into_owned());
                }
                Some(b'\r' | b'\n') => {}
                Some(b) if line.len() < LINE => line.push(b),
                Some(_) => return Err(Error::Protocol),
            }
        }
    }

    /// The lines up to the final `OK`.
    fn reply(&mut self, timeout: u32) -> Result<Vec<String>> {
        let mut lines = Vec::new();
        loop {
            let line = self.line(timeout)?;
            if line == "OK" {
                return Ok(lines);
            }
            if line == "ERROR" || line == "NO CARRIER" || line == "BUSY" {
                return Err(Error::Device(0));
            }
            if let Some(code) = line
                .strip_prefix("+CME ERROR:")
                .or_else(|| line.strip_prefix("+CMS ERROR:"))
            {
                return Err(Error::Device(code.trim().parse().unwrap_or(0)));
            }
            if lines.len() >= LINES {
                return Err(Error::Protocol);
            }
            lines.push(line);
        }
    }

    fn command(&mut self, text: &str, timeout: u32) -> Result<Vec<String>> {
        if text.contains(['\r', '\n']) {
            return Err(Error::Invalid);
        }
        self.serial.write(text.as_bytes())?;
        self.serial.write(b"\r")?;
        let mut lines = self.reply(timeout)?;
        // Echo may still be on.
        lines.retain(|l| l != text);
        Ok(lines)
    }

    /// The text after `prefix` in the reply to `command`.
    fn value(&mut self, command: &str, prefix: &str) -> Result<String> {
        self.command(command, SHORT)?
            .iter()
            .find_map(|l| l.strip_prefix(prefix).map(|v| v.trim().into()))
            .ok_or(Error::Protocol)
    }

    /// Check that a modem answers, and stop it echoing.
    pub fn new(serial: S) -> Result<Self> {
        let mut modem = Modem { serial };
        modem.command("ATE0", SHORT)?;
        Ok(modem)
    }

    pub fn sim_ready(&mut self) -> Result<bool> {
        Ok(self.value("AT+CPIN?", "+CPIN:")? == "READY")
    }

    /// Signal strength in dBm, or `None` if not known.
    pub fn signal_dbm(&mut self) -> Result<Option<i32>> {
        let v = self.value("AT+CSQ", "+CSQ:")?;
        let rssi: i32 = v
            .split(',')
            .next()
            .and_then(|s| s.trim().parse().ok())
            .ok_or(Error::Protocol)?;
        Ok((0..=31).contains(&rssi).then(|| -113 + 2 * rssi))
    }

    pub fn registration(&mut self) -> Result<Registration> {
        let v = self.value("AT+CREG?", "+CREG:")?;
        Ok(match v.split(',').nth(1).map(str::trim) {
            Some("0") => Registration::None,
            Some("1") => Registration::Home,
            Some("2") => Registration::Searching,
            Some("3") => Registration::Denied,
            Some("5") => Registration::Roaming,
            Some("4") => Registration::Unknown,
            _ => return Err(Error::Protocol),
        })
    }

    pub fn operator(&mut self) -> Result<Option<String>> {
        let v = self.value("AT+COPS?", "+COPS:")?;
        Ok(v.split('"').nth(1).map(String::from))
    }

    /// Send a text message of at most 160 plain characters.
    pub fn send_sms(&mut self, to: &str, text: &str) -> Result<()> {
        let to = number(to)?;
        // Only characters that mean the same in the modem's default alphabet.
        let plain = |c: u8| c.is_ascii_alphanumeric() || b" !\"#%&'()*+,-./:;<=>?\n".contains(&c);
        if text.is_empty() || text.len() > 160 || !text.bytes().all(plain) {
            return Err(Error::Invalid);
        }
        self.command("AT+CMGF=1", SHORT)?;
        self.serial.write(b"AT+CMGS=\"")?;
        self.serial.write(to.as_bytes())?;
        self.serial.write(b"\"\r")?;
        // The modem asks for the text with "> ".
        let mut seen = 0;
        loop {
            match self.serial.read(SHORT)? {
                None => return Err(Error::Timeout),
                Some(b'>') => break,
                Some(_) if seen < LINE => seen += 1,
                Some(_) => return Err(Error::Protocol),
            }
        }
        self.serial.write(text.as_bytes())?;
        self.serial.write(&[0x1a])?;
        self.reply(LONG).map(drop)
    }

    /// Start a voice call. Audio routing is up to the board.
    pub fn dial(&mut self, to: &str) -> Result<()> {
        let command = alloc::format!("ATD{};", number(to)?);
        self.command(&command, LONG).map(drop)
    }

    pub fn answer(&mut self) -> Result<()> {
        self.command("ATA", LONG).map(drop)
    }

    pub fn hang_up(&mut self) -> Result<()> {
        self.command("ATH", SHORT).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Answers each complete command from a script.
    #[derive(Default)]
    struct Scripted {
        script: VecDeque<(&'static str, &'static str)>,
        pending: Vec<u8>,
        output: VecDeque<u8>,
    }

    impl Serial for Scripted {
        fn write(&mut self, data: &[u8]) -> Result<()> {
            self.pending.extend_from_slice(data);
            if matches!(self.pending.last(), Some(b'\r' | 0x1a)) {
                let (expected, reply) = self.script.pop_front().expect("unexpected command");
                assert_eq!(String::from_utf8_lossy(&self.pending), expected);
                self.pending.clear();
                self.output.extend(reply.bytes());
            }
            Ok(())
        }
        fn read(&mut self, _: u32) -> Result<Option<u8>> {
            Ok(self.output.pop_front())
        }
    }

    #[test]
    fn status_messages_and_calls() {
        let script = [
            ("ATE0\r", "ATE0\r\r\nOK\r\n"),
            ("AT+CPIN?\r", "\r\n+CPIN: READY\r\n\r\nOK\r\n"),
            ("AT+CSQ\r", "+CSQ: 20,99\r\nOK\r\n"),
            ("AT+CSQ\r", "+CSQ: 99,99\r\nOK\r\n"),
            ("AT+CREG?\r", "+CREG: 0,5\r\nOK\r\n"),
            ("AT+COPS?\r", "+COPS: 0,0,\"Safaricom\",7\r\nOK\r\n"),
            ("AT+CMGF=1\r", "OK\r\n"),
            ("AT+CMGS=\"+254700000000\"\r", "\r\n> "),
            ("Habari!\u{1a}", "+CMGS: 4\r\nOK\r\n"),
            ("ATD0700000000;\r", "OK\r\n"),
            ("ATH\r", "+CME ERROR: 3\r\n"),
        ];
        let mut m = Modem::new(Scripted {
            script: script.into(),
            ..Scripted::default()
        })
        .unwrap();
        assert_eq!(m.sim_ready(), Ok(true));
        assert_eq!(m.signal_dbm(), Ok(Some(-73)));
        assert_eq!(m.signal_dbm(), Ok(None));
        assert_eq!(m.registration(), Ok(Registration::Roaming));
        assert_eq!(m.operator(), Ok(Some("Safaricom".into())));
        m.send_sms("+254700000000", "Habari!").unwrap();
        m.dial("0700000000").unwrap();
        assert_eq!(m.hang_up(), Err(Error::Device(3)));
        // Nothing that could smuggle in a second command is sent.
        assert_eq!(m.dial("1;\rATD999"), Err(Error::Invalid));
        assert_eq!(m.send_sms("12", "a\u{1b}b"), Err(Error::Invalid));
        assert!(m.serial.script.is_empty());
    }

    #[test]
    fn a_silent_modem_times_out() {
        let script = [("ATE0\r", "")];
        let r = Modem::new(Scripted {
            script: script.into(),
            ..Scripted::default()
        });
        assert!(matches!(r, Err(Error::Timeout)));
    }
}
