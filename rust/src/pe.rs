//! PE writer: link an artifact and emit a Windows PE32+ console executable.
//!
//! No assembler, linker or C compiler is involved. Timestamps are fixed at zero, so two builds of
//! the same artifact produce the same bytes.

use std::collections::HashMap;

use crate::image::{iat_label_for, Artifact, FastMap, Import, IMPORT_DLL};

pub const FILE_ALIGNMENT: usize = 0x200;
pub const SECTION_ALIGNMENT: usize = 0x1000;
pub const IMAGE_BASE: u64 = 0x140000000;
pub const HEADERS_SIZE: usize = 0x200;
pub const TEXT_RVA: usize = 0x1000;
pub const DOS_STUB_OFFSET: usize = 0x80;
pub const MACHINE_AMD64: u16 = 0x8664;
pub const PE32_PLUS_MAGIC: u16 = 0x20B;
pub const SUBSYSTEM_CONSOLE: u16 = 3;
pub const CHARACTERISTICS_EXECUTABLE: u32 = 0x0022;
pub const SECTION_CODE: u32 = 0x60000020;
pub const SECTION_READ_ONLY: u32 = 0x40000040;
pub const SECTION_READ_WRITE: u32 = 0xC0000040;
/// Bytes of the legacy single-DLL import directory: one real descriptor
/// plus the null descriptor the loader stops at, in one 40-byte footprint.
pub const DESCRIPTOR_SIZE: usize = 40;
/// Bytes of one real `IMAGE_IMPORT_DESCRIPTOR` (the multi-DLL stride).
pub const IMPORT_DESCRIPTOR_SIZE: usize = 20;

/// Round `value` up to the next multiple of `boundary`.
pub fn align(value: usize, boundary: usize) -> usize {
    assert!(boundary > 0, "alignment boundary must be positive");
    (value + boundary - 1) / boundary * boundary
}

fn put_u32(buffer: &mut [u8], offset: usize, value: u32) {
    buffer[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(buffer: &mut [u8], offset: usize, value: u64) {
    buffer[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn put_i32(buffer: &mut [u8], offset: usize, value: i32) {
    buffer[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn read_u16(image: &[u8], offset: usize) -> u16 {
    image.get(offset..offset + 2).map_or(0, |part| u16::from_le_bytes([part[0], part[1]]))
}

/// One imported function inside a DLL group, with its hint/name offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupedImport {
    pub name: String,
    pub hint: usize,
}

/// All imports from one DLL: its ILT, name and IAT offsets in the blob, and
/// the IAT byte offset of the group inside `.data` (ADR-613).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportGroup {
    pub dll: String,
    pub ilt: usize,
    pub dll_name: usize,
    pub iat: usize,
    pub functions: Vec<GroupedImport>,
}

/// The grouped import layout of one image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportLayout {
    pub groups: Vec<ImportGroup>,
    /// True when more than one DLL is imported: the descriptor array then
    /// carries an explicit null terminator and the directory covers it.
    pub multi: bool,
}

impl ImportLayout {
    /// Bytes the import directory entry covers. A single-DLL image keeps the
    /// legacy one-descriptor directory, byte for byte.
    pub fn directory_size(&self) -> usize {
        if self.multi {
            (self.groups.len() + 1) * IMPORT_DESCRIPTOR_SIZE
        } else {
            DESCRIPTOR_SIZE
        }
    }

    /// Total `.data` bytes of IAT runs, one null terminator per group.
    pub fn iat_bytes(&self) -> usize {
        self.groups.iter().map(|group| 8 * (group.functions.len() + 1)).sum()
    }
}

/// Group imports by DLL: case-insensitive key, first-seen spelling, groups in
/// first-appearance order (the runtime kernel32 imports come first). An empty
/// import list is one empty kernel32 group, the legacy shape.
fn group_imports(imports: &[Import]) -> Vec<(String, Vec<String>)> {
    if imports.is_empty() {
        return vec![(IMPORT_DLL.to_string(), Vec::new())];
    }
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    let mut index_of: HashMap<String, usize> = HashMap::new();
    for import in imports {
        let key = import.dll.to_ascii_lowercase();
        let index = *index_of.entry(key).or_insert_with(|| {
            groups.push((import.dll.clone(), Vec::new()));
            groups.len() - 1
        });
        groups[index].1.push(import.name.clone());
    }
    groups
}

/// The import descriptors, ILTs, DLL names and hint/name tables, with their
/// `.rdata` offsets. One group reproduces the legacy single-DLL blob exactly.
pub fn import_blob(imports: &[Import]) -> (Vec<u8>, ImportLayout) {
    let grouped = group_imports(imports);
    let multi = grouped.len() > 1;
    let descriptor_bytes = if multi {
        (grouped.len() + 1) * IMPORT_DESCRIPTOR_SIZE
    } else {
        DESCRIPTOR_SIZE
    };
    let mut blob = vec![0u8; descriptor_bytes];
    let mut groups = Vec::new();
    let mut iat = 0usize;
    for (dll, functions) in grouped {
        // Multi-DLL descriptor arrays end at a multiple of 20, which need
        // not be 8-aligned; pad before each ILT so its qwords stay aligned.
        if multi {
            while blob.len() % 8 != 0 {
                blob.push(0);
            }
        }
        let ilt_offset = blob.len();
        let ilt_size = 8 * (functions.len() + 1);
        blob.resize(blob.len() + ilt_size, 0);
        let dll_offset = blob.len();
        blob.extend_from_slice(dll.as_bytes());
        blob.push(0);
        if blob.len() % 2 != 0 {
            blob.push(0);
        }
        let mut grouped_functions = Vec::new();
        for function in &functions {
            let hint = blob.len();
            let mut entry = vec![0u8, 0];
            entry.extend_from_slice(function.as_bytes());
            entry.push(0);
            if entry.len() % 2 != 0 {
                entry.push(0);
            }
            blob.extend_from_slice(&entry);
            grouped_functions.push(GroupedImport { name: function.clone(), hint });
        }
        groups.push(ImportGroup {
            dll,
            ilt: ilt_offset,
            dll_name: dll_offset,
            iat,
            functions: grouped_functions,
        });
        iat += ilt_size;
    }
    (blob, ImportLayout { groups, multi })
}

/// Write the descriptors and ILT entries now that both section RVAs are
/// known. Timestamp and forwarder fields stay zero, as before.
pub fn patch_imports(blob: &mut [u8], layout: &ImportLayout, rdata_rva: usize, data_rva: usize) {
    let stride = if layout.multi { IMPORT_DESCRIPTOR_SIZE } else { DESCRIPTOR_SIZE };
    for (index, group) in layout.groups.iter().enumerate() {
        let base = index * stride;
        put_u32(blob, base, (rdata_rva + group.ilt) as u32);
        put_u32(blob, base + 12, (rdata_rva + group.dll_name) as u32);
        put_u32(blob, base + 16, (data_rva + group.iat) as u32);
        for (entry, function) in group.functions.iter().enumerate() {
            put_u64(blob, group.ilt + entry * 8, (rdata_rva + function.hint) as u64);
        }
    }
}

fn section_header(name: &str, virtual_size: usize, virtual_address: usize,
                  raw_size: usize, raw_pointer: usize, characteristics: u32) -> Vec<u8> {
    let mut header = vec![0u8; 40];
    let bytes = name.as_bytes();
    header[..bytes.len()].copy_from_slice(bytes);
    put_u32(&mut header, 8, virtual_size as u32);
    put_u32(&mut header, 12, virtual_address as u32);
    put_u32(&mut header, 16, raw_size as u32);
    put_u32(&mut header, 20, raw_pointer as u32);
    put_u32(&mut header, 36, characteristics);
    header
}

fn optional_header(size_of_code: usize, size_of_data: usize, entry_rva: usize,
                   size_of_image: usize, import_rva: usize, import_size: usize) -> Vec<u8> {
    let mut body = Vec::with_capacity(240);
    let mut head = Vec::new();
    head.extend_from_slice(&PE32_PLUS_MAGIC.to_le_bytes());
    head.push(0);
    head.push(0);
    head.extend_from_slice(&(size_of_code as u32).to_le_bytes());
    head.extend_from_slice(&(size_of_data as u32).to_le_bytes());
    head.extend_from_slice(&0u32.to_le_bytes());
    head.extend_from_slice(&(entry_rva as u32).to_le_bytes());
    head.extend_from_slice(&(TEXT_RVA as u32).to_le_bytes());
    body.extend(head);
    body.extend_from_slice(&IMAGE_BASE.to_le_bytes());
    body.extend_from_slice(&(SECTION_ALIGNMENT as u32).to_le_bytes());
    body.extend_from_slice(&(FILE_ALIGNMENT as u32).to_le_bytes());
    for value in [6u16, 0, 0, 0, 6, 0] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body.extend_from_slice(&0u32.to_le_bytes());
    body.extend_from_slice(&(size_of_image as u32).to_le_bytes());
    body.extend_from_slice(&(HEADERS_SIZE as u32).to_le_bytes());
    body.extend_from_slice(&0u32.to_le_bytes());
    body.extend_from_slice(&SUBSYSTEM_CONSOLE.to_le_bytes());
    body.extend_from_slice(&0u16.to_le_bytes());
    for value in [0x800000u64, 0x800000, 0x100000, 0x1000] {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body.extend_from_slice(&0u32.to_le_bytes());
    body.extend_from_slice(&16u32.to_le_bytes());
    let mut directories = vec![(0u32, 0u32); 16];
    directories[1] = (import_rva as u32, import_size as u32);
    for (rva, size) in directories {
        body.extend_from_slice(&rva.to_le_bytes());
        body.extend_from_slice(&size.to_le_bytes());
    }
    assert_eq!(body.len(), 240);
    body
}

/// The complete header block, padded to the file alignment.
#[allow(clippy::too_many_arguments)]
pub fn headers(text_size: usize, text_raw: usize, entry_rva: usize,
               rdata_size: usize, rdata_raw: usize, rdata_rva: usize,
               data_size: usize, data_raw: usize, data_rva: usize,
               import_rva: usize, import_size: usize) -> Vec<u8> {
    let sections = [
        section_header(".text", text_size, TEXT_RVA, text_raw, HEADERS_SIZE, SECTION_CODE),
        section_header(".rdata", rdata_size, rdata_rva, rdata_raw,
                       HEADERS_SIZE + text_raw, SECTION_READ_ONLY),
        section_header(".data", data_size, data_rva, data_raw,
                       HEADERS_SIZE + text_raw + rdata_raw, SECTION_READ_WRITE),
    ];
    let size_of_image = data_rva + align(data_size, SECTION_ALIGNMENT);
    let optional = optional_header(text_raw, rdata_raw + data_raw, entry_rva, size_of_image,
                                   import_rva, import_size);
    let mut coff = Vec::new();
    coff.extend_from_slice(&MACHINE_AMD64.to_le_bytes());
    coff.extend_from_slice(&3u16.to_le_bytes());
    coff.extend_from_slice(&0u32.to_le_bytes());
    coff.extend_from_slice(&0u32.to_le_bytes());
    coff.extend_from_slice(&0u32.to_le_bytes());
    coff.extend_from_slice(&0xF0u16.to_le_bytes());
    coff.extend_from_slice(&(CHARACTERISTICS_EXECUTABLE as u16).to_le_bytes());
    let mut dos = vec![0u8; DOS_STUB_OFFSET];
    dos[0..2].copy_from_slice(b"MZ");
    put_u32(&mut dos, 0x3C, DOS_STUB_OFFSET as u32);
    let mut block = dos;
    block.extend_from_slice(b"PE\x00\x00");
    block.extend_from_slice(&coff);
    block.extend_from_slice(&optional);
    for section in &sections {
        block.extend_from_slice(section);
    }
    block.resize(HEADERS_SIZE, 0);
    block
}

fn import_address_table(layout: &ImportLayout, rdata_rva: usize) -> Vec<u8> {
    let mut table = Vec::new();
    for group in &layout.groups {
        for function in &group.functions {
            table.extend_from_slice(&((rdata_rva + function.hint) as u64).to_le_bytes());
        }
        table.extend_from_slice(&0u64.to_le_bytes());
    }
    table
}

/// Compute the linked image length without emitting or patching bytes.
/// 'check --json' reports only the size, so a full image copy is unnecessary.
pub fn linked_size(artifact: &Artifact) -> Result<usize, String> {
    let text_size = artifact.text_size.unwrap_or(artifact.text.len());
    if text_size == 0 {
        return Err("cannot link an artifact with empty .text".to_string());
    }
    if !artifact.text_labels.contains_key(artifact.entry.as_str()) {
        return Err(format!("entry {:?} is not a .text label", artifact.entry));
    }
    let (blob, layout) = import_blob(&artifact.imports);
    let rodata_offset = align(blob.len(), 8);
    let text_raw = align(text_size, FILE_ALIGNMENT);
    let rdata_size = rodata_offset + artifact.rodata.data.len();
    let rdata_raw = align(rdata_size, FILE_ALIGNMENT);
    let data_file_len = layout.iat_bytes() + artifact.writable_file_len();
    let data_raw = align(data_file_len, FILE_ALIGNMENT);

    Ok(HEADERS_SIZE + text_raw + rdata_raw + data_raw)
}

/// Lay out sections, resolve fixups and return the executable image bytes.
pub fn link(artifact: &Artifact) -> Result<Vec<u8>, String> {
    if artifact.text.is_empty() {
        return Err("cannot link an artifact with empty .text".to_string());
    }
    if !artifact.text_labels.contains_key(artifact.entry.as_str()) {
        return Err(format!("entry {:?} is not a .text label", artifact.entry));
    }
    if let Some(name) = artifact.rodata.labels.keys()
        .find(|name| artifact.text_labels.contains_key(name.as_str())) {
        return Err(format!("label {:?} is bound in .text and .rdata", name));
    }
    let text_size = artifact.text.len();
    let (mut blob, layout) = import_blob(&artifact.imports);
    let rodata_offset = align(blob.len(), 8);
    let text_raw = align(text_size, FILE_ALIGNMENT);
    let rdata_rva = TEXT_RVA + align(text_size, SECTION_ALIGNMENT);
    let rdata_size = rodata_offset + artifact.rodata.data.len();
    let rdata_raw = align(rdata_size, FILE_ALIGNMENT);
    let data_rva = rdata_rva + align(rdata_size, SECTION_ALIGNMENT);
    let iat = import_address_table(&layout, rdata_rva);
    let virtual_data_len = iat.len() + artifact.writable_len();
    let writable_file_len = artifact.writable_file_len();
    let data_file_len = iat.len() + writable_file_len;
    let data_raw = align(data_file_len, FILE_ALIGNMENT);
    let writable_base = data_rva + iat.len();

    patch_imports(&mut blob, &layout, rdata_rva, data_rva);

    let iat_count: usize = layout.groups.iter().map(|group| group.functions.len()).sum();
    let mut targets: FastMap<std::borrow::Cow<'_, str>, usize> =
        FastMap::with_capacity_and_hasher(
            artifact.rodata.labels.len() + artifact.writable_labels.len() + iat_count,
            Default::default(),
        );
    for (name, offset) in &artifact.rodata.labels {
        targets.insert(std::borrow::Cow::Borrowed(&*name),
                       rdata_rva + rodata_offset + offset);
    }
    let mut shadowed = false;
    for group in &layout.groups {
        for (index, function) in group.functions.iter().enumerate() {
            let label = iat_label_for(&group.dll, &function.name);
            if !shadowed && artifact.text_labels.contains_key(label.as_str()) {
                shadowed = true;
            }
            targets.insert(
                std::borrow::Cow::Owned(label),
                data_rva + group.iat + index * 8,
            );
        }
    }
    for (name, offset) in &artifact.writable_labels {
        if artifact.text_labels.contains_key(name.as_str()) {
            return Err(format!("label {:?} is bound in two sections", name));
        }
        targets.insert(std::borrow::Cow::Borrowed(&*name), writable_base + offset);
    }
    let resolve = |name: &str| -> Option<usize> {
        if shadowed {
            targets.get(name).copied()
                .or_else(|| artifact.text_labels.get(name).map(|offset| TEXT_RVA + offset))
        } else {
            artifact.text_labels.get(name).map(|offset| TEXT_RVA + offset)
                .or_else(|| targets.get(name).copied())
        }
    };

    let entry = resolve(artifact.entry.as_str()).unwrap_or(0);
    let mut image = headers(text_size, text_raw, entry,
                            rdata_size, rdata_raw, rdata_rva, virtual_data_len,
                            data_raw, data_rva, rdata_rva, layout.directory_size());
    let text_start = image.len();
    image.reserve_exact(text_raw + rdata_raw + data_raw);
    image.extend_from_slice(&artifact.text);
    let text = &mut image[text_start..];
    const TARGET_CACHE_ENTRIES: usize = 256;
    let mut target_cache = [(0usize, 0usize); TARGET_CACHE_ENTRIES];
    for (offset, target) in &artifact.fixups {
        let pointer = std::rc::Rc::as_ptr(target) as *const u8 as usize;
        let cache_slot = (pointer >> 4) & (TARGET_CACHE_ENTRIES - 1);
        let destination = if target_cache[cache_slot].0 == pointer {
            target_cache[cache_slot].1
        } else {
            let Some(destination) = resolve(target.as_ref()) else {
                return Err(format!("unresolved label {:?} at text offset {}", target, offset));
            };
            target_cache[cache_slot] = (pointer, destination);
            destination
        };
        if *offset + 4 > text.len() {
            return Err(format!("fixup for {:?} at text offset {} is outside the {}-byte .text",
                               target, offset, text.len()));
        }
        put_i32(text, *offset, (destination as i32) - ((TEXT_RVA + offset + 4) as i32));
    }

    let rdata_start = text_start + text_raw;
    let data_start = rdata_start + rdata_raw;
    image.resize(rdata_start, 0);
    image.extend_from_slice(&blob);
    image.resize(rdata_start + rodata_offset, 0);
    image.extend_from_slice(&artifact.rodata.data);
    image.resize(data_start, 0);
    image.extend_from_slice(&iat);
    image.extend_from_slice(&artifact.writable[..writable_file_len]);
    image.resize(data_start + data_raw, 0);
    Ok(image)
}

/// Read an image's optional-header magic, for callers that need a bounded probe.
pub fn image_magic(image: &[u8]) -> u16 {
    read_u16(image, 0x98)
}

/// Read the section count from a COFF header, for callers that need a bounded probe.
pub fn image_section_count(image: &[u8]) -> u16 {
    read_u16(image, 0x86)
}
