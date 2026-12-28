// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//

//! Writing large files while a song plays.
//!
//! The kernel holds what is written in memory and puts it on the disk in one
//! go, at the disk's full speed, up to half a minute later. A song on the same
//! SD card is hardly read while that lasts, which for a hundred megabytes is
//! seconds, and falls silent: the player reads a fraction of a second ahead.
//! So whatever writes a file of any size puts it on the disk a little at a
//! time.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

/// How much is written before it is put on the disk: an eighth of a second of
/// a card's time.
const AT_ONCE: u64 = 4 << 20;

/// Counts what is written to one file, and says when to put it on the disk.
#[derive(Debug, Default)]
pub struct SteadyWrites {
    waiting: u64,
}

impl SteadyWrites {
    /// Takes in that `bytes` more were written. True when the caller is to
    /// call `sync_data` on the file now.
    #[must_use]
    pub fn wrote(&mut self, bytes: usize) -> bool {
        self.waiting += bytes as u64;
        if self.waiting < AT_ONCE {
            return false;
        }
        self.waiting = 0;
        true
    }
}

/// Copies what is left of `from` into `to`. Returns the bytes copied.
pub fn copy(from: &mut impl Read, to: &mut File) -> std::io::Result<u64> {
    let mut writes = SteadyWrites::default();
    let mut buffer = vec![0u8; 1 << 16];
    let mut copied = 0;
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => return Ok(copied),
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        to.write_all(&buffer[..read])?;
        copied += read as u64;
        if writes.wrote(read) {
            to.sync_data()?;
        }
    }
}

/// [`std::fs::copy`], a little at a time: the file's permissions too.
pub fn copy_file(from: &Path, to: &Path) -> std::io::Result<u64> {
    let mut source = File::open(from)?;
    let mut target = File::create(to)?;
    let copied = copy(&mut source, &mut target)?;
    target.set_permissions(source.metadata()?.permissions())?;
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_put_on_the_disk_every_few_megabytes() {
        let mut writes = SteadyWrites::default();
        let chunk = 1 << 16;
        let asked = (0..(10 << 20) / chunk)
            .filter(|_| writes.wrote(chunk))
            .count();
        assert_eq!(asked, 2);
        assert!(writes.wrote(AT_ONCE as usize), "one large write is enough");
    }

    #[test]
    fn a_copy_is_the_file_and_its_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        let bytes: Vec<u8> = (0..(5usize << 20) + 7).map(|i| (i % 251) as u8).collect();
        std::fs::write(&from, &bytes).unwrap();
        let mut permissions = std::fs::metadata(&from).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&from, permissions).unwrap();
        std::fs::write(&to, "longer than nothing").unwrap();

        assert_eq!(copy_file(&from, &to).unwrap(), bytes.len() as u64);
        assert!(std::fs::read(&to).unwrap() == bytes);
        assert!(std::fs::metadata(&to).unwrap().permissions().readonly());
    }
}
