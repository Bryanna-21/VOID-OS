//! A pocket calculator on whole numbers: digits, `+ - * /`, `=` and `C`.

#[derive(Default)]
pub struct Calc {
    total: i64,
    entry: i64,
    typing: bool,
    op: u8,
    error: bool,
}

/// Largest magnitude that fits the display.
const LIMIT: i64 = 999_999_999_999;

impl Calc {
    pub fn key(&mut self, k: u8) {
        if k == b'C' {
            *self = Calc::default();
            return;
        }
        if self.error {
            return;
        }
        match k {
            b'0'..=b'9' => {
                if !self.typing {
                    if self.op == 0 {
                        self.total = 0;
                    }
                    self.entry = 0;
                    self.typing = true;
                }
                let next = self.entry * 10 + (k - b'0') as i64;
                if next <= LIMIT {
                    self.entry = next;
                }
            }
            b'+' | b'-' | b'*' | b'/' | b'=' => {
                if self.typing {
                    let value = match self.op {
                        b'+' => self.total.checked_add(self.entry),
                        b'-' => self.total.checked_sub(self.entry),
                        b'*' => self.total.checked_mul(self.entry),
                        b'/' => self.total.checked_div(self.entry),
                        _ => Some(self.entry),
                    };
                    match value.filter(|v| (-LIMIT..=LIMIT).contains(v)) {
                        Some(v) => self.total = v,
                        None => self.error = true,
                    }
                    self.typing = false;
                }
                self.op = if k == b'=' { 0 } else { k };
            }
            _ => {}
        }
    }

    /// The display text, written into `out`.
    pub fn show<'a>(&self, out: &'a mut [u8; 16]) -> &'a [u8] {
        if self.error {
            out[..5].copy_from_slice(b"ERROR");
            return &out[..5];
        }
        let v = if self.typing { self.entry } else { self.total };
        let mut n = v.unsigned_abs();
        let mut at = out.len();
        loop {
            at -= 1;
            out[at] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        if v < 0 {
            at -= 1;
            out[at] = b'-';
        }
        &out[at..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculator() {
        let run = |keys: &str| {
            let mut c = Calc::default();
            for k in keys.bytes() {
                c.key(k);
            }
            String::from_utf8(c.show(&mut [0; 16]).to_vec()).unwrap()
        };
        assert_eq!(run(""), "0");
        assert_eq!(run("12*34="), "408");
        assert_eq!(run("2+3*4="), "20"); // left to right, like a pocket calculator
        assert_eq!(run("3-10="), "-7");
        assert_eq!(run("7/2="), "3");
        assert_eq!(run("5+-2="), "3"); // the later operator wins
        assert_eq!(run("8=+2="), "10"); // carry on from a result
        assert_eq!(run("8=5"), "5");
        assert_eq!(run("1/0="), "ERROR");
        assert_eq!(run("1/0=5"), "ERROR");
        assert_eq!(run("1/0=C5"), "5");
        assert_eq!(run("999999999999*2="), "ERROR");
        assert_eq!(run("9999999999999999"), "999999999999");
    }
}
