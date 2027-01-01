// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! What a qcow2 file refers to. An image can name other files as its base or
//! for its data, and QEMU opens them: a prepared image could hand any file of
//! the user to the guest.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const MAGIC: &[u8; 4] = b"QFI\xfb";
/// Incompatible feature: the guest's data is in another file.
const EXTERNAL_DATA: u64 = 1 << 2;
const BACKING_FORMAT: u32 = 0xE279_2ACA;
/// The specification's limit for a file name.
const MAX_NAME: u32 = 1023;

/// The base of an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backing {
    pub file: String,
    pub format: Option<String>,
}

fn invalid(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

/// The base of the image at `path`, if it has one. Fails for anything that is
/// not a qcow2 image with all its data in itself and its base.
pub fn backing(path: &Path) -> io::Result<Option<Backing>> {
    let mut file = File::open(path)?;
    let mut header = [0u8; 72];
    file.read_exact(&mut header)?;
    let u32_at = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().expect("4 bytes"));
    let u64_at = |at: usize| u64::from_be_bytes(header[at..at + 8].try_into().expect("8 bytes"));
    if &header[..4] != MAGIC {
        return Err(invalid("not a qcow2 image"));
    }
    let header_length = match u32_at(4) {
        2 => 72,
        3 => {
            let mut more = [0u8; 32];
            file.read_exact(&mut more)?;
            let features = u64::from_be_bytes(more[..8].try_into().expect("8 bytes"));
            if features & EXTERNAL_DATA != 0 {
                return Err(invalid("the image keeps its data in another file"));
            }
            u32::from_be_bytes(more[28..32].try_into().expect("4 bytes"))
        }
        _ => return Err(invalid("unknown qcow2 version")),
    };
    let (offset, length) = (u64_at(8), u32_at(16));
    if offset == 0 {
        return Ok(None);
    }
    if length == 0 || length > MAX_NAME {
        return Err(invalid("invalid name of the base image"));
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut name = vec![0u8; length as usize];
    file.read_exact(&mut name)?;
    let name = String::from_utf8(name).map_err(|_| invalid("invalid name of the base image"))?;

    // The header extensions: type, length, data padded to 8 bytes.
    file.seek(SeekFrom::Start(header_length.into()))?;
    let mut format = None;
    loop {
        let position = file.stream_position()?;
        if position + 8 > offset {
            break;
        }
        let mut extension = [0u8; 8];
        file.read_exact(&mut extension)?;
        let kind = u32::from_be_bytes(extension[..4].try_into().expect("4 bytes"));
        let size = u32::from_be_bytes(extension[4..].try_into().expect("4 bytes"));
        if kind == 0 {
            break;
        }
        if kind == BACKING_FORMAT {
            let mut text = vec![0u8; size.min(MAX_NAME) as usize];
            file.read_exact(&mut text)?;
            format = String::from_utf8(text).ok();
            break;
        }
        let padded = u64::from(size).next_multiple_of(8);
        file.seek(SeekFrom::Start(position + 8 + padded))?;
    }
    Ok(Some(Backing { file: name, format }))
}
