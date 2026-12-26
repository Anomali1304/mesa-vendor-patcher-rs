use crate::MesaError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElfInfo {
    pub elf_class: String,
    pub machine: String,
    pub soname: Option<String>,
    pub needed: Vec<String>,
    pub runpath: Option<String>,
}

#[derive(Clone, Copy)]
struct LoadSegment {
    virtual_address: u64,
    file_offset: u64,
    file_size: u64,
}

pub fn inspect_elf(data: &[u8]) -> Result<ElfInfo, MesaError> {
    if data.len() < 64 || &data[..4] != b"\x7fELF" {
        return invalid("Payload is not a valid ELF file.");
    }
    if data[5] != 1 {
        return invalid("Only little-endian Android ELF payloads are supported.");
    }

    let (elf_class, machine_id, phoff, phentsize, phnum, expected_phsize, dynamic_entry_size) =
        match data[4] {
            1 => (
                "ELF32",
                u64::from(u16_at(data, 18)?),
                u64::from(u32_at(data, 28)?),
                usize::from(u16_at(data, 42)?),
                usize::from(u16_at(data, 44)?),
                32usize,
                8usize,
            ),
            2 => (
                "ELF64",
                u64::from(u16_at(data, 18)?),
                u64_at(data, 32)?,
                usize::from(u16_at(data, 54)?),
                usize::from(u16_at(data, 56)?),
                56usize,
                16usize,
            ),
            _ => return invalid("Unsupported ELF class."),
        };

    if phentsize < expected_phsize || phnum == 0 {
        return invalid("ELF has an invalid or missing program-header table.");
    }
    let table_size = (phentsize as u64)
        .checked_mul(phnum as u64)
        .ok_or_else(|| MesaError::Integrity("ELF program-header table size overflow.".into()))?;
    let table_end = phoff
        .checked_add(table_size)
        .ok_or_else(|| MesaError::Integrity("ELF program-header table offset overflow.".into()))?;
    if table_end > data.len() as u64 {
        return invalid("ELF program-header table extends beyond file size.");
    }

    let mut loads = Vec::new();
    let mut dynamic_segment = None;
    for index in 0..phnum {
        let offset = to_usize(phoff + (index * phentsize) as u64)?;
        let p_type = u32_at(data, offset)?;
        let (file_offset, virtual_address, file_size) = if data[4] == 1 {
            (
                u64::from(u32_at(data, offset + 4)?),
                u64::from(u32_at(data, offset + 8)?),
                u64::from(u32_at(data, offset + 16)?),
            )
        } else {
            (
                u64_at(data, offset + 8)?,
                u64_at(data, offset + 16)?,
                u64_at(data, offset + 32)?,
            )
        };
        let segment_end = file_offset
            .checked_add(file_size)
            .ok_or_else(|| MesaError::Integrity("ELF segment size overflow.".into()))?;
        if segment_end > data.len() as u64 {
            return invalid("ELF segment extends beyond file size.");
        }
        match p_type {
            1 => loads.push(LoadSegment { virtual_address, file_offset, file_size }),
            2 => {
                if dynamic_segment.replace((file_offset, file_size)).is_some() {
                    return invalid("ELF has multiple PT_DYNAMIC segments.");
                }
            }
            _ => {}
        }
    }

    let mut soname_offset = None;
    let mut runpath_offset = None;
    let mut needed_offsets = Vec::new();
    if let Some((dynamic_offset, dynamic_size)) = dynamic_segment {
        if dynamic_size % dynamic_entry_size as u64 != 0 {
            return invalid("ELF dynamic segment has an invalid size.");
        }
        let mut string_table_address = None;
        let mut string_table_size = None;
        let mut terminated = false;
        let count = dynamic_size / dynamic_entry_size as u64;
        for index in 0..count {
            let offset = to_usize(dynamic_offset + index * dynamic_entry_size as u64)?;
            let (tag, value) = if data[4] == 1 {
                (i64::from(i32_at(data, offset)?), u64::from(u32_at(data, offset + 4)?))
            } else {
                (i64_at(data, offset)?, u64_at(data, offset + 8)?)
            };
            if tag == 0 {
                terminated = true;
                break;
            }
            match tag {
                1 => needed_offsets.push(value),
                5 => string_table_address = Some(value),
                10 => string_table_size = Some(value),
                14 => soname_offset = Some(value),
                15 | 29 => runpath_offset = Some(value),
                _ => {}
            }
        }
        if !terminated {
            return invalid("ELF dynamic segment has no DT_NULL terminator.");
        }

        if !needed_offsets.is_empty() || soname_offset.is_some() || runpath_offset.is_some() {
            let string_address = string_table_address
                .ok_or_else(|| MesaError::Integrity("ELF dynamic string table address is missing.".into()))?;
            let string_size = string_table_size
                .ok_or_else(|| MesaError::Integrity("ELF dynamic string table size is missing.".into()))?;
            let mut string_file_offset = None;
            for segment in &loads {
                let virtual_end = segment.virtual_address.checked_add(segment.file_size)
                    .ok_or_else(|| MesaError::Integrity("ELF load segment address overflow.".into()))?;
                if segment.virtual_address <= string_address && string_address < virtual_end {
                    let delta = string_address - segment.virtual_address;
                    if delta.checked_add(string_size).filter(|end| *end <= segment.file_size).is_none() {
                        return invalid("ELF dynamic string table extends beyond its load segment.");
                    }
                    string_file_offset = Some(segment.file_offset + delta);
                    break;
                }
            }
            let string_file_offset = string_file_offset
                .ok_or_else(|| MesaError::Integrity("ELF dynamic string table cannot be mapped safely.".into()))?;
            let start = to_usize(string_file_offset)?;
            let end = to_usize(string_file_offset.checked_add(string_size)
                .ok_or_else(|| MesaError::Integrity("ELF string table range overflow.".into()))?)?;
            if end > data.len() {
                return invalid("ELF dynamic string table extends beyond file size.");
            }
            let strings = &data[start..end];

            let read_string = |offset: u64| -> Result<String, MesaError> {
                let offset = to_usize(offset)?;
                if offset >= strings.len() {
                    return invalid("ELF dynamic string offset is out of range.");
                }
                let terminator = strings[offset..].iter().position(|byte| *byte == 0)
                    .ok_or_else(|| MesaError::Integrity("Unterminated ELF dynamic string.".into()))?;
                String::from_utf8(strings[offset..offset + terminator].to_vec())
                    .map_err(|_| MesaError::Integrity("ELF dynamic string is not valid UTF-8.".into()))
            };

            let soname = soname_offset.map(read_string).transpose()?;
            let runpath = runpath_offset.map(read_string).transpose()?;
            let needed = needed_offsets.into_iter().map(read_string).collect::<Result<Vec<_>, _>>()?;
            return Ok(ElfInfo {
                elf_class: elf_class.to_owned(),
                machine: machine_name(machine_id),
                soname,
                needed,
                runpath,
            });
        }
    }

    Ok(ElfInfo {
        elf_class: elf_class.to_owned(),
        machine: machine_name(machine_id),
        soname: None,
        needed: Vec::new(),
        runpath: None,
    })
}

fn machine_name(machine: u64) -> String {
    match machine {
        40 => "ARM".to_owned(),
        183 => "AArch64".to_owned(),
        other => format!("EM_{other}"),
    }
}

fn u16_at(data: &[u8], offset: usize) -> Result<u16, MesaError> {
    let bytes = data.get(offset..offset + 2)
        .ok_or_else(|| MesaError::Integrity("Truncated ELF structure.".into()))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], offset: usize) -> Result<u32, MesaError> {
    let bytes = data.get(offset..offset + 4)
        .ok_or_else(|| MesaError::Integrity("Truncated ELF structure.".into()))?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

fn i32_at(data: &[u8], offset: usize) -> Result<i32, MesaError> {
    let bytes = data.get(offset..offset + 4)
        .ok_or_else(|| MesaError::Integrity("Truncated ELF structure.".into()))?;
    Ok(i32::from_le_bytes(bytes.try_into().unwrap()))
}

fn u64_at(data: &[u8], offset: usize) -> Result<u64, MesaError> {
    let bytes = data.get(offset..offset + 8)
        .ok_or_else(|| MesaError::Integrity("Truncated ELF structure.".into()))?;
    Ok(u64::from_le_bytes(bytes.try_into().unwrap()))
}

fn i64_at(data: &[u8], offset: usize) -> Result<i64, MesaError> {
    let bytes = data.get(offset..offset + 8)
        .ok_or_else(|| MesaError::Integrity("Truncated ELF structure.".into()))?;
    Ok(i64::from_le_bytes(bytes.try_into().unwrap()))
}

fn to_usize(value: u64) -> Result<usize, MesaError> {
    usize::try_from(value).map_err(|_| MesaError::Integrity("ELF offset exceeds addressable memory.".into()))
}

fn invalid<T>(message: &str) -> Result<T, MesaError> {
    Err(MesaError::Integrity(message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_elf_payloads() {
        assert!(inspect_elf(b"not an ELF file").is_err());
    }

    #[test]
    fn rejects_big_endian_elf() {
        let mut bytes = vec![0u8; 64];
        bytes[..4].copy_from_slice(b"\x7fELF");
        bytes[4] = 2;
        bytes[5] = 2;
        assert!(inspect_elf(&bytes).is_err());
    }
}
