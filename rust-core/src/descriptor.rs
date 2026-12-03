use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const MAGIC: u32 = u32::from_le_bytes(*b"LEGO");
const BASE_SIZE: usize = 28 + 64 + 32 + 3 * 256;
const EXTRA_MENU_SIZE: usize = 64;
const EXTENDED_SIZE: usize = BASE_SIZE + EXTRA_MENU_SIZE;

pub struct Descriptor {
    pub api: u32,
    pub kind: u32,
    pub graphics_events: bool,
    pub priority: i32,
    pub id: String,
    pub version: String,
    pub requires: String,
    pub conflicts: String,
    pub hooks: String,
    pub menu: Menu,
}

pub enum Menu {
    None,
    Main,
    Companion(String),
}

pub enum Outcome {
    Absent,
    Found(Descriptor),
    Invalid,
    UnsupportedLayout,
    Io,
}

fn u16_at(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
}

fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

fn field(bytes: &[u8], required: bool, allowed: impl Fn(u8) -> bool) -> Option<String> {
    let end = bytes.iter().position(|&b| b == 0)?;
    let value = &bytes[..end];
    if (required && value.is_empty()) || !value.iter().copied().all(allowed) {
        return None;
    }
    String::from_utf8(value.to_vec()).ok()
}

fn decode(data: &[u8; BASE_SIZE], extra: Option<&[u8; EXTRA_MENU_SIZE]>) -> Option<Descriptor> {
    let api = u32_at(data, 12);
    let kind = u32_at(data, 16);
    let flags = u32_at(data, 20);
    if api == 0 || kind > 2 || flags & !3 != 0 || (flags & 2 != 0 && kind != 2) {
        return None;
    }
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
    let is_list = |b: u8| is_id(b) || b"@+ ,".contains(&b);
    let companion = if let Some(extra) = extra {
        field(extra, false, is_id)?
    } else {
        String::new()
    };
    let menu = match (flags & 1, companion.is_empty()) {
        (0, true) => Menu::None,
        (1, true) => Menu::Main,
        (0, false) if companion.to_ascii_lowercase().ends_with(".dll") && companion.len() > 4 => {
            Menu::Companion(companion)
        }
        _ => return None,
    };
    Some(Descriptor {
        api,
        kind,
        graphics_events: flags & 2 != 0,
        menu,
        priority: i32::from_le_bytes(data[24..28].try_into().unwrap()),
        id: field(&data[28..92], true, is_id)?,
        version: field(&data[92..124], true, |b| is_id(b) || b == b'+')?,
        requires: field(&data[124..380], false, is_list)?,
        conflicts: field(&data[380..636], false, is_list)?,
        hooks: field(&data[636..892], false, is_list)?,
    })
}

fn read_metadata(file: &mut File) -> io::Result<Outcome> {
    let len = file.metadata()?.len();
    if len < 64 {
        return Ok(Outcome::Absent);
    }
    let mut dos = [0; 64];
    file.read_exact(&mut dos)?;
    let pe_offset = u64::from(u32_at(&dos, 60));
    if &dos[..2] != b"MZ" || pe_offset + 24 > len {
        return Ok(Outcome::Absent);
    }
    file.seek(SeekFrom::Start(pe_offset))?;
    let mut pe = [0; 24];
    file.read_exact(&mut pe)?;
    if &pe[..4] != b"PE\0\0" {
        return Ok(Outcome::Absent);
    }
    let sections = u64::from(u16_at(&pe, 6));
    let offset = pe_offset + 24 + u64::from(u16_at(&pe, 20));
    if sections > 96 || offset + sections * 40 > len {
        return Ok(Outcome::Invalid);
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut metadata_offset = None;
    for _ in 0..sections {
        let mut section = [0; 40];
        file.read_exact(&mut section)?;
        if &section[..8] != b".legomod" {
            continue;
        }
        let raw_len = u64::from(u32_at(&section, 16));
        let raw_offset = u64::from(u32_at(&section, 20));
        if metadata_offset.is_some()
            || u16_at(&pe, 4) != 0x14c
            || u16_at(&pe, 22) & 0x2000 == 0
            || raw_len < 12
            || raw_offset + raw_len > len
        {
            return Ok(Outcome::Invalid);
        }
        metadata_offset = Some((raw_offset, raw_len));
    }
    let Some((offset, raw_len)) = metadata_offset else {
        return Ok(Outcome::Absent);
    };
    file.seek(SeekFrom::Start(offset))?;
    let mut data = [0; BASE_SIZE];
    file.read_exact(&mut data[..12])?;
    if u32_at(&data, 0) != MAGIC || u32_at(&data, 4) < 12 {
        return Ok(Outcome::Invalid);
    }
    if u32_at(&data, 8) != 1 {
        return Ok(Outcome::UnsupportedLayout);
    }
    let size = u32_at(&data, 4) as usize;
    if !matches!(size, BASE_SIZE | EXTENDED_SIZE) || raw_len < size as u64 {
        return Ok(Outcome::Invalid);
    }
    file.read_exact(&mut data[12..])?;
    let mut extra = None;
    if size == EXTENDED_SIZE {
        let mut bytes = [0; EXTRA_MENU_SIZE];
        file.read_exact(&mut bytes)?;
        extra = Some(bytes);
    }
    Ok(decode(&data, extra.as_ref()).map_or(Outcome::Invalid, Outcome::Found))
}

pub fn read(path: &Path) -> Outcome {
    File::open(path)
        .and_then(|mut file| read_metadata(&mut file))
        .unwrap_or(Outcome::Io)
}
