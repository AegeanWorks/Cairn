//! The ELF64 writer: the Linux target's linker.
//!
//! One PT_LOAD covers the headers, `.text` and the read-only data, and a second
//! covers the writable data. Both are page-aligned so the kernel maps them with
//! the permissions the program header names. There are no imports, no dynamic
//! loader and no sections table: the kernel needs only the program headers.

use crate::image::Artifact;
use std::collections::HashMap;

/// The load address every Cairn ELF uses.
pub const BASE: u64 = 0x40_0000;
/// Where `.text` starts in the file and in memory.
pub const TEXT_OFFSET: usize = 0x1000;
pub const PAGE: usize = 0x1000;
pub const HEADERS_SIZE: usize = 64 + 2 * 56;

pub const ET_EXEC: u16 = 2;
pub const EM_X86_64: u16 = 62;
pub const PT_LOAD: u32 = 1;
pub const PF_X: u32 = 1;
pub const PF_W: u32 = 2;
pub const PF_R: u32 = 4;

fn align(value: usize, boundary: usize) -> usize {
    (value + boundary - 1) / boundary * boundary
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Build the ELF image for one artifact.
pub fn link(artifact: &Artifact) -> Result<Vec<u8>, String> {
    if artifact.text.is_empty() {
        return Err("cannot link an artifact with empty .text".to_string());
    }
    if !artifact.text_labels.contains_key(artifact.entry.as_str()) {
        return Err(format!("entry {:?} is not a .text label", artifact.entry));
    }
    let text_vaddr = BASE + TEXT_OFFSET as u64;
    let rodata_vaddr = text_vaddr + align(artifact.text.len(), 16) as u64;
    let data_offset = align(TEXT_OFFSET + align(artifact.text.len(), 16) + artifact.rodata.data.len(), PAGE);
    let data_vaddr = BASE + data_offset as u64;

    let mut targets: HashMap<&str, u64> = artifact
        .text_labels
        .iter()
        .map(|(name, offset)| (name.as_ref(), text_vaddr + *offset as u64))
        .collect();
    for (name, offset) in &artifact.rodata.labels {
        targets.insert(name.as_str(), rodata_vaddr + *offset as u64);
    }
    for (name, offset) in &artifact.writable_labels {
        targets.insert(name.as_str(), data_vaddr + *offset as u64);
    }

    let write_end = TEXT_OFFSET + align(artifact.text.len(), 16) + artifact.rodata.data.len();
    let writable_file_len = artifact.writable_file_len();
    let data_end = align(data_offset + writable_file_len, 16);
    let mut image = Vec::with_capacity(data_end);

    // ELF header.
    image.extend_from_slice(&[0x7F, b'E', b'L', b'F', 2, 1, 1, 0]);
    image.resize(16, 0);
    push_u16(&mut image, ET_EXEC);
    push_u16(&mut image, EM_X86_64);
    push_u32(&mut image, 1);
    push_u64(&mut image, text_vaddr + artifact.text_labels[artifact.entry.as_str()] as u64);
    push_u64(&mut image, 64);
    push_u64(&mut image, 0);
    push_u32(&mut image, 0);
    push_u16(&mut image, 64);
    push_u16(&mut image, 56);
    push_u16(&mut image, 2);
    push_u16(&mut image, 64);
    push_u16(&mut image, 0);
    push_u16(&mut image, 0);

    // Read-execute segment: headers, text and read-only data.
    push_u32(&mut image, PT_LOAD);
    push_u32(&mut image, PF_R | PF_X);
    push_u64(&mut image, 0);
    push_u64(&mut image, BASE);
    push_u64(&mut image, BASE);
    push_u64(&mut image, write_end as u64);
    push_u64(&mut image, write_end as u64);
    push_u64(&mut image, PAGE as u64);

    // Read-write segment: writable data.
    push_u32(&mut image, PT_LOAD);
    push_u32(&mut image, PF_R | PF_W);
    push_u64(&mut image, data_offset as u64);
    push_u64(&mut image, data_vaddr);
    push_u64(&mut image, data_vaddr);
    push_u64(&mut image, writable_file_len as u64);
    push_u64(&mut image, artifact.writable_len() as u64);
    push_u64(&mut image, PAGE as u64);

    image.resize(TEXT_OFFSET, 0);
    image.extend_from_slice(&artifact.text);
    // Every fixup is a RIP-relative operand: the displacement is the target
    // address minus the address just past the four-byte operand.
    let text = &mut image[TEXT_OFFSET..];
    for (offset, label) in &artifact.fixups {
        let Some(destination) = targets.get(label.as_ref()) else {
            return Err(format!(
                "label {:?} has no address on the linux target (imports are not available)",
                label
            ));
        };
        if offset + 4 > text.len() {
            return Err(format!("fixup at {} is outside .text", offset));
        }
        let site = text_vaddr + *offset as u64;
        let displacement = (*destination as i64) - ((site + 4) as i64);
        text[*offset..*offset + 4].copy_from_slice(&(displacement as i32).to_le_bytes());
    }
    image.resize(TEXT_OFFSET + align(artifact.text.len(), 16), 0);
    image.extend_from_slice(&artifact.rodata.data);
    image.resize(data_offset, 0);
    image.extend_from_slice(&artifact.writable[..writable_file_len]);
    image.resize(data_end, 0);
    Ok(image)
}

/// A quick structural check of an ELF image: class, machine, entry and
/// segments. Returns one message per problem.
pub fn verify(image: &[u8]) -> Vec<String> {
    let mut problems = Vec::new();
    if image.len() < HEADERS_SIZE || &image[..4] != b"\x7fELF" {
        problems.push("not an ELF image".to_string());
        return problems;
    }
    if image[4] != 2 {
        problems.push("not a 64-bit ELF image".to_string());
    }
    let machine = u16::from_le_bytes([image[18], image[19]]);
    if machine != EM_X86_64 {
        problems.push(format!("machine {} is not x86-64", machine));
    }
    let entry = u64::from_le_bytes(image[24..32].try_into().unwrap());
    if entry < BASE || entry >= BASE + image.len() as u64 {
        problems.push(format!("entry {:#x} is outside the image", entry));
    }
    let phnum = u16::from_le_bytes([image[56], image[57]]);
    if phnum != 2 {
        problems.push(format!("{phnum} program headers, expected 2"));
    }
    for index in 0..phnum as usize {
        let at = 64 + index * 56;
        if at + 56 > image.len() {
            problems.push("program header outside the file".to_string());
            break;
        }
        let offset = u64::from_le_bytes(image[at + 8..at + 16].try_into().unwrap());
        let filesz = u64::from_le_bytes(image[at + 32..at + 40].try_into().unwrap());
        if offset + filesz > image.len() as u64 {
            problems.push(format!("segment {index} runs past the file"));
        }
    }
    problems
}