//! x86-64 emitter: the instruction subset Cairn lowers to, written as bytes.
//!
//! Every method is a fixed byte pattern an agent can verify by eye. Labels and 32-bit relative
//! fixups are resolved later, when section addresses are known.

use std::rc::Rc;

use crate::image::FastMap;

#[cold]
#[inline(never)]
fn unknown_name(kind: &str, name: &str) -> ! {
    panic!("unknown {} {}", kind, name)
}

/// General-purpose register codes.
pub fn register(name: &str) -> u8 {
    match name {
        "rax" => 0, "rcx" => 1, "rdx" => 2, "rbx" => 3,
        "rsp" => 4, "rbp" => 5, "rsi" => 6, "rdi" => 7,
        "r8" => 8, "r9" => 9, "r10" => 10, "r11" => 11,
        "r12" => 12, "r13" => 13, "r14" => 14, "r15" => 15,
        other => unknown_name("register", other),
    }
}

/// Canonical spellings indexed by register code, inverse of 'register'.
const REGISTER_NAMES: [&str; 16] = [
    "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi",
    "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15",
];

/// The accessible 8-bit sub-registers.
pub fn eight_bit(name: &str) -> u8 {
    match name {
        "al" => 0, "cl" => 1, "dl" => 2, "bl" => 3,
        "spl" => 4, "bpl" => 5, "sil" => 6, "dil" => 7,
        "r8b" => 8, "r9b" => 9, "r10b" => 10, "r11b" => 11,
        other => unknown_name("8-bit register", other),
    }
}

/// The SSE2 registers the array vectorizer uses.
pub fn xmm_register(name: &str) -> u8 {
    match name {
        "xmm0" => 0, "xmm1" => 1, "xmm2" => 2, "xmm3" => 3,
        // The float home registers; every xmm emitter carries the REX bits
        // these codes need (codes 8-15 set REX.X/B through the >>3 shifts).
        "xmm4" => 4, "xmm5" => 5, "xmm6" => 6, "xmm7" => 7,
        "xmm8" => 8, "xmm9" => 9, "xmm10" => 10, "xmm11" => 11,
        "xmm12" => 12, "xmm13" => 13, "xmm14" => 14, "xmm15" => 15,
        other => unknown_name("xmm register", other),
    }
}

/// The four Windows x64 argument registers.
pub const ARGUMENT_REGISTERS: &[&str] = &["rcx", "rdx", "r8", "r9"];

/// Group-1 immediate extensions whose result sets ZF = (register == 0).
pub const ZF_IMM_EXTENSIONS: &[u8] = &[0, 1, 4, 5, 6];

/// Condition codes for short and near jumps.
pub fn condition(name: &str) -> u8 {
    match name {
        "e" | "z" => 0x4, "ne" | "nz" => 0x5, "l" => 0xC, "le" => 0xE,
        "g" => 0xF, "ge" => 0xD, "s" => 0x8, "ns" => 0x9,
        "c" | "b" => 0x2, "nc" | "ae" => 0x3, "a" => 0x7, "be" => 0x6,
        "p" => 0xA, "np" => 0xB,
        other => unknown_name("condition", other),
    }
}

/// Condition codes for conditional moves.
pub fn cmov_condition(name: &str) -> u8 {
    match name {
        "e" => 0x40, "ne" => 0x45, "l" => 0x4C, "le" => 0x4E,
        "g" => 0x4F, "ge" => 0x4D, "s" => 0x48, "ns" => 0x49,
        "c" => 0x42, "nc" => 0x43, "o" => 0x40, "no" => 0x41,
        other => unknown_name("cmov condition", other),
    }
}

fn rex(w: bool, r: u8, x: u8, b: u8) -> u8 {
    0x40 | (if w { 0x08 } else { 0 })
        | (if r != 0 { 0x04 } else { 0 })
        | (if x != 0 { 0x02 } else { 0 })
        | (if b != 0 { 0x01 } else { 0 })
}

fn modrm_byte(mod_bits: u8, reg: u8, rm: u8) -> u8 {
    (mod_bits << 6) | ((reg & 7) << 3) | (rm & 7)
}

/// A byte buffer with named labels and forward-reference fixups.
#[derive(Debug, Clone, Default)]
pub struct Assembler {
    pub code: Vec<u8>,
    pub labels: FastMap<Rc<str>, usize>,
    /// Label names in binding order, so ties at one offset keep source order.
    pub label_order: Vec<Rc<str>>,
    pub fixups: Vec<(usize, Rc<str>)>,
    /// Interned names referenced by fixups or labels, so each unique name is
    /// allocated once per compile instead of once per branch and binding.
    pub names: FastMap<Rc<str>, ()>,
    /// Reusable name buffer for synthesized fixup targets such as IAT slots.
    scratch: String,
    /// The register whose current value ZF compares against zero, when usable.
    pub zf_status: Option<&'static str>,
    /// Size-only generation skips fixup and ordered-label bookkeeping.
    pub size_only: bool,
    /// Logical .text length when no bytes are materialised.
    pub code_len: usize,
    /// Last up to three emitted bytes, for the redundant-move peephole.
    pub tail: [u8; 3],
}

/// A label name accepted by assembler methods. An interned `Rc<str>` is reused
/// without the name-table lookup; borrowed strings are looked up or interned.
pub trait LabelName: Copy {
    fn text(&self) -> &str;
    fn intern_into(self, assembler: &mut Assembler) -> Rc<str>;
    fn interned(&self) -> Option<&Rc<str>> { None }
}

impl LabelName for &str {
    fn text(&self) -> &str { self }
    fn intern_into(self, assembler: &mut Assembler) -> Rc<str> {
        assembler.intern(self)
    }
}

impl LabelName for &&str {
    fn text(&self) -> &str { **self }
    fn intern_into(self, assembler: &mut Assembler) -> Rc<str> {
        assembler.intern(*self)
    }
}

impl LabelName for &String {
    fn text(&self) -> &str { self.as_str() }
    fn intern_into(self, assembler: &mut Assembler) -> Rc<str> {
        assembler.intern(self.as_str())
    }
}

impl LabelName for &Rc<str> {
    fn text(&self) -> &str { self.as_ref() }
    fn intern_into(self, _assembler: &mut Assembler) -> Rc<str> {
        Rc::clone(self)
    }
    fn interned(&self) -> Option<&Rc<str>> { Some(self) }
}

impl Assembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Size the label tables and code buffer from the program's function count.
    pub fn reserve(&mut self, labels: usize, fixups: usize, code: usize) {
        self.labels.reserve(labels);
        self.names.reserve(labels);
        if !self.size_only {
            self.label_order.reserve(labels);
            self.fixups.reserve(fixups);
            self.code.reserve(code);
        }
    }

    fn emit_rbp_displacement(&mut self, reg: u8, offset: i64) {
        if (-128..=127).contains(&offset) {
            self.emit_bytes(&[0x40 | ((reg & 7) << 3) | 5, offset as u8]);
        } else {
            let d = (offset as u32).to_le_bytes();
            self.emit_bytes(&[0x80 | ((reg & 7) << 3) | 5, d[0], d[1], d[2], d[3]]);
        }
    }

    /// Emit `REX.W + opcode + rbp-relative ModRM + disp8/disp32` in one write.
    fn emit_rex_op_rbp(&mut self, opcode: u8, reg: u8, offset: i64) {
        let r = rex(true, reg >> 3, 0, 0);
        if (-128..=127).contains(&offset) {
            self.emit_bytes(&[r, opcode, 0x40 | ((reg & 7) << 3) | 5, offset as u8]);
        } else {
            let d = (offset as u32).to_le_bytes();
            self.emit_bytes(&[r, opcode, 0x80 | ((reg & 7) << 3) | 5, d[0], d[1], d[2], d[3]]);
        }
    }

    /// Emit a short instruction prefix followed by a 4-byte rel32 placeholder in one write.
    fn emit_with_rel32(&mut self, prefix: &[u8], text: &str, interned: Option<&Rc<str>>) {
        if !self.size_only {
            let key = self.resolve_label(text, interned);
            self.fixups.push((self.here() + prefix.len(), key));
        }
        let mut buf = [0u8; 12];
        let total = prefix.len() + 4;
        buf[..prefix.len()].copy_from_slice(prefix);
        self.emit_bytes(&buf[..total]);
    }

    /// The current offset in the code buffer.
    pub fn here(&self) -> usize {
        if self.size_only { self.code_len } else { self.code.len() }
    }

    #[inline]
    fn emit<B: AsRef<[u8]>>(&mut self, part: B) {
        self.emit_bytes(part.as_ref());
    }

    fn emit_bytes(&mut self, part: &[u8]) {
        self.zf_status = None;
        if self.size_only {
            self.code_len += part.len();
            match part.len() {
                0 => {}
                1 => self.tail = [self.tail[1], self.tail[2], part[0]],
                2 => self.tail = [self.tail[2], part[0], part[1]],
                _ => self.tail = [part[part.len() - 3], part[part.len() - 2], part[part.len() - 1]],
            }
        } else {
            self.code.extend_from_slice(part);
        }
    }

    fn resolve_label(&mut self, text: &str, interned: Option<&Rc<str>>) -> Rc<str> {
        match interned {
            Some(key) => Rc::clone(key),
            None => self.intern(text),
        }
    }

    /// Bind `name` to the current offset; a duplicate name is a compiler bug.
    #[inline]
    pub fn label(&mut self, name: impl LabelName) {
        self.label_inner(name.text(), name.interned());
    }

    fn label_inner(&mut self, text: &str, interned: Option<&Rc<str>>) {
        self.zf_status = None;
        let here = self.here();
        let key = self.resolve_label(text, interned);
        if self.labels.insert(key.clone(), here).is_some() {
            panic!("duplicate label {}", key)
        }
        if !self.size_only {
            self.label_order.push(key);
        }
    }

    fn intern(&mut self, name: &str) -> Rc<str> {
        if let Some((key, _)) = self.names.get_key_value(name) {
            return key.clone();
        }
        let key: Rc<str> = Rc::from(name);
        self.names.insert(key.clone(), ());
        key
    }

    /// Intern a generated label name (`stem.N`) without a temporary String.
    pub fn intern_generated(&mut self, stem: &str, counter: usize) -> Rc<str> {
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        scratch.push_str(stem);
        scratch.push('.');
        let mut digits = [0u8; 20];
        let mut count = 0usize;
        let mut value = counter;
        while value > 0 {
            digits[count] = b'0' + (value % 10) as u8;
            count += 1;
            value /= 10;
        }
        while count > 0 {
            count -= 1;
            scratch.push(digits[count] as char);
        }
        let key: Rc<str> = Rc::from(scratch.as_str());
        self.scratch = scratch;
        key
    }

    /// A placeholder displacement patched when the image is linked.
    #[inline]
    pub fn rel32(&mut self, target: impl LabelName) {
        self.rel32_inner(target.text(), target.interned());
    }

    fn rel32_inner(&mut self, text: &str, interned: Option<&Rc<str>>) {
        if !self.size_only {
            let key = self.resolve_label(text, interned);
            self.fixups.push((self.here(), key));
        }
        self.emit_bytes(&[0u8; 4]);
    }

    #[inline]
    pub fn call(&mut self, target: impl LabelName) {
        self.call_inner(target.text(), target.interned());
    }

    fn call_inner(&mut self, text: &str, interned: Option<&Rc<str>>) {
        self.emit_with_rel32(&[0xE8], text, interned);
    }

    #[inline]
    pub fn call_indirect(&mut self, target: impl LabelName) {
        self.call_indirect_inner(target.text(), target.interned());
    }

    fn call_indirect_inner(&mut self, text: &str, interned: Option<&Rc<str>>) {
        self.emit_with_rel32(&[0xFF, 0x15], text, interned);
    }

    /// Call the code address held in a register (ADR-737): `FF /2` with the
    /// register in the ModRM r/m field; r8-r15 need a REX.B prefix.
    pub fn call_reg(&mut self, target: &str) {
        let code = register(target);
        if code >= 8 {
            self.emit([0x41, 0xFF, 0xD0 + (code & 7)]);
        } else {
            self.emit([0xFF, 0xD0 + code]);
        }
    }

    /// Call through the IAT slot for an import. In size-only mode the fixup
    /// target is never stored, so the name need not be formatted at all.
    pub fn call_indirect_iat(&mut self, import: &str) {
        self.call_indirect_iat_for(crate::image::IMPORT_DLL, import);
    }

    /// Call through the IAT slot of an import from a named DLL (ADR-613).
    pub fn call_indirect_iat_for(&mut self, dll: &str, import: &str) {
        self.emit([0xFF, 0x15]);
        if self.size_only {
            self.emit([0u8; 4]);
        } else {
            let mut scratch = std::mem::take(&mut self.scratch);
            scratch.clear();
            scratch.push_str("iat.");
            if dll.eq_ignore_ascii_case(crate::image::IMPORT_DLL) {
                scratch.push_str(import);
            } else {
                for ch in dll.chars() {
                    scratch.push(ch.to_ascii_lowercase());
                }
                scratch.push('!');
                scratch.push_str(import);
            }
            let here = self.here();
            let key = self.intern(&scratch);
            self.fixups.push((here, key));
            self.emit([0u8; 4]);
            self.scratch = scratch;
        }
    }

    #[inline]
    pub fn jmp(&mut self, target: impl LabelName) {
        self.jmp_inner(target.text(), target.interned());
    }

    fn jmp_inner(&mut self, text: &str, interned: Option<&Rc<str>>) {
        if let Some(label) = self.labels.get(text) {
            let displacement = *label as i64 - (self.here() as i64 + 2);
            if (-128..=127).contains(&displacement) {
                self.emit_bytes(&[0xEB, displacement as u8]);
                return;
            }
        }
        self.emit_with_rel32(&[0xE9], text, interned);
    }

    #[inline]
    pub fn jcc(&mut self, cond: &str, target: impl LabelName) {
        self.jcc_inner(cond, target.text(), target.interned());
    }

    fn jcc_inner(&mut self, cond: &str, text: &str, interned: Option<&Rc<str>>) {
        let code = condition(cond);
        if let Some(label) = self.labels.get(text) {
            let displacement = *label as i64 - (self.here() as i64 + 2);
            if (-128..=127).contains(&displacement) {
                self.emit_bytes(&[0x70 | code, displacement as u8]);
                return;
            }
        }
        self.emit_with_rel32(&[0x0F, 0x80 | code], text, interned);
    }

    pub fn push(&mut self, reg: &str) {
        let code = register(reg);
        if code >= 8 {
            self.emit_bytes(&[0x41, 0x50 + (code & 7)]);
        } else {
            self.emit_bytes(&[0x50 + code]);
        }
    }

    pub fn pop(&mut self, reg: &str) {
        let code = register(reg);
        if code >= 8 {
            self.emit_bytes(&[0x41, 0x58 + (code & 7)]);
        } else {
            self.emit_bytes(&[0x58 + code]);
        }
    }

    pub fn lea_imm(&mut self, destination: &str, base: &str, offset: i64) {
        let dst = register(destination);
        let base_code = register(base);
        assert_ne!(base_code, register("rsp"));
        let disp8 = (-128..=127).contains(&offset);
        let mut buf = [0u8; 8];
        buf[0] = rex(true, dst >> 3, 0, base_code >> 3);
        buf[1] = 0x8D;
        buf[2] = modrm_byte(if disp8 { 1 } else { 2 }, dst, base_code);
        let mut len = 3;
        if base_code & 7 == 4 {
            buf[len] = 0x24;
            len += 1;
        }
        if disp8 {
            buf[len] = offset as u8;
            len += 1;
        } else {
            buf[len..len + 4].copy_from_slice(&(offset as u32).to_le_bytes());
            len += 4;
        }
        self.emit_bytes(&buf[..len]);
    }

    pub fn lea_scale(&mut self, destination: &str, base: &str, index: &str,
                     scale_log2: u8, displacement: i64) {
        let dst = register(destination);
        let base_code = register(base);
        let index_code = register(index);
        assert_ne!(base_code, register("rsp"));
        assert_ne!(index_code, register("rsp"));
        let wide = !(-128..=127).contains(&displacement);
        let r = rex(true, dst >> 3, index_code >> 3, base_code >> 3);
        let modrm = modrm_byte(if wide { 2 } else { 1 }, dst, 4);
        let sib = (scale_log2 << 6) | ((index_code & 7) << 3) | (base_code & 7);
        if wide {
            let d = (displacement as u32).to_le_bytes();
            self.emit_bytes(&[r, 0x8D, modrm, sib, d[0], d[1], d[2], d[3]]);
        } else {
            self.emit_bytes(&[r, 0x8D, modrm, sib, displacement as u8]);
        }
    }

    pub fn lea_index(&mut self, destination: &str, index: &str, scale_log2: u8,
                     displacement: i64) {
        let dst = register(destination);
        let index_code = register(index);
        assert!(![register("rsp"), register("rbp")].contains(&index_code));
        let d = (displacement as u32).to_le_bytes();
        self.emit_bytes(&[
            rex(true, dst >> 3, index_code >> 3, 0),
            0x8D,
            modrm_byte(0, dst, 4),
            (scale_log2 << 6) | ((index_code & 7) << 3) | 0b101,
            d[0], d[1], d[2], d[3],
        ]);
    }

    pub fn mov_reg_reg(&mut self, destination: &str, source: &str) {
        let dst = register(destination);
        let src = register(source);
        self.emit([rex(true, src >> 3, 0, dst >> 3), 0x89, modrm_byte(3, src, dst)]);
    }

    pub fn mov_reg_reg32(&mut self, destination: &str, source: &str) {
        // 32-bit register-to-register move; writing a 32-bit register zeroes
        // the upper half, so this doubles as an explicit zero-extend.
        let dst = register(destination);
        let src = register(source);
        let modrm = modrm_byte(3, src, dst);
        if dst >= 8 || src >= 8 {
            self.emit_bytes(&[rex(false, src >> 3, 0, dst >> 3), 0x89, modrm]);
        } else {
            self.emit_bytes(&[0x89, modrm]);
        }
    }

    pub fn mov_imm64(&mut self, reg: &str, value: i64) {
        let code = register(reg);
        let imm = (value as u64).to_le_bytes();
        self.emit_bytes(&[
            if code >= 8 { rex(true, 0, 0, code >> 3) } else { 0x48 },
            0xB8 + (code & 7),
            imm[0], imm[1], imm[2], imm[3], imm[4], imm[5], imm[6], imm[7],
        ]);
    }

    pub fn mov_imm32(&mut self, reg: &str, value: i64) {
        let code = register(reg);
        let imm = (value as u32).to_le_bytes();
        if code >= 8 {
            self.emit_bytes(&[rex(false, 0, 0, code >> 3), 0xB8 + (code & 7),
                              imm[0], imm[1], imm[2], imm[3]]);
        } else {
            self.emit_bytes(&[0xB8 + code, imm[0], imm[1], imm[2], imm[3]]);
        }
    }

    pub fn mov_load_rbp(&mut self, destination: &str, offset: i64) {
        self.emit_rex_op_rbp(0x8B, register(destination), offset);
    }

    pub fn mov_store_rbp(&mut self, offset: i64, source: &str) {
        self.emit_rex_op_rbp(0x89, register(source), offset);
    }

    pub fn binary_store_rbp(&mut self, opcode: u8, offset: i64, source: &str) {
        self.emit_rex_op_rbp(opcode, register(source), offset);
    }

    pub fn group1_store_rbp_imm(&mut self, extension: u8, offset: i64, value: i64) {
        assert!((-0x80000000..=0x7FFFFFFF).contains(&value), "immediate does not fit in 32 signed bits");
        if (-128..=127).contains(&value) {
            self.emit([rex(true, 0, 0, 0), 0x83]);
            self.emit_rbp_displacement(extension, offset);
            self.emit([value as u8 & 0xFF]);
        } else {
            self.emit([rex(true, 0, 0, 0), 0x81]);
            self.emit_rbp_displacement(extension, offset);
            self.emit(((value as u32) & 0xFFFFFFFF).to_le_bytes());
        }
    }

    pub fn mov_store_rsp_imm32(&mut self, offset: i64, value: i64) {
        let o = (offset as u32).to_le_bytes();
        let v = (value as u32).to_le_bytes();
        self.emit_bytes(&[0x48, 0xC7, 0x84, 0x24, o[0], o[1], o[2], o[3], v[0], v[1], v[2], v[3]]);
    }

    pub fn mov_store_rsp(&mut self, source: &str) {
        let src = register(source);
        self.emit([rex(true, src >> 3, 0, 0), 0x89, 0x04 | ((src & 7) << 3), 0x24]);
    }

    pub fn mov_load_rsp(&mut self, destination: &str) {
        let dst = register(destination);
        self.emit([rex(true, dst >> 3, 0, 0), 0x8B, 0x04 | ((dst & 7) << 3), 0x24]);
    }

    pub fn mov_store_rsp_disp(&mut self, offset: i64, source: &str) {
        let src = register(source);
        let r = rex(true, src >> 3, 0, 0);
        if (-128..=127).contains(&offset) {
            self.emit_bytes(&[r, 0x89, 0x44 | ((src & 7) << 3), 0x24, offset as u8]);
        } else {
            // A displacement past 127 needs the 32-bit form; truncating to disp8
            // silently wrote below rsp instead of into the outgoing area.
            let d = (offset as i32).to_le_bytes();
            self.emit_bytes(&[r, 0x89, 0x84 | ((src & 7) << 3), 0x24, d[0], d[1], d[2], d[3]]);
        }
    }

    pub fn mov_load_rsp_disp(&mut self, offset: i64, destination: &str) {
        let dst = register(destination);
        let r = rex(true, dst >> 3, 0, 0);
        if (-128..=127).contains(&offset) {
            self.emit_bytes(&[r, 0x8B, 0x44 | ((dst & 7) << 3), 0x24, offset as u8]);
        } else {
            let d = (offset as i32).to_le_bytes();
            self.emit_bytes(&[r, 0x8B, 0x84 | ((dst & 7) << 3), 0x24, d[0], d[1], d[2], d[3]]);
        }
    }

    pub fn lea_rbp(&mut self, destination: &str, offset: i64) {
        self.emit_rex_op_rbp(0x8D, register(destination), offset);
    }

    fn rip_gp_op(&mut self, reg: &str, opcode: u8, text: &str, interned: Option<&Rc<str>>) {
        let code = register(reg);
        self.emit_with_rel32(&[rex(true, code >> 3, 0, 0), opcode, (code & 7) << 3 | 5], text, interned);
    }

    #[inline]
    pub fn lea_rip(&mut self, destination: &str, target: impl LabelName) {
        self.rip_gp_op(destination, 0x8D, target.text(), target.interned());
    }

    #[inline]
    pub fn mov_load_rip(&mut self, destination: &str, target: impl LabelName) {
        self.rip_gp_op(destination, 0x8B, target.text(), target.interned());
    }

    #[inline]
    pub fn mov_store_rip(&mut self, source: &str, target: impl LabelName) {
        self.rip_gp_op(source, 0x89, target.text(), target.interned());
    }

    #[inline]
    pub fn cmp_reg_rip(&mut self, left: &str, target: impl LabelName) {
        self.rip_gp_op(left, 0x3B, target.text(), target.interned());
    }

    pub fn mov_load(&mut self, destination: &str, base: &str) {
        let dst = register(destination);
        let base_code = register(base);
        assert_ne!(base_code, register("rsp"));
        self.emit([rex(true, dst >> 3, 0, base_code >> 3), 0x8B,
                   modrm_byte(0, dst, base_code)]);
    }

    pub fn mov_store_reg(&mut self, base: &str, source: &str) {
        let src = register(source);
        let base_code = register(base);
        assert_ne!(base_code, register("rsp"));
        self.emit([rex(true, src >> 3, 0, base_code >> 3), 0x89,
                   modrm_byte(0, src, base_code)]);
    }

    pub fn binary_store_reg(&mut self, opcode: u8, base: &str, source: &str) {
        let src = register(source);
        let base_code = register(base);
        assert_ne!(base_code, register("rsp"));
        self.emit([rex(true, src >> 3, 0, base_code >> 3), opcode,
                   modrm_byte(0, src, base_code)]);
    }

    pub fn group1_store_reg_imm(&mut self, extension: u8, base: &str, value: i64) {
        assert!((-0x80000000..=0x7FFFFFFF).contains(&value), "immediate does not fit in 32 signed bits");
        let base_code = register(base);
        assert_ne!(base_code, register("rsp"));
        let prefix = rex(true, 0, 0, base_code >> 3);
        let modrm = modrm_byte(0, extension, base_code);
        if (-128..=127).contains(&value) {
            self.emit_bytes(&[prefix, 0x83, modrm, value as u8]);
        } else {
            let imm = (value as u32).to_le_bytes();
            self.emit_bytes(&[prefix, 0x81, modrm, imm[0], imm[1], imm[2], imm[3]]);
        }
    }

    /// Load a byte and zero-extend it from `[base + disp]`.
    pub fn mov_load8_zx(&mut self, destination: &str, base: &str, displacement: i64) {
        let dst = register(destination);
        let base_code = register(base);
        let wide = !(-128..=127).contains(&displacement);
        let r = rex(false, dst >> 3, 0, base_code >> 3);
        let modrm = modrm_byte(if wide { 2 } else { 1 }, dst, base_code);
        if wide {
            let d = (displacement as u32).to_le_bytes();
            self.emit_bytes(&[r, 0x0F, 0xB6, modrm, d[0], d[1], d[2], d[3]]);
        } else {
            self.emit_bytes(&[r, 0x0F, 0xB6, modrm, displacement as u8]);
        }
    }

    /// Load a 32-bit word and zero-extend it from `[base + disp]`.
    pub fn mov_load32(&mut self, destination: &str, base: &str, displacement: i64) {
        self.memory_base(0x8B, register(destination), base, displacement, false);
    }

    /// Store the low byte of `source` at `[base + disp]`.
    pub fn mov_store8(&mut self, base: &str, displacement: i64, source: &str) {
        self.memory_base(0x88, register(source), base, displacement, false);
    }

    /// Store the low 32 bits of `source` at `[base + disp]`.
    pub fn mov_store32(&mut self, base: &str, displacement: i64, source: &str) {
        self.memory_base(0x89, register(source), base, displacement, false);
    }

    /// Store `source` as a 64-bit word at `[base + disp]`. The base may be any
    /// register except one whose low three bits are 4 (rsp and r12, which need
    /// a SIB byte).
    pub fn mov_store_disp(&mut self, base: &str, displacement: i64, source: &str) {
        self.memory_base(0x89, register(source), base, displacement, true);
    }

    /// Load a 64-bit word from `[base + disp]` (ADR-746).
    pub fn mov_load_disp(&mut self, destination: &str, base: &str, displacement: i64) {
        self.memory_base(0x8B, register(destination), base, displacement, true);
    }

    /// `lock xadd [base], source`: atomically add source to the qword at
    /// [base], leaving the previous value in source (ADR-745).
    pub fn lock_xadd(&mut self, base: &str, source: &str) {
        let src = register(source);
        let base_code = register(base);
        assert_ne!(base_code, register("rsp"));
        self.emit_bytes(&[0xF0, rex(true, src >> 3, 0, base_code >> 3), 0x0F, 0xC1,
                          modrm_byte(0, src, base_code)]);
    }

    /// `lock cmpxchg [base], source`: compare rax with the qword at [base];
    /// on equality store source, otherwise load the current value into rax
    /// (ADR-745).
    pub fn lock_cmpxchg(&mut self, base: &str, source: &str) {
        let src = register(source);
        let base_code = register(base);
        assert_ne!(base_code, register("rsp"));
        self.emit_bytes(&[0xF0, rex(true, src >> 3, 0, base_code >> 3), 0x0F, 0xB1,
                          modrm_byte(0, src, base_code)]);
    }

    /// `xchg [base], source` (implicitly locked): swap the qword at [base]
    /// with source, leaving the previous value in source (ADR-745).
    pub fn exchange(&mut self, base: &str, source: &str) {
        let src = register(source);
        let base_code = register(base);
        assert_ne!(base_code, register("rsp"));
        self.emit_bytes(&[rex(true, src >> 3, 0, base_code >> 3), 0x87,
                          modrm_byte(0, src, base_code)]);
    }

    fn memory_base(&mut self, opcode: u8, reg: u8, base: &str, displacement: i64, rex_w: bool) {
        let base_code = register(base);
        let wide = !(-128..=127).contains(&displacement);
        let r = rex(rex_w, reg >> 3, 0, base_code >> 3);
        let modrm = modrm_byte(if wide { 2 } else { 1 }, reg, base_code);
        if wide {
            let d = (displacement as u32).to_le_bytes();
            self.emit_bytes(&[r, opcode, modrm, d[0], d[1], d[2], d[3]]);
        } else {
            self.emit_bytes(&[r, opcode, modrm, displacement as u8]);
        }
    }

    pub fn mov_load_indexed(&mut self, destination: &str, base: &str, index: &str,
                            scale_log2: u8, displacement: i64) {
        self.indexed_memory(0x8B, register(destination), base, index, scale_log2, displacement);
    }

    pub fn binary_store_indexed(&mut self, opcode: u8, base: &str, index: &str,
                                scale_log2: u8, displacement: i64, source: &str) {
        self.indexed_memory(opcode, register(source), base, index, scale_log2, displacement);
    }

    pub fn mov_store_indexed(&mut self, base: &str, index: &str, scale_log2: u8,
                             displacement: i64, source: &str) {
        self.indexed_memory(0x89, register(source), base, index, scale_log2, displacement);
    }

    pub fn mov_store_indexed_imm(&mut self, base: &str, index: &str, scale_log2: u8,
                                 displacement: i64, value: i64) {
        assert!((-0x80000000..=0x7FFFFFFF).contains(&value), "immediate does not fit in 32 signed bits");
        self.indexed_memory(0xC7, 0, base, index, scale_log2, displacement);
        self.emit(((value as u32) & 0xFFFFFFFF).to_le_bytes());
    }

    pub fn group1_store_indexed_imm(&mut self, extension: u8, base: &str, index: &str,
                                    scale_log2: u8, displacement: i64, value: i64) {
        assert!((-0x80000000..=0x7FFFFFFF).contains(&value), "immediate does not fit in 32 signed bits");
        let small = (-128..=127).contains(&value);
        self.indexed_memory(if small { 0x83 } else { 0x81 }, extension, base, index,
                            scale_log2, displacement);
        if small {
            self.emit([value as u8 & 0xFF]);
        } else {
            self.emit(((value as u32) & 0xFFFFFFFF).to_le_bytes());
        }
    }

    fn indexed_memory(&mut self, opcode: u8, reg: u8, base: &str, index: &str,
                      scale_log2: u8, displacement: i64) {
        let base_code = register(base);
        let index_code = register(index);
        assert_ne!(base_code, register("rsp"));
        assert_ne!(index_code, register("rsp"));
        let wide = !(-128..=127).contains(&displacement);
        let r = rex(true, reg >> 3, index_code >> 3, base_code >> 3);
        let modrm = modrm_byte(if wide { 2 } else { 1 }, reg, 4);
        let sib = (scale_log2 << 6) | ((index_code & 7) << 3) | (base_code & 7);
        if wide {
            let d = (displacement as u32).to_le_bytes();
            self.emit_bytes(&[r, opcode, modrm, sib, d[0], d[1], d[2], d[3]]);
        } else {
            self.emit_bytes(&[r, opcode, modrm, sib, displacement as u8]);
        }
    }

    pub fn movzx_load8(&mut self, destination: &str, base: &str) {
        let dst = register(destination);
        let base_code = register(base);
        assert_ne!(base_code, register("rsp"));
        let modrm = modrm_byte(0, dst, base_code);
        if dst >= 8 || base_code >= 8 {
            self.emit_bytes(&[rex(false, dst >> 3, 0, base_code >> 3), 0x0F, 0xB6, modrm]);
        } else {
            self.emit_bytes(&[0x0F, 0xB6, modrm]);
        }
    }

    pub fn movzx_load8_sib(&mut self, destination: &str, base: &str, index: &str) {
        let dst = register(destination);
        let base_code = register(base);
        let index_code = register(index);
        assert_ne!(base_code, register("rsp"));
        assert_ne!(index_code, register("rsp"));
        let forced = base_code & 7 == 5;
        let mut buf = [0u8; 6];
        let mut len = 0;
        if dst >= 8 || index_code >= 8 || base_code >= 8 {
            buf[len] = rex(false, dst >> 3, index_code >> 3, base_code >> 3);
            len += 1;
        }
        buf[len] = 0x0F;
        buf[len + 1] = 0xB6;
        buf[len + 2] = modrm_byte(if forced { 1 } else { 0 }, dst, 4);
        buf[len + 3] = ((index_code & 7) << 3) | (base_code & 7);
        len += 4;
        if forced {
            buf[len] = 0x00;
            len += 1;
        }
        self.emit_bytes(&buf[..len]);
    }

    pub fn movzx_from8(&mut self, destination: &str, source: &str) {
        self.drop_redundant_source_move(destination, source);
        self.movzx(0xB6, destination, source);
    }

    pub fn movzx_from16(&mut self, destination: &str, source: &str) {
        self.drop_redundant_source_move(destination, source);
        self.movzx(0xB7, destination, source);
    }

    /// A `mov rax, src` immediately before `movzx rax, src` is redundant.
    fn drop_redundant_source_move(&mut self, destination: &str, source: &str) {
        if destination != "rax" {
            return;
        }
        let src = register(source);
        if src >= 8 {
            return;
        }
        let pattern = [0x48, 0x89, 0xC0 | (src << 3)];
        let matches = if self.size_only { self.tail == pattern } else { self.code.ends_with(&pattern) };
        if matches {
            let length = if self.size_only { self.code_len } else { self.code.len() };
            let new_length = length - pattern.len();
            if self.size_only {
                self.code_len = new_length;
                self.tail = [0; 3];
                for (_, offset) in self.labels.iter_mut() {
                    if *offset > new_length {
                        *offset = new_length;
                    }
                }
            } else {
                self.code.truncate(new_length);
                // Labels and fixups are appended in monotonic offset order, so only
                // trailing entries can exceed `new_length`.
                for name in self.label_order.iter().rev() {
                    if let Some(offset) = self.labels.get_mut(name) {
                        if *offset > new_length {
                            *offset = new_length;
                        } else {
                            break;
                        }
                    }
                }
                for entry in self.fixups.iter_mut().rev() {
                    if entry.0 > new_length {
                        entry.0 = new_length;
                    } else {
                        break;
                    }
                }
            }
        }
    }

    fn movzx(&mut self, extension: u8, destination: &str, source: &str) {
        let dst = register(destination);
        let src = register(source);
        let modrm = modrm_byte(3, dst, src);
        if dst >= 8 || src >= 8 {
            self.emit_bytes(&[rex(false, dst >> 3, 0, src >> 3), 0x0F, extension, modrm]);
        } else {
            self.emit_bytes(&[0x0F, extension, modrm]);
        }
    }

    pub fn xor_zero(&mut self, reg: &str) {
        let code = register(reg);
        self.emit_bytes(&[rex(false, code >> 3, 0, code >> 3), 0x31, modrm_byte(3, code, code)]);
    }

    pub fn binary(&mut self, opcode: u8, destination: &str, source: &str) {
        let dst = register(destination);
        let src = register(source);
        self.emit_bytes(&[rex(true, src >> 3, 0, dst >> 3), opcode, modrm_byte(3, src, dst)]);
        if matches!(opcode, 0x01 | 0x09 | 0x21 | 0x29 | 0x31) {
            self.zf_status = Some(REGISTER_NAMES[dst as usize]);
        }
    }

    pub fn cmp_reg_reg(&mut self, left: &str, right: &str) {
        self.binary(0x39, left, right);
    }

    fn group1_imm(&mut self, extension: u8, reg: &str, value: i64) -> u8 {
        assert!((-0x80000000..=0x7FFFFFFF).contains(&value), "immediate does not fit in 32 signed bits");
        let code = register(reg);
        let prefix = rex(true, 0, 0, code >> 3);
        let modrm = 0xC0 | (extension << 3) | (code & 7);
        if (-128..=127).contains(&value) {
            self.emit_bytes(&[prefix, 0x83, modrm, value as u8]);
        } else {
            let imm = (value as u32).to_le_bytes();
            self.emit_bytes(&[prefix, 0x81, modrm, imm[0], imm[1], imm[2], imm[3]]);
        }
        code
    }

    pub fn add_imm(&mut self, reg: &str, value: i64) {
        self.group1_imm(0, reg, value);
    }

    pub fn sub_imm(&mut self, reg: &str, value: i64) {
        self.group1_imm(5, reg, value);
    }

    pub fn adc_imm(&mut self, reg: &str, value: i64) {
        self.group1_imm(2, reg, value);
    }

    pub fn cmov(&mut self, cond: &str, destination: &str, source: &str) {
        let code = cmov_condition(cond);
        let dst = register(destination);
        let src = register(source);
        self.emit_bytes(&[rex(true, dst >> 3, 0, src >> 3), 0x0F, code, modrm_byte(3, dst, src)]);
    }

    pub fn cmp_imm(&mut self, reg: &str, value: i64) {
        self.group1_imm(7, reg, value);
    }

    pub fn arith_imm(&mut self, extension: u8, reg: &str, value: i64) {
        let code = self.group1_imm(extension, reg, value);
        if matches!(extension, 0 | 1 | 4 | 5 | 6) {
            self.zf_status = Some(REGISTER_NAMES[code as usize]);
        }
    }

    pub fn imul(&mut self, destination: &str, source: &str) {
        let dst = register(destination);
        let src = register(source);
        self.emit_bytes(&[rex(true, dst >> 3, 0, src >> 3), 0x0F, 0xAF, modrm_byte(3, dst, src)]);
    }

    pub fn imul_imm(&mut self, destination: &str, source: &str, literal: i64) {
        let dst = register(destination);
        let src = register(source);
        if (-2i64.pow(31)..2i64.pow(31)).contains(&literal) {
            let r = rex(true, dst >> 3, 0, src >> 3);
            let modrm = modrm_byte(3, dst, src);
            if (-128..128).contains(&literal) {
                self.emit_bytes(&[r, 0x6B, modrm, literal as u8]);
            } else {
                let imm = (literal as i32).to_le_bytes();
                self.emit_bytes(&[r, 0x69, modrm, imm[0], imm[1], imm[2], imm[3]]);
            }
            return;
        }
        panic!("literal does not fit the three-operand imul form");
    }

    pub fn imul_high(&mut self, reg: &str) {
        let code = register(reg);
        self.emit([rex(true, 0, 0, code >> 3), 0xF7, 0xC0 | (0x5 << 3) | (code & 7)]);
    }

    pub fn test(&mut self, reg: &str) {
        let code = register(reg);
        self.emit([rex(true, code >> 3, 0, code >> 3), 0x85, modrm_byte(3, code, code)]);
        self.zf_status = Some(REGISTER_NAMES[code as usize]);
    }

    pub fn test_imm(&mut self, reg: &str, value: i64) {
        assert!((0..=127).contains(&value), "test mask does not fit in 8 bits");
        let code = register(reg);
        self.emit([rex(false, 0, 0, code >> 3), 0xF6, 0xC0 | (code & 7), value as u8 & 0xFF]);
    }

    pub fn setcc(&mut self, cond: &str) {
        self.emit_bytes(&[0x0F, 0x90 | condition(cond), 0xC0, 0x48, 0x0F, 0xB6, 0xC0]);
    }

    pub fn cqo(&mut self) {
        self.emit_bytes(&[0x48, 0x99]);
    }

    pub fn divide(&mut self, reg: &str, signed: bool) {
        let code = register(reg);
        let extension = if signed { 0x7 } else { 0x6 };
        self.emit_bytes(&[rex(true, 0, 0, code >> 3), 0xF7, 0xC0 | (extension << 3) | (code & 7)]);
    }

    pub fn divide32(&mut self, reg: &str) {
        let code = register(reg);
        let modrm = 0xC0 | (0x6 << 3) | (code & 7);
        if code >= 8 {
            self.emit_bytes(&[rex(false, 0, 0, code >> 3), 0xF7, modrm]);
        } else {
            self.emit_bytes(&[0xF7, modrm]);
        }
    }

    pub fn unary(&mut self, extension: u8, reg: &str) {
        let code = register(reg);
        self.emit([rex(true, 0, 0, code >> 3), 0xF7, 0xC0 | (extension << 3) | (code & 7)]);
    }

    pub fn shift_cl(&mut self, extension: u8) {
        self.shift_cl_reg("rax", extension);
    }

    /// `r/m64 shift-by-cl` into any register: extension 4 is SHL, 5 SHR, 7 SAR.
    pub fn shift_cl_reg(&mut self, reg: &str, extension: u8) {
        let code = register(reg);
        self.emit([rex(true, 0, 0, code >> 3), 0xD3,
                   0xC0 | (extension << 3) | (code & 7)]);
    }

    /// `rol reg, cl` (extension 0) or `ror reg, cl` (extension 1) into any register.
    pub fn rotate_cl_reg(&mut self, reg: &str, extension: u8) {
        self.shift_cl_reg(reg, extension);
    }

    pub fn rotate_cl(&mut self, extension: u8) {
        self.rotate_cl_reg("rax", extension);
    }

    pub fn shift_imm(&mut self, extension: u8, reg: &str, count: u8) {
        assert!(count <= 63, "shift count does not fit in six bits");
        let code = register(reg);
        if count == 1 {
            self.emit([rex(true, 0, 0, code >> 3), 0xD1, 0xC0 | (extension << 3) | (code & 7)]);
        } else {
            self.emit([rex(true, 0, 0, code >> 3), 0xC1,
                       0xC0 | (extension << 3) | (code & 7), count & 0xFF]);
        }
    }

    pub fn add_imm8(&mut self, reg: &str, value: i64) {
        let code = eight_bit(reg);
        self.emit([rex(false, 0, 0, code >> 3), 0x80, 0xC0 | (code & 7), value as u8 & 0xFF]);
    }

    /// Canonical multi-byte nops, largest first, so hot fall-through paths stay fast.
    const NOP_PATTERNS: &'static [(usize, &'static [u8])] = &[
        (9, &[0x66, 0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (8, &[0x0F, 0x1F, 0x84, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (7, &[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00]),
        (6, &[0x66, 0x0F, 0x1F, 0x44, 0x00, 0x00]),
        (5, &[0x0F, 0x1F, 0x44, 0x00, 0x00]),
        (4, &[0x0F, 0x1F, 0x40, 0x00]),
        (3, &[0x0F, 0x1F, 0x00]),
        (2, &[0x66, 0x90]),
        (1, &[0x90]),
    ];

    pub fn nop_pad(&mut self, mut size: usize) {
        while size > 0 {
            for (length, pattern) in Self::NOP_PATTERNS {
                if *length <= size {
                    self.emit(*pattern);
                    size -= *length;
                    break;
                }
            }
        }
    }

    pub fn store_byte(&mut self, base: &str, source: &str) {
        let base_code = register(base);
        let src_code = eight_bit(source);
        self.emit([rex(false, src_code >> 3, 0, base_code >> 3), 0x88,
                   modrm_byte(0, src_code, base_code)]);
    }

    pub fn store_byte_imm(&mut self, base: &str, value: i64) {
        let base_code = register(base);
        self.emit([rex(false, 0, 0, base_code >> 3), 0xC6, modrm_byte(0, 0, base_code),
                   value as u8 & 0xFF]);
    }

    pub fn store_qword(&mut self, base: &str, source: &str) {
        let base_code = register(base);
        let src_code = register(source);
        self.emit([rex(true, src_code >> 3, 0, base_code >> 3), 0x89,
                   modrm_byte(0, src_code, base_code)]);
    }

    pub fn step(&mut self, reg: &str, decrement: bool) {
        let code = register(reg);
        let extension = if decrement { 1 } else { 0 };
        self.emit([rex(true, 0, 0, code >> 3), 0xFF, 0xC0 | (extension << 3) | (code & 7)]);
    }

    pub fn add_rsp(&mut self, amount: i64) {
        let a = (amount as u32).to_le_bytes();
        self.emit_bytes(&[0x48, 0x81, 0xC4, a[0], a[1], a[2], a[3]]);
    }

    pub fn sub_rsp(&mut self, amount: i64) {
        let a = (amount as u32).to_le_bytes();
        self.emit_bytes(&[0x48, 0x81, 0xEC, a[0], a[1], a[2], a[3]]);
    }

    pub fn align_rsp(&mut self) {
        self.emit([0x48, 0x83, 0xE4, 0xF0]);
    }

    pub fn leave_ret(&mut self) {
        self.emit([0xC9, 0xC3]);
    }

    pub fn ret(&mut self) {
        self.emit([0xC3]);
    }

    pub fn movq_from_reg(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = register(source);
        self.emit([0x66, rex(true, 0, 0, src >> 3), 0x0F, 0x6E, 0xC0 | (dst << 3) | (src & 7)]);
    }

    /// pxor: zero (or xor) a pair of xmm registers, breaking merge dependencies.
    pub fn pxor(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, 0x0F, 0xEF, modrm_byte(3, dst, src)]);
    }

    /// cvtsi2sd: signed 64-bit integer to scalar double.
    pub fn cvtsi2sd(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = register(source);
        self.emit([0xF2, rex(true, dst >> 3, 0, src >> 3), 0x0F, 0x2A,
                   modrm_byte(3, dst, src)]);
    }

    /// sqrtsd: scalar double square root.
    pub fn sqrtsd(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0xF2, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x51,
                   modrm_byte(3, dst, src)]);
    }

    /// cvtsd2ss: scalar double to scalar single, rounding by MXCSR.
    pub fn cvtsd2ss(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0xF2, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x5A,
                   modrm_byte(3, dst, src)]);
    }

    /// cvtss2sd: scalar single to scalar double, exact widening.
    pub fn cvtss2sd(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0xF3, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x5A,
                   modrm_byte(3, dst, src)]);
    }

    /// roundsd: round a scalar double to an integral double (mode: 0
    /// nearest-even, 1 toward -inf, 2 toward +inf, 3 toward zero).
    pub fn roundsd(&mut self, destination: &str, source: &str, mode: u8) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x3A, 0x0B,
                   modrm_byte(3, dst, src), mode]);
    }

    /// minsd: scalar double minimum.
    pub fn minsd(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0xF2, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x5D,
                   modrm_byte(3, dst, src)]);
    }

    /// maxsd: scalar double maximum.
    pub fn maxsd(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0xF2, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x5F,
                   modrm_byte(3, dst, src)]);
    }
    /// cvttsd2si: scalar double to signed 64-bit integer, truncating.
    pub fn cvttsd2si(&mut self, destination: &str, source: &str) {
        let dst = register(destination);
        let src = xmm_register(source);
        self.emit([0xF2, rex(true, dst >> 3, 0, src >> 3), 0x0F, 0x2C,
                   modrm_byte(3, dst, src)]);
    }

    /// movsd xmm, xmm: copy a scalar double between registers.
    pub fn movsd_reg(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0xF2, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x10,
                   modrm_byte(3, dst, src)]);
    }

    /// movapd xmm, xmm: copy all 128 bits. Unlike movsd's register form this
    /// replaces the whole register instead of merging into it, so reading a
    /// hoisted constant cannot inherit a false dependence on the destination's
    /// previous value.
    pub fn movapd_reg(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x28,
                   modrm_byte(3, dst, src)]);
    }

    /// movsd xmm, [rbp+offset]: load a scalar double from a frame slot.
    pub fn movsd_load_rbp(&mut self, destination: &str, offset: i64) {
        let dst = xmm_register(destination);
        self.emit([0xF2, rex(false, dst >> 3, 0, 0), 0x0F, 0x10]);
        self.emit_rbp_displacement(dst, offset);
    }

    /// movsd [rbp+offset], xmm: store a scalar double into a frame slot.
    pub fn movsd_store_rbp(&mut self, offset: i64, source: &str) {
        let src = xmm_register(source);
        self.emit([0xF2, rex(false, src >> 3, 0, 0), 0x0F, 0x11]);
        self.emit_rbp_displacement(src, offset);
    }

    /// movsd [base], xmm: store a scalar double through a base register.
    pub fn movsd_store_reg(&mut self, base: &str, source: &str) {
        let src = xmm_register(source);
        let base_code = register(base);
        self.emit([0xF2, rex(false, src >> 3, 0, base_code >> 3), 0x0F, 0x11,
                   modrm_byte(0, src, base_code)]);
    }

    fn rip_xmm_op(&mut self, destination: &str, prefix: u8, opcode: u8,
                  text: &str, interned: Option<&Rc<str>>) {
        let dst = xmm_register(destination);
        self.emit_with_rel32(
            &[prefix, rex(false, dst >> 3, 0, 0), 0x0F, opcode, (dst & 7) << 3 | 5],
            text,
            interned,
        );
    }

    /// movsd xmm, [rip+target]: load a scalar double constant from `.rodata`.
    #[inline]
    pub fn movsd_load_rip(&mut self, destination: &str, target: impl LabelName) {
        self.rip_xmm_op(destination, 0xF2, 0x10, target.text(), target.interned());
    }

    /// movupd xmm, [rbp+offset]: load a pair of doubles from the frame.
    /// movupd xmm, [rbp+offset]: load a pair of doubles from the frame. The
    /// unaligned-safe opcode (0F 10) is load-bearing for the register
    /// save/restore wrappers (ADR-746, ADR-757): their frame pointer's
    /// alignment depends on the caller's discipline, which the foreign
    /// boundary does not guarantee.
    pub fn movupd_load_rbp_disp(&mut self, destination: &str, offset: i64) {
        let dst = xmm_register(destination);
        self.emit([0x66, rex(false, dst >> 3, 0, 0), 0x0F, 0x10]);
        self.emit_rbp_displacement(dst, offset);
    }

    /// movupd [rbp+offset], xmm: store a pair of doubles into the frame with
    /// the unaligned-safe opcode (0F 11), mirroring the load.
    pub fn movupd_store_rbp_disp(&mut self, offset: i64, source: &str) {
        let src = xmm_register(source);
        self.emit([0x66, rex(false, src >> 3, 0, 0), 0x0F, 0x11]);
        self.emit_rbp_displacement(src, offset);
    }

    /// movupd [rsp+offset], xmm: store a pair of doubles at a stack-pointer
    /// displacement with the unaligned-safe opcode (0F 11). The register
    /// save/restore wrappers (ADR-746, ADR-757) keep their save areas
    /// rsp-relative, because the real body they call may rebase rsp for the
    /// Win64 boundary and rbp-relative areas would then read the wrong slots.
    pub fn movupd_store_rsp_disp(&mut self, offset: i64, source: &str) {
        let src = xmm_register(source);
        let r = rex(false, src >> 3, 0, 0);
        if (-128..=127).contains(&offset) {
            self.emit_bytes(&[0x66, r, 0x0F, 0x11, 0x44 | ((src & 7) << 3), 0x24, offset as u8]);
        } else {
            let d = (offset as i32).to_le_bytes();
            self.emit_bytes(&[0x66, r, 0x0F, 0x11, 0x84 | ((src & 7) << 3), 0x24,
                              d[0], d[1], d[2], d[3]]);
        }
    }

    /// movupd xmm, [rsp+offset]: load a pair of doubles from a stack-pointer
    /// displacement, mirroring the store.
    pub fn movupd_load_rsp_disp(&mut self, destination: &str, offset: i64) {
        let dst = xmm_register(destination);
        let r = rex(false, dst >> 3, 0, 0);
        if (-128..=127).contains(&offset) {
            self.emit_bytes(&[0x66, r, 0x0F, 0x10, 0x44 | ((dst & 7) << 3), 0x24, offset as u8]);
        } else {
            let d = (offset as i32).to_le_bytes();
            self.emit_bytes(&[0x66, r, 0x0F, 0x10, 0x84 | ((dst & 7) << 3), 0x24,
                              d[0], d[1], d[2], d[3]]);
        }
    }

    /// movupd xmm, [base+index*8+offset]: load a pair of doubles with SIB.
    pub fn movupd_load_sib(&mut self, destination: &str, base: &str, index: &str,
                           scale_log2: u8, offset: i64) {
        let dst = xmm_register(destination);
        let base_code = register(base);
        let index_code = register(index);
        let prefix = rex(false, dst >> 3, (index_code >> 3) & 1, (base_code >> 3) & 1);
        self.emit([0x66, prefix, 0x0F, 0x28,
                   0x80 | (dst << 3) | 4,
                   (scale_log2 << 6) | ((index_code & 7) << 3) | (base_code & 7)]);
        self.emit(((offset as u32) & 0xFFFFFFFF).to_le_bytes());
    }

    /// movupd [base+index*8+offset], xmm: store a pair of doubles with SIB.
    pub fn movupd_store_sib(&mut self, base: &str, index: &str, scale_log2: u8,
                            offset: i64, source: &str) {
        let src = xmm_register(source);
        let base_code = register(base);
        let index_code = register(index);
        let prefix = rex(false, src >> 3, (index_code >> 3) & 1, (base_code >> 3) & 1);
        self.emit([0x66, prefix, 0x0F, 0x29,
                   0x80 | (src << 3) | 4,
                   (scale_log2 << 6) | ((index_code & 7) << 3) | (base_code & 7)]);
        self.emit(((offset as u32) & 0xFFFFFFFF).to_le_bytes());
    }

    /// Packed-double arithmetic: 0x58 addpd, 0x59 mulpd, 0x5C subpd, 0x5E divpd.
    pub fn packed_arith(&mut self, opcode: u8, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, rex(false, dst >> 3, 0, src >> 3), 0x0F, opcode,
                   modrm_byte(3, dst, src)]);
    }

    /// unpcklpd xmm, xmm: broadcast the low double into both lanes.
    pub fn unpcklpd(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x14,
                   modrm_byte(3, dst, src)]);
    }

    /// movsd xmm, [base+index*8+offset]: load a scalar double array element.
    /// The scale is fixed by the caller-passed log2, so f64 (8-byte) elements
    /// use 3. SIB addressing with a disp32, mirroring movdqu_load_indexed.
    pub fn movsd_load_indexed(&mut self, destination: &str, base: &str, index: &str,
                              scale_log2: u8, offset: i64) {
        let dst = xmm_register(destination);
        let base_code = register(base);
        let index_code = register(index);
        let prefix = rex(false, dst >> 3, (index_code >> 3) & 1, (base_code >> 3) & 1);
        self.emit([0xF2, prefix, 0x0F, 0x10,
                   0x80 | (dst << 3) | 4,
                   (scale_log2 << 6) | ((index_code & 7) << 3) | (base_code & 7)]);
        self.emit(((offset as u32) & 0xFFFFFFFF).to_le_bytes());
    }

    /// movsd [base+index*8+offset], xmm: store a scalar double array element.
    pub fn movsd_store_indexed(&mut self, base: &str, index: &str, scale_log2: u8,
                               offset: i64, source: &str) {
        let src = xmm_register(source);
        let base_code = register(base);
        let index_code = register(index);
        let prefix = rex(false, src >> 3, (index_code >> 3) & 1, (base_code >> 3) & 1);
        self.emit([0xF2, prefix, 0x0F, 0x11,
                   0x80 | (src << 3) | 4,
                   (scale_log2 << 6) | ((index_code & 7) << 3) | (base_code & 7)]);
        self.emit(((offset as u32) & 0xFFFFFFFF).to_le_bytes());
    }

    /// Scalar-double arithmetic: 0x58 addsd, 0x59 mulsd, 0x5C subsd, 0x5E divsd.
    pub fn arithsd(&mut self, opcode: u8, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0xF2, rex(false, dst >> 3, 0, src >> 3), 0x0F, opcode,
                   modrm_byte(3, dst, src)]);
    }

    /// ucomisd xmm, xmm: ordered unordered compare, flags like a float `cmp`.
    pub fn ucomisd(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, rex(false, dst >> 3, 0, src >> 3), 0x0F, 0x2E,
                   modrm_byte(3, dst, src)]);
    }

    /// ucomisd xmm, [rip+target]: compare against a literal's `.rodata` bytes
    /// directly - one uop where a register load plus a compare would be two.
    #[inline]
    pub fn ucomisd_mem(&mut self, destination: &str, target: impl LabelName) {
        self.rip_xmm_op(destination, 0x66, 0x2E, target.text(), target.interned());
    }

    /// setcc into any 8-bit register (the plain setcc always targets al).
    pub fn setcc_reg(&mut self, cond: &str, reg8: &str) {
        let code = eight_bit(reg8);
        self.emit([0x0F, 0x90 | condition(cond), 0xC0 | code]);
    }
    /// and r8, r8: combine two setcc results in one register pair.
    pub fn and8(&mut self, destination: &str, source: &str) {
        let dst = eight_bit(destination);
        let src = eight_bit(source);
        if dst >= 4 || src >= 4 {
            self.emit([rex(false, src >> 3, 0, dst >> 3)]);
        }
        self.emit([0x20, modrm_byte(3, src, dst)]);
    }

    /// setcc into ah, the REX-less high-byte form (rm=100 without a REX
    /// prefix is ah; with one it would be spl). The ordered float comparison
    /// keeps its whole combine inside rax, so no parked operand register
    /// (cl included) is disturbed while an outer operation evaluates it.
    pub fn setcc_ah(&mut self, cond: &str) {
        self.emit([0x0F, 0x90 | condition(cond), 0xC4]);
    }

    /// `and al, ah`, REX-less: ah's only valid encoding in 64-bit mode.
    pub fn and_al_ah(&mut self) {
        self.emit([0x22, 0xC4]);
    }

    /// `or al, ah`, REX-less: the unordered-true combine for `!=`.
    pub fn or_al_ah(&mut self) {
        self.emit([0x0A, 0xC4]);
    }

    /// or r8, r8: combine two setcc results when either may hold.
    pub fn or8(&mut self, destination: &str, source: &str) {
        let dst = eight_bit(destination);
        let src = eight_bit(source);
        if dst >= 4 || src >= 4 {
            self.emit([rex(false, src >> 3, 0, dst >> 3)]);
        }
        self.emit([0x08, modrm_byte(3, src, dst)]);
    }

    /// movsd [rsp], xmm: park a scalar double at the top of the stack.
    pub fn movsd_store_rsp(&mut self, source: &str) {
        let src = xmm_register(source);
        self.emit([0xF2, rex(false, src >> 3, 0, 0), 0x0F, 0x11,
                   (src & 7) << 3 | 0x04, 0x24]);
    }

    /// movsd xmm, [rsp]: recall a scalar double parked at the top of the stack.
    pub fn movsd_load_rsp(&mut self, destination: &str) {
        let dst = xmm_register(destination);
        self.emit([0xF2, rex(false, dst >> 3, 0, 0), 0x0F, 0x10,
                   (dst & 7) << 3 | 0x04, 0x24]);
    }

    /// movzx r64, al: zero-extend al into a 64-bit register after a setcc chain.
    pub fn movzx_from_al(&mut self, destination: &str) {
        let dst = register(destination);
        if dst >= 8 {
            self.emit([rex(false, dst >> 3, 0, 0)]);
        }
        self.emit([0x0F, 0xB6, 0xC0 | dst]);
    }

    /// movq r64, xmm: move the low 64 bits of an xmm register into a GP register.
    pub fn movq_to_reg(&mut self, destination: &str, source: &str) {
        let dst = register(destination);
        let src = xmm_register(source);
        self.emit([0x66, rex(true, src >> 3, 0, dst >> 3), 0x0F, 0x7E,
                   modrm_byte(3, src, dst)]);
    }

    pub fn punpcklqdq(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, 0x0F, 0x6C, 0xC0 | (dst << 3) | src]);
    }

    pub fn paddq_reg(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, 0x0F, 0xD4, 0xC0 | (dst << 3) | src]);
    }

    pub fn movdqu_load_indexed(&mut self, destination: &str, base: &str, index: &str,
                               scale_log2: u8, offset: i64) {
        let dst = xmm_register(destination);
        let base_code = register(base);
        let index_code = register(index);
        let prefix = rex(false, 0, (index_code >> 3) & 1, (base_code >> 3) & 1);
        self.emit([0xF3, prefix, 0x0F, 0x6F,
                   0x80 | (dst << 3) | 4,
                   (scale_log2 << 6) | ((index_code & 7) << 3) | (base_code & 7)]);
        self.emit(((offset as u32) & 0xFFFFFFFF).to_le_bytes());
    }

    pub fn movdqu_store_indexed(&mut self, base: &str, index: &str, scale_log2: u8,
                                offset: i64, source: &str) {
        let src = xmm_register(source);
        let base_code = register(base);
        let index_code = register(index);
        let prefix = rex(false, 0, (index_code >> 3) & 1, (base_code >> 3) & 1);
        self.emit([0xF3, prefix, 0x0F, 0x7F,
                   0x80 | (src << 3) | 4,
                   (scale_log2 << 6) | ((index_code & 7) << 3) | (base_code & 7)]);
        self.emit(((offset as u32) & 0xFFFFFFFF).to_le_bytes());
    }

    /// punpcklbw: interleave the low bytes of two xmm registers.
    pub fn punpcklbw(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, 0x0F, 0x60, 0xC0 | (dst << 3) | src]);
    }

    /// punpcklwd: interleave the low words of two xmm registers.
    pub fn punpcklwd(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, 0x0F, 0x61, 0xC0 | (dst << 3) | src]);
    }

    /// punpckldq: interleave the low doublewords of two xmm registers.
    pub fn punpckldq(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, 0x0F, 0x62, 0xC0 | (dst << 3) | src]);
    }

    /// pcmpeqb: per-byte equality mask of two xmm registers.
    pub fn pcmpeqb(&mut self, destination: &str, source: &str) {
        let dst = xmm_register(destination);
        let src = xmm_register(source);
        self.emit([0x66, 0x0F, 0x74, modrm_byte(3, dst, src)]);
    }

    /// movmskb: the per-byte sign bits of an xmm register into a GPR.
    pub fn movmskb(&mut self, destination: &str, source: &str) {
        let dst = register(destination);
        let src = xmm_register(source);
        self.emit([0x66, rex(false, dst >> 3, 0, 0), 0x0F, 0xD7,
                   modrm_byte(3, dst, src)]);
    }

    /// movdqu_load_base: 16 bytes from a base register into an xmm register.
    pub fn movdqu_load_base(&mut self, destination: &str, base: &str) {
        let dst = xmm_register(destination);
        let base_code = register(base);
        self.emit([0xF3, rex(false, 0, 0, base_code >> 3), 0x0F, 0x6F,
                   modrm_byte(0, dst, base_code)]);
    }

    /// repz_cmpsb: compare [rsi] and [rdi] byte by byte up to rcx bytes.
    pub fn repz_cmpsb(&mut self) {
        self.emit([0xF3, 0xA6]);
    }

    /// rep_stosb: fill [rdi] with al for rcx bytes.
    pub fn rep_stosb(&mut self) {
        self.emit([0xF3, 0xAA]);
    }

    /// rep_movsb: copy rcx bytes from [rsi] to [rdi].
    pub fn rep_movsb(&mut self) {
        self.emit([0xF3, 0xA4]);
    }

    /// repne_scasb: scan [rdi] for the byte in al, up to rcx bytes.
    pub fn repne_scasb(&mut self) {
        self.emit([0xF2, 0xAE]);
    }

    pub fn popcnt(&mut self, destination: &str, source: &str) {
        let dst = register(destination);
        let src = register(source);
        self.emit([0xF3, rex(true, dst >> 3, 0, src >> 3), 0x0F, 0xB8,
                   modrm_byte(3, dst, src)]);
    }

    pub fn lzcnt(&mut self, destination: &str, source: &str) {
        let dst = register(destination);
        let src = register(source);
        self.emit([0xF3, rex(true, dst >> 3, 0, src >> 3), 0x0F, 0xBD,
                   modrm_byte(3, dst, src)]);
    }

    /// bsr: the index of the highest set bit; the zero flag clears when the source is zero.
    pub fn bsr(&mut self, destination: &str, source: &str) {
        let dst = register(destination);
        let src = register(source);
        self.emit([rex(true, dst >> 3, 0, src >> 3), 0x0F, 0xBD,
                   modrm_byte(3, dst, src)]);
    }

    pub fn tzcnt(&mut self, destination: &str, source: &str) {
        let dst = register(destination);
        let src = register(source);
        self.emit([0xF3, rex(true, dst >> 3, 0, src >> 3), 0x0F, 0xBC,
                   modrm_byte(3, dst, src)]);
    }

    pub fn bswap(&mut self, reg: &str) {
        let code = register(reg);
        self.emit([rex(true, 0, 0, code >> 3), 0x0F, 0xC8 | (code & 7)]);
    }

    /// 32-bit reg-reg ALU op (REX.W clear): 0x01 add, 0x09 or, 0x21 and,
    /// 0x29 sub, 0x31 xor; the destination's upper half is cleared.
    pub fn binary32(&mut self, opcode: u8, destination: &str, source: &str) {
        let dst = register(destination);
        let src = register(source);
        self.emit([rex(false, src >> 3, 0, dst >> 3), opcode, modrm_byte(3, src, dst)]);
    }

    /// `ror r32, imm8`: rotate right the low 32 bits and clear the upper half.
    pub fn ror32_imm(&mut self, reg: &str, count: u8) {
        assert!(count <= 31, "32-bit rotate count does not fit in five bits");
        let code = register(reg);
        let r = rex(false, 0, 0, code >> 3);
        if count == 1 {
            self.emit([r, 0xD1, 0xC8 | (code & 7)]);
        } else {
            self.emit([r, 0xC1, 0xC8 | (code & 7), count]);
        }
    }

    /// `shr r32, imm8`: shift right the low 32 bits and clear the upper half.
    pub fn shr32_imm(&mut self, reg: &str, count: u8) {
        assert!(count <= 31, "32-bit shift count does not fit in five bits");
        let code = register(reg);
        let r = rex(false, 0, 0, code >> 3);
        if count == 1 {
            self.emit([r, 0xD1, 0xE8 | (code & 7)]);
        } else {
            self.emit([r, 0xC1, 0xE8 | (code & 7), count]);
        }
    }

    /// `ror r64, imm8`: rotate right all 64 bits.
    pub fn ror64_imm(&mut self, reg: &str, count: u8) {
        assert!((1..=63).contains(&count), "64-bit rotate count out of range");
        let code = register(reg);
        let r = rex(true, 0, 0, code >> 3);
        if count == 1 {
            self.emit([r, 0xD1, 0xC8 | (code & 7)]);
        } else {
            self.emit([r, 0xC1, 0xC8 | (code & 7), count]);
        }
    }

    /// `bswap r32`: byte-swap the low 32 bits and clear the upper half.
    pub fn bswap32(&mut self, reg: &str) {
        let code = register(reg);
        self.emit([rex(false, 0, 0, code >> 3), 0x0F, 0xC8 | (code & 7)]);
    }


    /// `syscall`: the SysV instruction that enters the kernel with rax.
    pub fn syscall(&mut self) {
        self.emit([0x0F, 0x05]);
    }

    pub fn hlt(&mut self) {
        self.emit([0xF4]);
    }
}
