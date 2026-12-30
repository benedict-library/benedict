//! Waiting for another program: as long as it is alive, however long the work takes. While an answer is awaited the other
//! side is asked on a second connection whether it is there; a sign of life starts the count again, and only several asked
//! in vain end the wait. A limit on time cannot tell slow from gone: one learned from searches made alone (a tenth of a
//! second) cut fourteen of sixteen made together, and one of thirty seconds lost the work handed to a room held up.

use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

/// How long nothing is heard before the other side is asked, and how long its sign of life may take.
pub(crate) const BEAT: Duration = Duration::from_secs(5);
/// Signs of life asked in vain, one after another, before the other side is taken for gone.
const MISSES: u32 = 5;
/// The words of a wait that ended because no sign of life came.
pub(crate) const GONE: &str = "gave no sign of life";

/// Reads from a stream whose read timeout is BEAT, asking `alive` each time nothing came.
pub(crate) struct Patient<R, F> {
    from: R,
    alive: F,
    missed: u32,
}

impl<R: Read, F: FnMut() -> bool> Patient<R, F> {
    pub(crate) fn new(from: R, alive: F) -> Self {
        Self { from, alive, missed: 0 }
    }
}

impl<R: Read, F: FnMut() -> bool> Read for Patient<R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.from.read(buf) {
                Err(e) if silent(&e) => {
                    self.missed = if (self.alive)() { 0 } else { self.missed + 1 };
                    if self.missed >= MISSES {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, format!("{GONE} {MISSES} times")));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                other => {
                    self.missed = 0;
                    return other;
                }
            }
        }
    }
}

/// A read timeout shows as WouldBlock on Unix and TimedOut on Windows.
fn silent(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

/// Whether the server at `address` answers `ask` with anything at all.
pub(crate) fn answers(address: &SocketAddr, ask: &str) -> bool {
    let heard = || -> io::Result<usize> {
        let mut stream = TcpStream::connect_timeout(address, BEAT)?;
        stream.set_read_timeout(Some(BEAT))?;
        stream.write_all(ask.as_bytes())?;
        let heard = stream.read(&mut [0; 64])?;
        // The rest is taken too: a server whose answer is dropped half-way reports an error.
        let _ = io::copy(&mut stream.take(1 << 16), &mut io::sink());
        Ok(heard)
    };
    heard().is_ok_and(|n| n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives nothing for a number of reads, then a word.
    struct Slow(u32);
    impl Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                buf[..3].copy_from_slice(b"yes");
                return Ok(3);
            }
            self.0 -= 1;
            Err(io::ErrorKind::WouldBlock.into())
        }
    }

    #[test]
    fn a_living_side_is_waited_for_and_a_gone_one_is_not() {
        let mut word = [0; 3];
        Patient::new(Slow(500), || true).read_exact(&mut word).unwrap();
        assert_eq!(&word, b"yes", "however long it takes");
        let gone = Patient::new(Slow(500), || false).read_exact(&mut word).unwrap_err();
        assert!(gone.to_string().contains(GONE), "{gone}");
        let mut turn = 0;
        let now_and_then = || {
            turn += 1;
            turn % 4 == 0
        };
        Patient::new(Slow(100), now_and_then).read_exact(&mut word).unwrap();
    }
}
