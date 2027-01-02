//! The contacts file, `home/contacts`: one `NAME|NUMBER` per line. Damaged lines are
//! skipped. The file is always written whole, padded with blank lines.
use crate::modem::{NUMBER_MAX, valid_number};

pub const PATH: &str = "home/contacts";
pub const SIZE: usize = 4096;
pub const NAME_LEN: usize = 20;
pub const MOST: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Contact {
    name: [u8; NAME_LEN],
    name_len: usize,
    number: [u8; NUMBER_MAX],
    number_len: usize,
}

impl Contact {
    /// A name of 1 to 20 printable characters without `|`, and a number that can be
    /// dialled.
    pub fn new(name: &[u8], number: &[u8]) -> Option<Contact> {
        let fine = !name.is_empty()
            && name.len() <= NAME_LEN
            && name.iter().all(|&b| (0x20..0x7f).contains(&b) && b != b'|')
            && valid_number(number);
        if !fine {
            return None;
        }
        let mut c = Contact {
            name: [0; NAME_LEN],
            name_len: name.len(),
            number: [0; NUMBER_MAX],
            number_len: number.len(),
        };
        c.name[..name.len()].copy_from_slice(name);
        c.number[..number.len()].copy_from_slice(number);
        Some(c)
    }
    pub fn name(&self) -> &[u8] {
        &self.name[..self.name_len]
    }
    pub fn number(&self) -> &[u8] {
        &self.number[..self.number_len]
    }
}

#[derive(Clone, Copy)]
pub struct Book {
    all: [Option<Contact>; MOST],
    len: usize,
}

impl Default for Book {
    fn default() -> Self {
        Book {
            all: [None; MOST],
            len: 0,
        }
    }
}

impl Book {
    pub fn parse(file: &[u8]) -> Book {
        let mut book = Book::default();
        for line in file.split(|&b| b == b'\n') {
            let mut parts = line.split(|&b| b == b'|');
            if let (Some(name), Some(number), None) = (parts.next(), parts.next(), parts.next())
                && let Some(c) = Contact::new(name, number)
            {
                book.add(c);
            }
        }
        book
    }

    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn get(&self, i: usize) -> Option<Contact> {
        *self.all.get(i)?
    }

    /// False if there is no room, in the list or in the file.
    pub fn add(&mut self, c: Contact) -> bool {
        let bytes: usize = self.all[..self.len]
            .iter()
            .flatten()
            .chain([&c])
            .map(|c| c.name_len + c.number_len + 2)
            .sum();
        if self.len == MOST || bytes > SIZE {
            return false;
        }
        self.all[self.len] = Some(c);
        self.len += 1;
        true
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.len {
            self.all.copy_within(i + 1..self.len, i);
            self.len -= 1;
            self.all[self.len] = None;
        }
    }

    /// The name saved for a number.
    pub fn name_of(&self, number: &[u8]) -> Option<Contact> {
        self.all[..self.len]
            .iter()
            .flatten()
            .find(|c| c.number() == number)
            .copied()
    }

    pub fn write(&self, out: &mut [u8; SIZE]) {
        out.fill(b'\n');
        let mut at = 0;
        for c in self.all[..self.len].iter().flatten() {
            for part in [c.name(), b"|", c.number(), b"\n"] {
                out[at..at + part.len()].copy_from_slice(part);
                at += part.len();
            }
        }
    }

    /// Read them from an open file.
    pub fn load(file: usize) -> Book {
        let mut buf = [0u8; SIZE];
        crate::seek(file, 0);
        let got = crate::read(file, &mut buf).max(0) as usize;
        Book::parse(&buf[..got.min(SIZE)])
    }

    /// Write them to an open file.
    pub fn save(&self, file: usize) -> bool {
        let mut buf = [0u8; SIZE];
        self.write(&mut buf);
        crate::seek(file, 0);
        crate::fwrite(file, &buf) == SIZE as isize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_survive_a_round_trip_and_damage() {
        let mut book = Book::parse(b"Asha|+254700111222\nbad line\nX|12a\n|123\nBo|0722\n\n");
        assert_eq!(book.len(), 2);
        assert_eq!(book.name_of(b"0722").map(|c| c.name_len), Some(2));
        let mut out = [0; SIZE];
        book.write(&mut out);
        assert_eq!(Book::parse(&out).get(0), book.get(0));
        book.remove(0);
        book.remove(5);
        assert_eq!(
            (book.len(), book.get(0).map(|c| c.number_len)),
            (1, Some(4))
        );
        assert!(Contact::new(b"a|b", b"1").is_none());
        assert!(Contact::new(&[b'a'; 21], b"1").is_none());
        while book.add(Contact::new(&[b'n'; 20], &[b'1'; 20]).unwrap()) {}
        book.write(&mut out);
        assert_eq!(Book::parse(&out).len(), book.len());
    }
}
