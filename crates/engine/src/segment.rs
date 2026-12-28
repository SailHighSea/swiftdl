//! A segment is a byte range `[pos, end)` still to be downloaded.
//!
//! `pos` moves forward as data is written. `end` can move *backward* when an
//! idle connection steals the second half of this range: that is dynamic
//! segmentation. Both live under one mutex so a write and a split can never
//! disagree about who owns a byte.

use std::fs::File;
use std::io;
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

pub struct Segment {
    /// Where this segment began (for showing per-connection progress).
    start: u64,
    range: Mutex<(u64, u64)>,
    /// Fires when the last byte is written, so that a second connection on
    /// the same segment stops at once.
    done: CancellationToken,
}

impl Segment {
    pub fn new(pos: u64, end: u64) -> Self {
        Self { start: pos, range: Mutex::new((pos, end)), done: CancellationToken::new() }
    }

    pub fn range(&self) -> (u64, u64) {
        *self.range.lock().unwrap()
    }

    /// `(start, pos, end)`: began at `start`, has written up to `pos`, owns
    /// bytes up to `end`.
    pub fn span(&self) -> (u64, u64, u64) {
        let (pos, end) = self.range();
        (self.start, pos, end)
    }

    pub fn remaining(&self) -> u64 {
        let (pos, end) = self.range();
        end.saturating_sub(pos)
    }

    /// Resolves once the segment is complete.
    pub async fn finished(&self) {
        self.done.cancelled().await;
    }

    /// Writes `data`, which begins at file offset `at`, straight to its final
    /// place. Two connections may race on one segment, so whatever the other
    /// one already wrote is skipped, and so is anything past the end (a tail
    /// that was stolen). Returns `false` once the segment is complete,
    /// telling the caller to drop the connection.
    pub fn write_at(&self, file: &File, at: u64, data: &[u8]) -> io::Result<bool> {
        let mut r = self.range.lock().unwrap();
        let (pos, end) = *r;
        if pos >= end {
            return Ok(false);
        }
        if at > pos {
            return Err(io::Error::other("a write would leave a gap in the file (this is a bug)"));
        }
        let stop = end.min(at + data.len() as u64);
        if stop > pos {
            write_all_at(file, &data[(pos - at) as usize..(stop - at) as usize], pos)?;
            r.0 = stop;
        }
        if r.0 >= r.1 {
            self.done.cancel();
        }
        Ok(r.0 < r.1)
    }

    /// Gives away the back half of what is left and returns it as a new
    /// segment, or `None` if the remainder is too small to be worth a new
    /// connection.
    pub fn split(&self, min_half: u64) -> Option<Segment> {
        let mut r = self.range.lock().unwrap();
        let (pos, end) = *r;
        let remaining = end.saturating_sub(pos);
        if remaining < min_half * 2 {
            return None;
        }
        let mid = pos + remaining / 2;
        r.1 = mid;
        Some(Segment::new(mid, end))
    }
}

/// Splits `[0, size)` into up to `n` roughly equal segments of at least
/// `min` bytes: on a small file, extra connections cost more than they save.
pub fn initial_segments(size: u64, n: usize, min: u64) -> Vec<(u64, u64)> {
    let n = (n as u64).min(size / min.max(1)).max(1);
    let chunk = size / n;
    (0..n)
        .map(|i| {
            let start = i * chunk;
            let end = if i == n - 1 { size } else { start + chunk };
            (start, end)
        })
        .collect()
}

#[cfg(windows)]
fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = file.seek_write(buf, offset)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(unix)]
fn write_all_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(buf, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_split_covers_file() {
        let segs = initial_segments(1003, 4, 1);
        assert_eq!(segs.first().unwrap().0, 0);
        assert_eq!(segs.last().unwrap().1, 1003);
        for w in segs.windows(2) {
            assert_eq!(w[0].1, w[1].0);
        }
        assert_eq!(initial_segments(3, 8, 1).len(), 3);
        assert_eq!(initial_segments(1000, 8, 400).len(), 2);
        assert_eq!(initial_segments(10, 8, 400), [(0, 10)]);
        assert_eq!(initial_segments(0, 8, 400), [(0, 0)]);
    }

    #[test]
    fn two_connections_can_share_a_segment() {
        let path = std::env::temp_dir().join(format!("swiftdl-race-test-{}.part", std::process::id()));
        let file = File::create(&path).unwrap();
        let s = Segment::new(0, 10);
        assert!(s.write_at(&file, 0, b"0123").unwrap());
        // The other connection is behind, then overtakes, then runs past the end.
        assert!(s.write_at(&file, 0, b"01").unwrap());
        assert!(s.write_at(&file, 2, b"234567").unwrap());
        assert_eq!(s.range(), (8, 10));
        assert!(s.write_at(&file, 9, b"9").is_err(), "a gap must never be skipped over");
        assert!(!s.write_at(&file, 4, b"456789XX").unwrap());
        assert!(!s.write_at(&file, 4, b"4").unwrap());
        drop(file);
        assert_eq!(std::fs::read(&path).unwrap(), b"0123456789");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn split_halves_remaining() {
        let s = Segment::new(100, 300);
        let tail = s.split(10).unwrap();
        assert_eq!(s.range(), (100, 200));
        assert_eq!(tail.range(), (200, 300));
        assert!(Segment::new(0, 15).split(10).is_none());
    }
}
