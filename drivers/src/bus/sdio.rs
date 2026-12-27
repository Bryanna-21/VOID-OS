//! SDIO: register access on cards that are not memory, such as Wi-Fi chips. The host
//! controller below is whatever can issue SD commands. `storage::sdhci` handles memory
//! cards only; it does not yet offer this interface.
use crate::{Error, Result};

pub trait SdioHost {
    /// Send a command with a short response and return it.
    fn command(&mut self, index: u8, argument: u32) -> Result<u32>;
    /// CMD53: move `data` (at most 512 bytes) after sending `argument`.
    fn data_command(&mut self, argument: u32, data: &mut [u8], write: bool) -> Result<u32>;
}

const ERRORS: u32 = 0xcb00; // CRC, illegal command, error, function number, range
const ADDRESS_LIMIT: u32 = 1 << 17;

fn argument(write: bool, function: u8, address: u32) -> Result<u32> {
    if function > 7 || address >= ADDRESS_LIMIT {
        return Err(Error::Invalid);
    }
    Ok(u32::from(write) << 31 | u32::from(function) << 28 | address << 9)
}

fn check(response: u32) -> Result<u32> {
    if response & ERRORS != 0 {
        return Err(Error::Device(response));
    }
    Ok(response)
}

/// CMD52: read one byte.
pub fn read_byte(host: &mut impl SdioHost, function: u8, address: u32) -> Result<u8> {
    let r = host.command(52, argument(false, function, address)?)?;
    Ok(check(r)? as u8)
}

/// CMD52: write one byte.
pub fn write_byte(host: &mut impl SdioHost, function: u8, address: u32, value: u8) -> Result<()> {
    let r = host.command(52, argument(true, function, address)? | u32::from(value))?;
    check(r).map(drop)
}

/// CMD53 in byte mode. `incrementing` is false for a FIFO register.
pub fn transfer(
    host: &mut impl SdioHost,
    function: u8,
    address: u32,
    data: &mut [u8],
    write: bool,
    incrementing: bool,
) -> Result<()> {
    if data.is_empty() || data.len() > 512 {
        return Err(Error::Invalid);
    }
    // A count of 512 is written as 0.
    let argument = argument(write, function, address)?
        | u32::from(incrementing) << 26
        | (data.len() as u32 & 0x1ff);
    check(host.data_command(argument, data, write)?).map(drop)
}

/// Switch an I/O function on and wait until the card says it is ready.
pub fn enable_function(
    host: &mut impl SdioHost,
    delay: &mut impl crate::Delay,
    function: u8,
) -> Result<()> {
    if !(1..=7).contains(&function) {
        return Err(Error::Invalid);
    }
    // Card registers 2 (I/O enable) and 3 (I/O ready).
    let enabled = read_byte(host, 0, 2)?;
    write_byte(host, 0, 2, enabled | 1 << function)?;
    crate::wait_for(delay, 1_000_000, || {
        Ok(read_byte(host, 0, 3)? & 1 << function != 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::NoDelay;

    struct Card {
        memory: Vec<u8>,
        arguments: Vec<u32>,
    }

    impl SdioHost for Card {
        fn command(&mut self, index: u8, a: u32) -> Result<u32> {
            assert_eq!(index, 52);
            let at = (a >> 9 & 0x1ffff) as usize;
            if at >= self.memory.len() {
                return Ok(0x100); // out of range
            }
            if a >> 31 != 0 {
                self.memory[at] = a as u8;
                // Enabled functions become ready at once.
                if at == 2 {
                    self.memory[3] = a as u8;
                }
            }
            Ok(u32::from(self.memory[at]))
        }
        fn data_command(&mut self, a: u32, data: &mut [u8], write: bool) -> Result<u32> {
            self.arguments.push(a);
            let at = (a >> 9 & 0x1ffff) as usize;
            if write {
                self.memory[at..at + data.len()].copy_from_slice(data);
            } else {
                data.copy_from_slice(&self.memory[at..at + data.len()]);
            }
            Ok(0)
        }
    }

    #[test]
    fn registers_and_blocks() {
        let mut card = Card {
            memory: vec![0; 2048],
            arguments: Vec::new(),
        };
        enable_function(&mut card, &mut NoDelay, 1).unwrap();
        assert_eq!(card.memory[2], 2);
        write_byte(&mut card, 1, 100, 7).unwrap();
        assert_eq!(read_byte(&mut card, 1, 100), Ok(7));
        assert_eq!(read_byte(&mut card, 1, 5000), Err(Error::Device(0x100)));
        transfer(&mut card, 2, 512, &mut [9; 512], true, true).unwrap();
        assert_eq!(card.arguments[0], 1 << 31 | 2 << 28 | 1 << 26 | 512 << 9);
        let mut back = [0; 512];
        transfer(&mut card, 2, 512, &mut back, false, true).unwrap();
        assert_eq!(back, [9; 512]);
        assert_eq!(read_byte(&mut card, 8, 0), Err(Error::Invalid));
    }
}
