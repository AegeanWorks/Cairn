//! Code generation, first slice: the entry stub and frameless functions with simple expressions.
//!
//! The byte-level parity gate compares `.text` with the Python generator over a curated set of
//! simple sources. Wider lowering shapes are added in later slices.

use std::borrow::Cow;
use crate::codegen::function_label;
use crate::image::{Artifact, FastMap, SlotSet, SmallMap, ENTRY_LABEL, ReadOnlyData, WritableData};
use crate::machine::{Assembler, LabelName};
use crate::runtime::{emit_runtime, OUT_FLUSH_LABEL, PRINT_CHAR_LABEL, PRINT_HEX_LABEL, PRINT_LABEL};
use crate::syntax::{Expr, Program, Stmt};

/// The array spans declared in one function: `(base slot, element count)`.
fn collect_arrays(block: &crate::syntax::Block, found: &mut Vec<(i64, usize)>) {
    for statement in &block.statements {
        match statement {
            Stmt::Let { slot, array_size: Some(size), .. } => found.push((*slot, *size)),
            Stmt::If { then_block, else_block, .. } => {
                collect_arrays(then_block, found);
                if let Some(otherwise) = else_block {
                    collect_arrays(otherwise, found);
                }
            }
            Stmt::While { body, .. } | Stmt::Block(body) => collect_arrays(body, found),
            _ => {}
        }
    }
}

/// The base slots of one function's `[N]f64` arrays: loads and stores through
/// these elements move scalar doubles, not i64 words.
fn collect_float_arrays(block: &crate::syntax::Block,
                        found: &mut SlotSet) {
    for statement in &block.statements {
        match statement {
            Stmt::Let { slot, array_size: Some(_), type_name, .. }
                if type_name == "f64" => { found.insert(*slot); }
            Stmt::If { then_block, else_block, .. } => {
                collect_float_arrays(then_block, found);
                if let Some(otherwise) = else_block {
                    collect_float_arrays(otherwise, found);
                }
            }
            Stmt::While { body, .. } | Stmt::Block(body) => collect_float_arrays(body, found),
            _ => {}
        }
    }
}

/// The f64 bindings inside a `for` body: the one construct the combined
/// analysis walk leaves to the standalone collectors.
fn collect_float_slots_block(block: &crate::syntax::Block,
                             found: &mut SlotSet) {
    for statement in &block.statements {
        match statement {
            Stmt::Let { slot, type_name, array_size: None, .. }
                if type_name == "f64" => { found.insert(*slot); }
            Stmt::If { then_block, else_block, .. } => {
                collect_float_slots_block(then_block, found);
                if let Some(else_block) = else_block {
                    collect_float_slots_block(else_block, found);
                }
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } | Stmt::Block(body) => {
                collect_float_slots_block(body, found);
            }
            _ => {}
        }
    }
}

fn assigned_slots(block: &crate::syntax::Block) -> SlotSet {
    let mut found = SlotSet::default();
    for statement in &block.statements {
        match statement {
            Stmt::Let { slot, .. } | Stmt::Assign { slot, .. } => {
                found.insert(*slot);
            }
            _ => {}
        }
    }
    found
}

/// The compact width of a type name: 1 = u8, 2 = u32, 0 = an 8-byte element.
/// Whether the program calls an arena or buffer builtin. A program that never
/// touches them keeps the old image, so the arena costs nothing (ADR-399).
fn uses_arena(program: &Program) -> bool {
    fn called(name: &str) -> bool {
        matches!(name, "arena_alloc" | "arena_mark" | "arena_reset" | "slice_from"
            | "buf_new" | "buf_push" | "buf_view" | "buf_at" | "buf_len" | "buf_clear"
            | "buf_push_str" | "buf_push_i64" | "buf_push_hex" | "buf_push_f64" | "buf_push_f64_le" | "buf_push_f64_be" | "buf_push_f32_le" | "buf_push_f32_be" | "buf_push_repeat" | "buf_push_u16_le" | "buf_push_u16_be" | "buf_push_u32_le" | "buf_push_i64_le" | "buf_push_u32_be" | "buf_push_i64_be"
            | "buf_set_u16_le" | "buf_set_u32_le" | "buf_set_u16_be" | "buf_set_u32_be" | "buf_set_u64_le" | "buf_set_u64_be" | "buf_set_f32_le" | "buf_set_f32_be" | "buf_set_f64_le" | "buf_set_f64_be"
            | "map_new" | "map_set" | "map_get" | "map_has" | "map_len" | "map_del"
            | "map_key_at" | "map_val_at"
            | "fs_read" | "env_get" | "fs_cwd" | "fs_temp_dir" | "stdin_read_all" | "stdin_read_line" | "bytes_to_lower" | "bytes_to_upper"
            | "bytes_concat" | "bytes_replace" | "bytes_replace_nocase" | "bytes_swap_case" | "bytes_center" | "bytes_repeat" | "bytes_reverse" | "bytes_pad_left" | "bytes_pad_right"
            | "hex_encode" | "hex_decode" | "base64_encode" | "base64_decode"
            | "base64url_encode" | "base64url_encode_unpadded" | "base64url_decode"
            | "url_encode" | "url_decode" | "path_join" | "bytes_utf8_encode"
            | "hash_sha256" | "hash_sha256_hex" | "hash_sha1" | "hash_sha1_hex"
            | "hash_sha512" | "hash_sha512_hex" | "hash_sha384" | "hash_sha384_hex"
            | "hash_sha224" | "hash_sha224_hex"
            | "hash_sha512_256" | "hash_sha512_256_hex"
            | "hash_hmac_sha256" | "hash_hmac_sha256_hex" | "hash_hmac_sha1" | "hash_hmac_sha1_hex"
            | "hash_hmac_sha512" | "hash_hmac_sha512_hex" | "hash_hmac_sha384" | "hash_hmac_sha384_hex"
            | "bytes_utf16le_encode" | "bytes_utf16le_decode" | "bytes_utf16be_encode" | "bytes_utf16be_decode"
            | "bytes_utf8_with_bom" | "bytes_utf16le_encode_bom" | "bytes_utf16be_encode_bom" | "bytes_utf16_decode_auto"
            | "bytes_utf32le_encode" | "bytes_utf32le_decode" | "bytes_utf32be_encode" | "bytes_utf32be_decode"
            | "bytes_utf32le_encode_bom" | "bytes_utf32be_encode_bom" | "bytes_utf32_decode_auto"
            | "bytes_hexdump" | "bytes_line" | "bytes_trim_chars" | "path_normalize")
    }
    fn scan_expression(expression: &Expr) -> bool {
        match expression {
            Expr::Call { name, arguments, .. } => {
                called(name) || arguments.iter().any(scan_expression)
            }
            Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => scan_expression(inner),
            Expr::Binary { children, .. } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                scan_expression(left) || scan_expression(right)
            }
            Expr::Index { operand, index, .. } => scan_expression(operand) || scan_expression(index),
            Expr::Field { operand, .. } => scan_expression(operand),
            Expr::ArrayLiteral { elements, .. } => elements.iter().any(scan_expression),
            Expr::ArrayFill { value, .. } => scan_expression(value),
            Expr::Cast { inner, .. } => scan_expression(inner),
            Expr::StructLiteral { arguments, .. } | Expr::EnumLiteral { arguments, .. } => {
                arguments.iter().any(scan_expression)
            }
            _ => false,
        }
    }
    fn scan_block(block: &crate::syntax::Block) -> bool {
        block.statements.iter().any(|statement| match statement {
            Stmt::Let { value, .. } | Stmt::Assign { value, .. } | Stmt::Return { value, .. } => {
                scan_expression(value)
            }
            Stmt::ExprStmt { expression, .. } => scan_expression(expression),
            Stmt::If { condition, then_block, else_block, .. } => {
                scan_expression(condition) || scan_block(then_block)
                    || else_block.as_ref().is_some_and(|other| scan_block(other))
            }
            Stmt::While { condition, body, .. } => scan_expression(condition) || scan_block(body),
            Stmt::For { start, end, body, .. } => {
                scan_expression(start) || scan_expression(end) || scan_block(body)
            }
            Stmt::Block(inner) => scan_block(inner),
            Stmt::Match { scrutinee, arms, .. } => {
                scan_expression(scrutinee) || arms.iter().any(|arm| scan_block(&arm.body))
            }
            _ => false,
        })
    }
    program.functions.iter().any(|function| scan_block(&function.body))
}
/// The frame slot of an aggregate argument passed by name.
fn aggregate_argument_slot(argument: &Expr) -> Option<i64> {
    match crate::optimize::peel_parens(Some(argument)).unwrap() {
        Expr::Name { slot, .. } => Some(*slot),
        _ => None,
    }
}
fn compact_width(type_name: &str) -> u8 {
    match type_name {
        "u8" => 1,
        "u32" => 2,
        _ => 0,
    }
}

fn element_bytes(width: u8) -> i64 {
    match width {
        1 => 1,
        2 => 4,
        _ => 8,
    }
}

fn array_slot_count(size: usize, width: u8) -> i64 {
    ((size as i64 * element_bytes(width) + 7) / 8).max(1)
}

fn scale_of(element: i64) -> u8 {
    match element {
        1 => 0,
        2 => 1,
        4 => 2,
        _ => 3,
    }
}

fn collect_array_widths(block: &crate::syntax::Block, found: &mut SmallMap<i64, u8>) {
    for statement in &block.statements {
        match statement {
            Stmt::Let { slot, type_name, array_size: Some(_), .. } => {
                found.insert(*slot, compact_width(type_name));
            }
            Stmt::If { then_block, else_block, .. } => {
                collect_array_widths(then_block, found);
                if let Some(otherwise) = else_block {
                    collect_array_widths(otherwise, found);
                }
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } | Stmt::Block(body) => {
                collect_array_widths(body, found);
            }
            _ => {}
        }
    }
}

fn literal_offset(expression: &Expr) -> Option<i64> {
    match crate::optimize::peel_parens(Some(expression)).unwrap() {
        Expr::IntLiteral { value, .. } => Some(*value as i64),
        _ => None,
    }
}

fn in_array(slot: i64, arrays: &[(i64, usize)]) -> bool {
    arrays.iter().any(|(base, size)| slot >= *base && slot < *base + *size as i64)
}

/// The `(operand, count)` of `(a >> k) & (2**(64-k)-1)`, the logical-shift peephole.
/// The `(slot, log2(scale), addend)` of `slot * 2**k + addend`, when it fits one lea.
fn scaled_sum_terms(expression: &Expr) -> Option<(i64, u32, i128)> {
    let Expr::Binary {op, children, ..} =
        crate::optimize::peel_parens(Some(expression)).unwrap() else { return None };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "+" {
        return None;
    }
    for (literal, product) in [(left.as_ref(), right.as_ref()), (right.as_ref(), left.as_ref())] {
        let Expr::IntLiteral { value: addend, .. } =
            crate::optimize::peel_parens(Some(literal)).unwrap() else { continue };
        let Expr::Binary {op: product_op, children, ..} =
            crate::optimize::peel_parens(Some(product)).unwrap() else { continue };
            let crate::syntax::ExprPair { left: factor, right: named } = &**children;
        if product_op != "*" {
            continue;
        }
        let (slot, scale) = match (crate::optimize::peel_parens(Some(factor)).unwrap(),
                                   crate::optimize::peel_parens(Some(named)).unwrap()) {
            (Expr::IntLiteral { value, .. }, Expr::Name { slot, .. }) => (*slot, *value),
            (Expr::Name { slot, .. }, Expr::IntLiteral { value, .. }) => (*slot, *value),
            _ => continue,
        };
        let log2 = match scale {
            3 => 1,
            5 => 2,
            9 => 3,
            _ => continue,
        };
        return Some((slot, log2, *addend));
    }
    None
}

fn is_plus_step(expression: &Expr, slot: i64, amount: i128) -> bool {
    let Expr::Binary {op, children, ..} =
        crate::optimize::peel_parens(Some(expression)).unwrap() else { return false };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    op == "+" && expr_slot(left) == Some(slot)
        && matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
            Expr::IntLiteral { value, .. } if *value == amount)
}

fn body_is_copy_free(block: &crate::syntax::Block) -> bool {
    fn expression(expr: &Expr) -> bool {
        match expr {
            Expr::Call { .. } => true,
            Expr::Binary {op, children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                op == "/" || op == "%" || expression(left) || expression(right)
            }
            Expr::Unary { operand, .. } | Expr::Parens { inner: operand, .. } => expression(operand),
            Expr::Index { operand, index, .. } => expression(operand) || expression(index),
            Expr::ArrayLiteral { elements, .. } => elements.iter().any(expression),
            Expr::ArrayFill { value, .. } => expression(value),
            _ => false,
        }
    }
    fn statements(block: &crate::syntax::Block) -> bool {
        for statement in &block.statements {
            match statement {
                Stmt::Let { value, .. } | Stmt::Assign { value, .. }
                | Stmt::Return { value, .. } | Stmt::ExprStmt { expression: value, .. } => {
                    if expression(value) {
                        return false;
                    }
                }
                Stmt::If { condition, then_block, else_block, .. } => {
                    if expression(condition) || !statements(then_block)
                        || else_block.as_ref().is_some_and(|other| !statements(other)) {
                        return false;
                    }
                }
                Stmt::While { condition, body, .. } => {
                    if expression(condition) || !statements(body) {
                        return false;
                    }
                }
                Stmt::Block(inner) => {
                    if !statements(inner) {
                        return false;
                    }
                }
                _ => {}
            }
        }
        true
    }
    statements(block)
}

/// Whether a function is a two-parameter pure-text pair-inline candidate.
fn is_pair_shape(function: &crate::syntax::Function) -> bool {
    if function.slots != 2 || function.parameters.len() != 2 {
        return false;
    }
    let value_slot = function.parameters[1].slot;
    fn block_has_guard(block: &crate::syntax::Block, slot: i64) -> bool {
        for statement in &block.statements {
            if let Stmt::If { condition, .. } = statement {
                if let Expr::Binary {op, children, ..} =
                    crate::optimize::peel_parens(Some(condition)).unwrap() {
                    let crate::syntax::ExprPair { left: left, right: right } = &**children;
                    if op == "==" {
                        let names = [expr_slot(left), expr_slot(right)];
                        let zeros = [
                            matches!(crate::optimize::peel_parens(Some(left)).unwrap(),
                                Expr::IntLiteral { value, .. } if *value == 0),
                            matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
                                Expr::IntLiteral { value, .. } if *value == 0),
                        ];
                        if names.contains(&Some(slot)) && zeros.contains(&true) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
    block_has_guard(&function.body, value_slot)
}

fn rebinds_parameters(block: &crate::syntax::Block, count: usize) -> bool {
    for statement in &block.statements {
        match statement {
            Stmt::Assign { slot, .. } if *slot >= 0 && (*slot as usize) < count => return true,
            Stmt::If { then_block, else_block, .. } => {
                if rebinds_parameters(then_block, count)
                    || else_block.as_ref().is_some_and(|other| rebinds_parameters(other, count)) {
                    return true;
                }
            }
            Stmt::While { body, .. } | Stmt::Block(body) => {
                if rebinds_parameters(body, count) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// The `(operand, count)` of `(a >> k) << k`, the drop-then-restore mask.
fn shift_through_shape(expression: &Expr) -> Option<(&Expr, u8)> {
    let Expr::Binary {op, children, ..} =
        crate::optimize::peel_parens(Some(expression)).unwrap() else { return None };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "<<" {
        return None;
    }
    let count = match crate::optimize::peel_parens(Some(right)).unwrap() {
        Expr::IntLiteral { value, .. } if *value >= 1 && *value <= 63 => *value as u32,
        _ => return None,
    };
    let Expr::Binary {op: inner_op, children, ..} =
        crate::optimize::peel_parens(Some(left)).unwrap() else { return None };
        let crate::syntax::ExprPair { left: operand, right: inner_count } = &**children;
    if inner_op != ">>" {
        return None;
    }
    if !matches!(crate::optimize::peel_parens(Some(inner_count)).unwrap(),
        Expr::IntLiteral { value, .. } if *value as u32 == count) {
        return None;
    }
    Some((crate::optimize::peel_parens(Some(operand)).unwrap(), count as u8))
}

/// A Binary that lowers into a scratch register without touching rax: a name
/// or literal operand combined with a literal by one arithmetic, logic or
/// shift instruction, with the literal's order respected for `-`.
fn leaf_binary_shape(expression: &Expr) -> bool {
    let Expr::Binary { op, children, .. } = expression else { return false };
    let crate::syntax::ExprPair { left, right } = &**children;
    let l = crate::optimize::peel_parens(Some(left)).unwrap();
    let r = crate::optimize::peel_parens(Some(right)).unwrap();
    let nameish = |e: &Expr| matches!(e, Expr::Name { .. } | Expr::IntLiteral { .. });
    match op.as_str() {
        "+" | "&" | "|" | "^" =>
            (nameish(l) && matches!(r, Expr::IntLiteral { .. }))
            || (matches!(l, Expr::IntLiteral { .. }) && nameish(r)),
        "-" =>
            (nameish(l) && matches!(r, Expr::IntLiteral { .. }))
            || (matches!(l, Expr::IntLiteral { .. }) && matches!(r, Expr::Name { .. })),
        "<<" | ">>" => nameish(l) && matches!(r, Expr::IntLiteral { .. }),
        _ => false,
    }
}

fn logical_shift_shape(expression: &Expr) -> Option<(&Expr, u8)> {
    let Expr::Binary {op, children, ..} = expression else { return None };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "&" {
        return None;
    }
    let Expr::Binary {op: shift_op, children, ..} =
        crate::optimize::peel_parens(Some(left)).unwrap() else { return None };
        let crate::syntax::ExprPair { left: operand, right: count } = &**children;
    if shift_op != ">>" {
        return None;
    }
    let shift = match crate::optimize::peel_parens(Some(count)).unwrap() {
        Expr::IntLiteral { value, .. } if *value >= 1 && *value <= 63 => *value as u32,
        _ => return None,
    };
    match crate::optimize::peel_parens(Some(right)).unwrap() {
        Expr::IntLiteral { value, .. } if *value == (1i128 << (64 - shift)) - 1 => {
            Some((crate::optimize::peel_parens(Some(operand)).unwrap(), shift as u8))
        }
        _ => None,
    }
}

/// Whether `slot` is read exactly once in `body`, and that read is `slot << m`.
fn parameter_single_shift_use(block: &crate::syntax::Block, slot: i64, amount: i64) -> bool {
    fn expression(expr: &Expr, slot: i64, amount: i64, uses: &mut usize, shaped: &mut bool,
                  inside_shift: bool) {
        if *uses > 1 {
            return;
        }
        match expr {
            Expr::Name { slot: found, .. } => {
                if *found == slot {
                    *uses += 1;
                    *shaped |= inside_shift;
                }
            }
            Expr::Parens { inner, .. } => expression(inner, slot, amount, uses, shaped, inside_shift),
            Expr::Unary { operand, .. } => expression(operand, slot, amount, uses, shaped, false),
            Expr::Binary {op, children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                let fused_here = op == "<<" && expr_slot(left) == Some(slot)
                    && matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
                        Expr::IntLiteral { value, .. } if *value == amount as i128);
                expression(left, slot, amount, uses, shaped, fused_here);
                expression(right, slot, amount, uses, shaped, false);
            }
            Expr::Index { operand, index, .. } => {
                expression(operand, slot, amount, uses, shaped, false);
                expression(index, slot, amount, uses, shaped, false);
            }
            Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
                for argument in arguments {
                    expression(argument, slot, amount, uses, shaped, false);
                }
            }
            Expr::ArrayFill { value, .. } => expression(value, slot, amount, uses, shaped, false),
            _ => {}
        }
    }
    fn statements(block: &crate::syntax::Block, slot: i64, amount: i64,
                  uses: &mut usize, shaped: &mut bool) {
        for statement in &block.statements {
            match statement {
                Stmt::Let { value, .. } | Stmt::Assign { value, .. }
                | Stmt::Return { value, .. } | Stmt::ExprStmt { expression: value, .. } => {
                    expression(value, slot, amount, uses, shaped, false);
                }
                Stmt::If { condition, then_block, else_block, .. } => {
                    expression(condition, slot, amount, uses, shaped, false);
                    statements(then_block, slot, amount, uses, shaped);
                    if let Some(otherwise) = else_block {
                        statements(otherwise, slot, amount, uses, shaped);
                    }
                }
                Stmt::While { condition, body, .. } => {
                    expression(condition, slot, amount, uses, shaped, false);
                    statements(body, slot, amount, uses, shaped);
                }
                Stmt::Block(inner) => statements(inner, slot, amount, uses, shaped),
                _ => {}
            }
        }
    }
    let (mut uses, mut shaped) = (0, false);
    statements(block, slot, amount, &mut uses, &mut shaped);
    uses == 1 && shaped
}

fn expr_slot(expr: &Expr) -> Option<i64> {
    match crate::optimize::peel_parens(Some(expr)).unwrap() {
        Expr::Name { slot, .. } => Some(*slot),
        _ => None,
    }
}

fn expr_has_call(expr: &Expr) -> bool {
    match expr {
        Expr::Call { .. } => true,
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => expr_has_call(inner),
        Expr::Binary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            expr_has_call(left) || expr_has_call(right)
            }
            Expr::Index { operand: left, index: right, .. } => {
            expr_has_call(left) || expr_has_call(right)
            }
        Expr::ArrayLiteral { elements, .. } => elements.iter().any(expr_has_call),
        Expr::ArrayFill { value, .. } => expr_has_call(value),
        _ => false,
    }
}

/// True when lowering this expression writes rcx (a division, a variable shift or a call).
/// A value that leaves rcx alone can be evaluated after rotl's count is set there.
fn expression_uses_rcx(expression: &Expr) -> bool {
    match expression {
        // Every binary lowering may park its own left operand in rcx (the generic path,
        // division, variable shifts, relations), so only leaves are known to spare it
        // (ADR-223).
        Expr::Call { .. } | Expr::Binary { .. } => true,
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
            expression_uses_rcx(inner)
        }
        Expr::Index { operand, index, .. } => {
            expression_uses_rcx(operand) || expression_uses_rcx(index)
        }
        Expr::ArrayLiteral { elements, .. } => elements.iter().any(expression_uses_rcx),
        Expr::ArrayFill { value, .. } => expression_uses_rcx(value),
        _ => false,
    }
}

/// True when evaluating this expression can execute a `call` instruction.
/// Division and modulo count: their lowering may call a runtime helper.
fn expr_makes_calls(expression: &Expr) -> bool {
    match expression {
            Expr::Call { .. } => true,
        Expr::Binary {op, children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            op == "/" || op == "%" || expr_makes_calls(left) || expr_makes_calls(right)
        }
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => expr_makes_calls(inner),
        Expr::Index { operand, index, .. } => {
            expr_makes_calls(operand) || expr_makes_calls(index)
        }
        Expr::ArrayLiteral { elements, .. } => elements.iter().any(expr_makes_calls),
        Expr::ArrayFill { value, .. } => expr_makes_calls(value),
        _ => false,
    }
}

/// True when emitting this block can execute a `call` instruction.
fn block_makes_calls(block: &crate::syntax::Block) -> bool {
    block.statements.iter().any(|statement| match statement {
        crate::syntax::Stmt::Let { value, .. }
        | crate::syntax::Stmt::Assign { value, .. }
        | crate::syntax::Stmt::Return { value, .. } => expr_makes_calls(value),
        crate::syntax::Stmt::ExprStmt { expression, .. } => expr_makes_calls(expression),
        crate::syntax::Stmt::If { condition, then_block, else_block, .. } => {
            expr_makes_calls(condition)
                || block_makes_calls(then_block)
                || else_block.as_ref().is_some_and(|block| block_makes_calls(block))
        }
        crate::syntax::Stmt::While { condition, body, .. } => {
            expr_makes_calls(condition) || block_makes_calls(body)
        }
        crate::syntax::Stmt::Block(inner) => block_makes_calls(inner),
        _ => false,
    })
}

/// A hoist held in a caller-saved register survives only while the loop runs;
/// a call anywhere in the loop would clobber it.
fn loop_makes_calls(condition: &Expr, body: &crate::syntax::Block) -> bool {
    expr_makes_calls(condition) || block_makes_calls(body)
}

/// The register home of a slot, when the slot is kept in a register.
fn home_for<'a>(slot: i64, homes: &'a [(i64, &'a str)]) -> Option<&'a str> {
    homes.iter().find(|(found, _)| *found == slot).map(|(_, register)| *register)
}

/// Whether one expression is exactly the plain induction read `i`.
fn is_plain_i(expression: &Expr, i_slot: i64) -> bool {
    matches!(crate::optimize::peel_parens(Some(expression)).unwrap(),
        Expr::Name { slot, .. } if *slot == i_slot)
}

/// Whether one expression is exactly the stepped read `i + 1`.
fn is_stepped_i(expression: &Expr, i_slot: i64) -> bool {
    let crate::syntax::ExprPair { left, right } = match
        crate::optimize::peel_parens(Some(expression)).unwrap()
    {
        Expr::Binary { op, children, .. } if op.as_str() == "+" => &**children,
        _ => return false,
    };
    is_plain_i(left, i_slot)
        && matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
            Expr::IntLiteral { value: 1, .. })
}

/// One operand of a packed pair, as the `i` and `i+1` lanes read it.
#[derive(Debug, Clone, PartialEq)]
enum PackedOperand {
    /// Element reads of one array at i and i+1: its base slot, element
    /// count, and whether the slot holds a caller array's pointer.
    Elements { slot: i64, size: usize, reference: bool },
    /// One scalar in both lanes.
    Scalar { slot: i64 },
    /// One literal in both lanes.
    Literal { value: f64 },
}

/// The matched shape of two adjacent f64 element stores: the packed opcode
/// and both operands' lane plans.
#[derive(Debug, Clone, PartialEq)]
struct PackedPairPlan {
    opcode: u8,
    left: PackedOperand,
    right: PackedOperand,
}

/// Builtins that neither write output, consume input, stop the program nor trap.
fn is_pure_builtin(name: &str) -> bool {
    matches!(name,
        "argc" | "arg_byte" | "str_len" | "str_byte" | "popcount" | "clz" | "ctz"
        | "bswap" | "rotl" | "mulhi" | "abs" | "sign" | "min" | "max" | "clamp"
        | "pow" | "gcd" | "lcm" | "isqrt" | "rotr" | "str_eq" | "str_cmp"
        | "saturating_add" | "saturating_sub" | "saturating_mul" | "saturating_abs"
        | "abs_diff" | "saturating_div" | "str_chr" | "str_str")
}

/// The syntactic upper bound of an expression's value when the expression is
/// provably non-negative, or `None` when no proof exists. Only two shapes
/// carry the proof, and both leave the upper register halves clean in the
/// emitted code, so the bound is also a register-level zero-extension fact:
///
/// - a non-negative integer literal: the value is the literal itself;
/// - `e & mask` with a non-negative literal mask on either side: every result
///   bit outside the mask is cleared, so the value lies in `[0, mask]`;
/// - `a + b` where both sides carry bounds whose sum stays within `i64::MAX`:
///   no wrap can occur, so the sum of the bounds holds.
///
/// Shifts and names prove nothing: `>>` on Cairn's i64 is arithmetic and
/// keeps the sign, and a variable's range is unknown at a call site.
fn proven_nonnegative_bound(expr: &Expr) -> Option<u128> {
    match expr.unwrap_parens() {
        Expr::IntLiteral { value, .. } if *value >= 0 => Some(*value as u128),
        Expr::Binary { op, children, .. } => match op.as_str() {
            "&" => {
                for side in [&children.left, &children.right] {
                    if let Expr::IntLiteral { value, .. } = side.unwrap_parens() {
                        if *value >= 0 && *value <= i64::MAX as i128 {
                            return Some(*value as u128);
                        }
                    }
                }
                None
            }
            "+" => {
                let left = proven_nonnegative_bound(children.left.unwrap_parens())?;
                let right = proven_nonnegative_bound(children.right.unwrap_parens())?;
                let sum = left.checked_add(right)?;
                if sum <= i64::MAX as u128 {
                    Some(sum)
                } else {
                    None
                }
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether evaluating an expression can be observed: it calls a builtin or function that
/// prints, reads or exits, or it divides and so may trap. Calls to `pure` functions are
/// unobservable, so their relative order is free.
fn argument_observable(expression: &Expr, pure: &FastMap<Cow<'static, str>, ()>) -> bool {
    match expression {
            Expr::Call { name, arguments, .. } => {
            !(is_pure_builtin(name) || pure.contains_key(name))
                || arguments.iter().any(|argument| argument_observable(argument, pure))
        }
        Expr::Binary {op, children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            matches!(op.as_str(), "/" | "%")
                || argument_observable(left, pure) || argument_observable(right, pure)
        }
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
            argument_observable(inner, pure)
        }
        Expr::Index { operand, index, .. } => {
            argument_observable(operand, pure) || argument_observable(index, pure)
        }
        Expr::ArrayLiteral { elements, .. } => {
            elements.iter().any(|element| argument_observable(element, pure))
        }
        Expr::ArrayFill { value, .. } => argument_observable(value, pure),
        _ => false,
    }
}

fn block_observable(block: &crate::syntax::Block, pure: &FastMap<Cow<'static, str>, ()>) -> bool {
    block.statements.iter().any(|statement| match statement {
        Stmt::Let { value, .. } | Stmt::Return { value, .. }
        | Stmt::ExprStmt { expression: value, .. } => argument_observable(value, pure),
        Stmt::Assign { value, index, .. } => {
            argument_observable(value, pure)
                || index.as_ref().is_some_and(|index| argument_observable(index, pure))
        }
        Stmt::If { condition, then_block, else_block, .. } => {
            argument_observable(condition, pure) || block_observable(then_block, pure)
                || else_block.as_ref().is_some_and(|other| block_observable(other, pure))
        }
        Stmt::While { condition, body, .. } => {
            argument_observable(condition, pure) || block_observable(body, pure)
        }
        Stmt::For { start, end, body, .. } => {
            argument_observable(start, pure) || argument_observable(end, pure)
                || block_observable(body, pure)
        }
        Stmt::Block(inner) => block_observable(inner, pure),
        _ => false,
    })
}

/// Whether an expression directly observes (an impure builtin, an unknown
/// callee or a division) and which declared functions it calls.
fn direct_observable_expr(expression: &Expr,
                          index: &FastMap<&str, usize>,
                          edges: &mut Vec<(usize, usize)>,
                          caller: usize) -> bool {
    match expression {
        Expr::Call { name, arguments, .. } => {
            let spelling: &str = name.as_ref();
            let observable = if is_pure_builtin(spelling) {
                false
            } else if let Some(&target) = index.get(spelling) {
                edges.push((target, caller));
                false
            } else {
                true
            };
            observable || arguments.iter().any(|argument| {
                direct_observable_expr(argument, index, edges, caller)
            })
        }
        Expr::Binary { op, children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            matches!(op.as_str(), "/" | "%")
                || direct_observable_expr(left, index, edges, caller)
                || direct_observable_expr(right, index, edges, caller)
        }
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
            direct_observable_expr(inner, index, edges, caller)
        }
        Expr::Index { operand, index: access, .. } => {
            direct_observable_expr(operand, index, edges, caller)
                || direct_observable_expr(access, index, edges, caller)
        }
        Expr::ArrayLiteral { elements, .. } => elements.iter()
            .any(|element| direct_observable_expr(element, index, edges, caller)),
        Expr::ArrayFill { value, .. } => direct_observable_expr(value, index, edges, caller),
        _ => false,
    }
}

fn direct_observable_block(block: &crate::syntax::Block,
                           index: &FastMap<&str, usize>,
                           edges: &mut Vec<(usize, usize)>,
                           caller: usize) -> bool {
    block.statements.iter().any(|statement| match statement {
        Stmt::Let { value, .. } | Stmt::Return { value, .. }
        | Stmt::ExprStmt { expression: value, .. } => {
            direct_observable_expr(value, index, edges, caller)
        }
        Stmt::Assign { value, index: access, .. } => {
            direct_observable_expr(value, index, edges, caller)
                || access.as_ref().is_some_and(|access| {
                    direct_observable_expr(access, index, edges, caller)
                })
        }
        Stmt::If { condition, then_block, else_block, .. } => {
            direct_observable_expr(condition, index, edges, caller)
                || direct_observable_block(then_block, index, edges, caller)
                || else_block.as_ref().is_some_and(|other| {
                    direct_observable_block(other, index, edges, caller)
                })
        }
        Stmt::While { condition, body, .. } => {
            direct_observable_expr(condition, index, edges, caller)
                || direct_observable_block(body, index, edges, caller)
        }
        Stmt::For { start, end, body, .. } => {
            direct_observable_expr(start, index, edges, caller)
                || direct_observable_expr(end, index, edges, caller)
                || direct_observable_block(body, index, edges, caller)
        }
        Stmt::Block(inner) => direct_observable_block(inner, index, edges, caller),
        _ => false,
    })
}

/// The greatest set of functions whose bodies are unobservable given each other:
/// collect each function's direct observations and callees in one walk, then
/// propagate impurity to callers until nothing changes.
fn pure_functions(functions: &[crate::syntax::Function]) -> FastMap<Cow<'static, str>, ()> {
    let mut index: FastMap<&str, usize> =
        FastMap::with_capacity_and_hasher(functions.len(), Default::default());
    for function in functions {
        let name = function.name.as_ref();
        if !index.contains_key(name) {
            let slot = index.len();
            index.insert(name, slot);
        }
    }
    let count = index.len();
    let mut direct = vec![false; count];
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for function in functions {
        let slot = index[function.name.as_ref()];
        if direct_observable_block(&function.body, &index, &mut edges, slot) {
            direct[slot] = true;
        }
    }
    let mut offsets = vec![0usize; count + 1];
    for &(target, _) in &edges {
        offsets[target + 1] += 1;
    }
    for slot in 0..count {
        offsets[slot + 1] += offsets[slot];
    }
    let mut cursor = offsets.clone();
    let mut callers = vec![0usize; edges.len()];
    for &(target, caller) in &edges {
        callers[cursor[target]] = caller;
        cursor[target] += 1;
    }
    let mut pending: Vec<usize> = Vec::new();
    let mut impure = direct;
    for (slot, &flag) in impure.iter().enumerate() {
        if flag {
            pending.push(slot);
        }
    }
    while let Some(slot) = pending.pop() {
        for &caller in &callers[offsets[slot]..offsets[slot + 1]] {
            if !impure[caller] {
                impure[caller] = true;
                pending.push(caller);
            }
        }
    }
    functions.iter()
        .filter(|function| !impure[index[function.name.as_ref()]])
        .map(|function| (function.name.clone(), ()))
        .collect()
}

/// True unless the operand is a literal outside the sign-extended imm32 range.
fn compare_literal_fits(operand: &Expr) -> bool {
    match crate::optimize::peel_parens(Some(operand)).unwrap() {
        Expr::IntLiteral { value, .. } => (-0x8000_0000..=0x7FFF_FFFF).contains(value),
        _ => true,
    }
}

/// The jcc code for a relation, inverted when the branch is taken on false.
fn condition_code(base: &'static str, when_true: bool) -> &'static str {
    if when_true {
        return base;
    }
    match base {
        "e" => "ne", "ne" => "e", "l" => "ge", "ge" => "l", "le" => "g", "g" => "le",
        other => other,
    }
}

/// `a[i] = v` with both `i` and `v` in register homes: one indexed `mov` store.
fn register_store<'a>(index: &Expr, value: &Expr, homes: &'a [(i64, &'a str)])
    -> Option<(&'a str, &'a str)> {
    let (Expr::Name { slot: index_slot, .. }, Expr::Name { slot: value_slot, .. }) =
        (index, value) else { return None };
    Some((home_for(*index_slot, homes)?, home_for(*value_slot, homes)?))
}

/// `a[i] = k` with `i` in a register home and `k` a sign-extended 32-bit immediate.
fn immediate_store<'a>(index: &Expr, value: &Expr, homes: &'a [(i64, &'a str)])
    -> Option<(&'a str, i64)> {
    let (Expr::Name { slot: index_slot, .. }, Expr::IntLiteral { value: number, .. }) =
        (index, value) else { return None };
    if *number < -0x8000_0000 || *number > 0x7FFF_FFFF {
        return None;
    }
    Some((home_for(*index_slot, homes)?, *number as i64))
}

/// The constant shift a self-call's argument adds to the inlined parameter.
fn delta_argument(expression: &Expr, slot: i64) -> Option<i64> {
    match crate::optimize::peel_parens(Some(expression)).unwrap() {
        Expr::Name { slot: found, .. } if *found == slot => Some(0),
        Expr::Binary { op, children, .. }
            if { let crate::syntax::ExprPair { left, right } = &**children; op == "+" || op == "-" } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            let left = crate::optimize::peel_parens(Some(left)).unwrap();
            let right = crate::optimize::peel_parens(Some(right)).unwrap();
            if let (Expr::Name { slot: found, .. }, Expr::IntLiteral { value, .. }) = (left, right) {
                if *found == slot {
                    return Some(if op == "+" { *value as i64 } else { -(*value as i64) });
                }
            }
            None
        }
        _ => None,
    }
}

fn has_delta_self_call(block: &crate::syntax::Block, name: &str, slot: i64) -> bool {
    fn in_expr(expression: &Expr, name: &str, slot: i64) -> bool {
        if let Expr::Call { name: found, arguments, .. } = expression {
            if found == name && arguments.len() == 1 && delta_argument(&arguments[0], slot).is_some() {
                return true;
            }
            return arguments.iter().any(|argument| in_expr(argument, name, slot));
        }
        match expression {
            Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => in_expr(inner, name, slot),
            Expr::Binary { children, .. } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                in_expr(left, name, slot) || in_expr(right, name, slot)
            }
            Expr::Index { operand: left, index: right, .. } => {
                in_expr(left, name, slot) || in_expr(right, name, slot)
            }
            Expr::ArrayLiteral { elements, .. } => elements.iter().any(|element| in_expr(element, name, slot)),
            Expr::ArrayFill { value, .. } => in_expr(value, name, slot),
            _ => false,
        }
    }
    block.statements.iter().any(|statement| match statement {
        Stmt::Let { value, .. } | Stmt::Assign { value, .. } | Stmt::Return { value, .. } => {
            in_expr(value, name, slot)
        }
        Stmt::ExprStmt { expression, .. } => in_expr(expression, name, slot),
        Stmt::If { condition, then_block, else_block, .. } => {
            in_expr(condition, name, slot)
                || has_delta_self_call(then_block, name, slot)
                || else_block.as_ref().map_or(false, |block| has_delta_self_call(block, name, slot))
        }
        Stmt::While { condition, body, .. } => {
            in_expr(condition, name, slot) || has_delta_self_call(body, name, slot)
        }
        Stmt::Block(inner) => has_delta_self_call(inner, name, slot),
        _ => false,
    })
}

/// A 256-bit first-byte filter for skipping hash lookups that cannot hit.
#[derive(Default)]
struct FirstByteFilter([u64; 4]);

impl FirstByteFilter {
    fn insert(&mut self, name: &str) {
        if let Some(&byte) = name.as_bytes().first() {
            self.0[(byte >> 6) as usize] |= 1u64 << (byte & 63);
        }
    }

    fn allows(&self, name: &str) -> bool {
        name.as_bytes().first().is_some_and(|&byte| {
            self.0[(byte >> 6) as usize] & (1u64 << (byte & 63)) != 0
        })
    }
}

/// One lowering pass over a checked program.
pub struct CodeGenerator<'a> {
    size_only: bool,
    /// The target the runtime and the entry stub are emitted for.
    pub target: crate::target::Target,
    pub assembler: Assembler,
    pub rodata: ReadOnlyData,
    pub writable: WritableData,
    str_labels: FastMap<String, std::rc::Rc<str>>,
    counter: usize,
    depth: i64,
    epilogue: std::rc::Rc<str>,
    delta_slot: i64,
    delta_value: i64,
    inline_depth: usize,
    current_name: Cow<'static, str>,
    current_body: std::rc::Rc<crate::syntax::Block>,
    empty_body: std::rc::Rc<crate::syntax::Block>,
    arrays: Vec<(i64, usize)>,
    /// The current function's `[N]i64` parameters: (slot holding the caller
    /// array's element-0 address, element count). Element access through one
    /// of these slots loads and stores through the pointer instead of the
    /// frame, and every rbp-relative array fast path must check it first.
    ref_arrays: Vec<(i64, usize)>,
    /// Element width of every array slot in the function: 1 = u8, 2 = u32, 0 = 8-byte.
    array_widths: SmallMap<i64, u8>,
    /// Base slots of the current function's `[N]f64` arrays, local or
    /// parameter: element access moves scalar doubles through xmm.
    float_arrays: SlotSet,
    /// Per-loop invariant big-literal hoists, keyed by the While statement address.
    hoist_plans: SmallMap<usize, Vec<(i128, String)>>,
    /// Active value -> spare home map while a hoisted loop body lowers.
    hoist_imm: SmallMap<i128, String>,
    /// Spare homes saved by the frameless prologue for hoisted constants.
    hoist_homes: Vec<&'static str>,
    /// Index slot -> string pointer slot for `str_byte` calls inside a str_len guard.
    string_bounds: SmallMap<i64, i64>,
    /// Spare homes promoted to hold the stdin buffer base, cursor and count word.
    stdin_base: Option<&'static str>,
    stdin_cursor: Option<&'static str>,
    stdin_count: Option<&'static str>,
    /// Jump targets of the innermost loop, for break and continue.
    break_targets: Vec<std::rc::Rc<str>>,
    continue_targets: Vec<std::rc::Rc<str>>,
    /// All functions in the program, for code-generation-time foreign inlining.
    functions: &'a [crate::syntax::Function],
    /// Name -> index into `functions`, so a call does not scan the program.
    function_index: FastMap<&'a str, usize>,
    /// Interned `fn.<name>` label per function, reused by every call site.
    function_labels: Vec<std::rc::Rc<str>>,
    /// Frame slots of every declared struct, by name (ADR-392).
    struct_slots: FastMap<String, usize>,
    struct_first: FirstByteFilter,
    /// Whole-value slots of every declared enum, by name (ADR-393).
    enum_slots: FastMap<String, usize>,
    enum_first: FirstByteFilter,
    /// The program declares the library's own `Token` shape (seven variants in
    /// the library's order). The native `token_at` lowering (ADR-625) needs it:
    /// a user enum that happens to be named `Token` must keep its own body.
    library_token_enum: bool,
    /// Constant tables in `.rodata`: name -> (element count, byte width) (ADR-397).
    const_tables: FastMap<String, (usize, u8)>,
    const_first: FirstByteFilter,
    /// Imported functions declared with `extern fn` (ADR-403).
    externs: FastMap<String, ()>,
    extern_first: FirstByteFilter,
    /// The DLL each extern imports from, by its (possibly qualified) name.
    extern_dlls: FastMap<String, String>,
    /// Extra Win32 imports requested lazily by OS/FS builtins (ADR-680, ADR-682).
    builtin_imports: Vec<(&'static str, &'static str)>,
    /// Functions whose calls print, read, exit and trap nowhere (see `pure_functions`).
    pure_functions: FastMap<Cow<'static, str>, ()>,
    /// Slots provably non-negative by literal seeding and non-negative increments.
    nonnegative_slots: SlotSet,
    /// The second parameter of a pair-mode function, rebound across inline copies.
    value_slot: i64,
    /// Nesting depth of pair chain loops, for parking the counter register.
    chain_loop_depth: usize,
    /// Number of temporary registers currently held across a right operand.
    temporaries: usize,
    /// Slots whose sole use in an inline copy is a forwarded shift: (source home, count).
    shift_through: SmallMap<i64, (String, u32)>,
    /// Destination home a foreign-inline copy may write its result into directly.
    copy_home: Option<String>,
    /// Whether the last foreign-inline copy honored `copy_home`.
    copy_home_used: bool,
    /// Whether the one-slot operand stash currently holds a parked value.
    stash_busy: bool,
    /// When set, (array slot, index slot): rax already holds that element on
    /// entry to a while body. Both entry paths — the guard's fall-through and
    /// the latch's back-edge — end with the condition's element load in rax
    /// when the condition ends with an element-vs-name compare; every
    /// short-circuit path that skips the load exits the loop instead. The
    /// body's first statement may reuse it; the first statement emission
    /// clears it.
    rax_carries: Option<(i64, i64)>,
    /// Destination home for a tail return inside the current inline copy.
    copy_return: Option<String>,
    /// Whether the current frame reserved a pad slot usable as a call left-hold.
    pad_slot_active: bool,
    /// Caller-saved extra homes that must be preserved across machine calls.
    extra_homes: Vec<&'static str>,
    /// The current function's f64 slots; their loads and stores ride xmm0
    /// and they never take a general-purpose home.
    float_slots: SlotSet,
    /// The float slots that hold an xmm home (slot -> xmm4+ register). A
    /// callee-preserved home removes the frame round trip from every float
    /// load and store; a function that makes calls saves its homes in the
    /// frame's save area, a leaf needs no save.
    float_homes: Vec<(i64, &'static str)>,
    /// Whether the current function returns an f64 (in xmm0).
    current_return_float: bool,
    /// Whether the current function returns a slice: data in rax, length in rdx.
    current_return_slice: bool,
    /// The current function's aggregate return width in words, or 0 (ADR-395).
    current_return_aggregate: i64,
    /// f64 literal bits -> the `.rodata` label that materializes them.
    float_labels: FastMap<u64, std::rc::Rc<str>>,
    /// Per-loop float hoist plans (statement pointer -> bits + xmm hoist register).
    float_hoist_plans: SmallMap<usize, Vec<(u64, String)>>,
    /// The active loop nest's hoisted float constants: bits -> hoist register.
    float_hoist_imm: SmallMap<u64, String>,
}

/// Whole-function facts collected in one traversal, replacing seven separate walks.
struct FunctionFacts {
    arrays: Vec<(i64, usize)>,
    nonnegative_slots: SlotSet,
    body_assigns: bool,
    may_hold: bool,
    makes_calls: bool,
    reads_stdin: bool,
    all_calls_builtin: bool,
    float_slots: SlotSet,
    float_arrays: SlotSet,
    array_widths: SmallMap<i64, u8>,
    string_bounds: SmallMap<i64, i64>,
    ranks: Vec<u32>,
    has_while: bool,
}

fn analyze_function(function: &crate::syntax::Function) -> FunctionFacts {
    fn nonneg(value: &Expr, slot: i64, found: &mut SlotSet) {
        match crate::optimize::peel_parens(Some(value)).unwrap() {
            Expr::IntLiteral { value, .. } if *value >= 0 => { found.insert(slot); }
            Expr::Binary { op, children, .. }
                if { let crate::syntax::ExprPair { left, right } = &**children; op == "+" && expr_slot(left) == Some(slot)  }
            => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                if matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
                    Expr::IntLiteral { value, .. } if *value >= 0) {
                    found.insert(slot);
                } else {
                    found.remove(&slot);
                }
            }
            _ => { found.remove(&slot); }
        }
    }

    fn str_len(value: &Expr, slot: i64, found: &mut SmallMap<i64, i64>) {
        if let Expr::Call { name, arguments, .. } = value {
            if name == "str_len" {
                if let Some(pointer) = arguments.first().and_then(expr_slot) {
                    found.insert(slot, pointer);
                }
            }
        }
    }

    fn touch(slot: i64, depth: usize, ranks: &mut [u32]) {
        if slot >= 0 {
            if let Some(rank) = ranks.get_mut(slot as usize) {
                let depth = depth as u32;
                if depth > *rank {
                    *rank = depth;
                }
            }
        }
    }

    // may_hold_enabled mirrors expression_may_hold, which does not descend into
    // Index or ArrayLiteral; the other facts do descend into both. The answer
    // is whether the expression contains a call, what `expr_has_call` checks.
    fn expression(expr: &Expr, facts: &mut FunctionFacts, may_hold_enabled: bool,
                  depth: usize) -> bool {
        match expr {
            Expr::Call { name, arguments, .. } => {
                if name == "read_char" {
                    facts.reads_stdin = true;
                } else if crate::sema::builtin_arity(name).is_none() {
                    facts.all_calls_builtin = false;
                }
                facts.makes_calls = true;
                for argument in arguments {
                    expression(argument, facts, may_hold_enabled, depth);
                }
                true
            }
            Expr::Name { slot, .. } => {
                touch(*slot, depth, &mut facts.ranks);
                false
            }
            Expr::Binary {op, children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                if op == "/" || op == "%" { facts.makes_calls = true; }
                let left_call = expression(left, facts, may_hold_enabled, depth);
                let right_call = expression(right, facts, may_hold_enabled, depth);
                if may_hold_enabled && op != "&&" && op != "||" && right_call {
                    facts.may_hold = true;
                }
                left_call || right_call
            }
            Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
                expression(inner, facts, may_hold_enabled, depth)
            }
            Expr::Index { operand, index, .. } => {
                let left_call = expression(operand, facts, false, depth);
                let right_call = expression(index, facts, false, depth);
                left_call || right_call
            }
            Expr::ArrayLiteral { elements, .. } => {
                let mut any = false;
                for element in elements {
                    any |= expression(element, facts, false, depth);
                }
                any
            }
            Expr::ArrayFill { value, .. } => expression(value, facts, false, depth),
            _ => false,
        }
    }

    fn block(body: &crate::syntax::Block, facts: &mut FunctionFacts,
             str_lens: &mut SmallMap<i64, i64>, bounds: &mut Vec<(i64, i64)>,
             depth: usize) {
        for statement in &body.statements {
            match statement {
                Stmt::Let { slot, value, array_size, type_name, .. } => {
                    if let Some(size) = array_size {
                        facts.arrays.push((*slot, *size));
                        facts.array_widths.insert(*slot, compact_width(type_name));
                        if type_name == "f64" { facts.float_arrays.insert(*slot); }
                    } else if type_name == "f64" {
                        facts.float_slots.insert(*slot);
                    }
                    nonneg(value, *slot, &mut facts.nonnegative_slots);
                    str_len(value, *slot, str_lens);
                    facts.body_assigns = true;
                    expression(value, facts, true, depth);
                    touch(*slot, depth, &mut facts.ranks);
                }
                Stmt::Assign { slot, value, .. } => {
                    nonneg(value, *slot, &mut facts.nonnegative_slots);
                    str_len(value, *slot, str_lens);
                    facts.body_assigns = true;
                    expression(value, facts, true, depth);
                    touch(*slot, depth, &mut facts.ranks);
                }
                Stmt::Return { value, .. } | Stmt::ExprStmt { expression: value, .. } => {
                    expression(value, facts, true, depth);
                }
                Stmt::If { condition, then_block, else_block, .. } => {
                    expression(condition, facts, true, depth);
                    block(then_block, facts, str_lens, bounds, depth);
                    if let Some(otherwise) = else_block {
                        block(otherwise, facts, str_lens, bounds, depth);
                    }
                }
                Stmt::While { condition, body, .. } => {
                    facts.has_while = true;
                    expression(condition, facts, true, depth + 1);
                    if let Expr::Binary { op, children, .. } =
                        crate::optimize::peel_parens(Some(condition)).unwrap()
                    {
                        let crate::syntax::ExprPair { left: left, right: right } = &**children;
                        let pair = match op.as_str() {
                            "<" => Some((expr_slot(left), expr_slot(right))),
                            ">" => Some((expr_slot(right), expr_slot(left))),
                            _ => None,
                        };
                        if let Some((Some(index), Some(length))) = pair {
                            bounds.push((index, length));
                        }
                    }
                    block(body, facts, str_lens, bounds, depth + 1);
                }
                Stmt::For { body, .. } => {
                    collect_float_slots_block(body, &mut facts.float_slots);
                    collect_array_widths(body, &mut facts.array_widths);
                }
                Stmt::Block(inner) => block(inner, facts, str_lens, bounds, depth),
                _ => {}
            }
        }
    }

    let mut facts = FunctionFacts {
        arrays: Vec::new(),
        nonnegative_slots: SlotSet::default(),
        body_assigns: false,
        may_hold: false,
        makes_calls: false,
        reads_stdin: false,
        all_calls_builtin: true,
        float_slots: function.parameters.iter()
            .filter(|p| p.type_name == "f64" && p.array_size.is_none())
            .map(|p| p.slot)
            .collect(),
        float_arrays: function.parameters.iter()
            .filter(|p| p.type_name == "f64" && p.array_size.is_some())
            .map(|p| p.slot)
            .collect(),
        array_widths: function.parameters.iter()
            .filter(|p| p.array_size.is_some())
            .map(|p| (p.slot, compact_width(&p.type_name)))
            .collect(),
        string_bounds: SmallMap::new(),
        ranks: vec![0; function.slots],
        has_while: false,
    };
    let mut str_lens = SmallMap::new();
    let mut bounds: Vec<(i64, i64)> = Vec::new();
    block(&function.body, &mut facts, &mut str_lens, &mut bounds, 0);
    for (index, length) in bounds {
        if let Some(pointer) = str_lens.get(&length) {
            facts.string_bounds.insert(index, *pointer);
        }
    }
    facts
}

const SHA256_IV: [u32; 8] = [
    0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
    0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
];

const SHA224_IV: [u32; 8] = [
    0xc105_9ed8, 0x367c_d507, 0x3070_dd17, 0xf70e_5939,
    0xffc0_0b31, 0x6858_1511, 0x64f9_8fa7, 0xbefa_4fa4,
];

const SHA256_K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5,
    0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
    0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3,
    0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
    0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc,
    0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
    0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
    0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
    0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13,
    0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
    0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3,
    0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
    0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5,
    0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208,
    0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
];

const SHA1_IV: [u32; 5] = [
    0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0,
];

fn sha1_k(t: usize) -> u32 {
    match t {
        0..=19 => 0x5a82_7999,
        20..=39 => 0x6ed9_eba1,
        40..=59 => 0x8f1b_bcdc,
        _ => 0xca62_c1d6,
    }
}

const SHA512_IV: [u64; 8] = [
    0x6a09_e667_f3bc_c908, 0xbb67_ae85_84ca_a73b, 0x3c6e_f372_fe94_f82b, 0xa54f_f53a_5f1d_36f1,
    0x510e_527f_ade6_82d1, 0x9b05_688c_2b3e_6c1f, 0x1f83_d9ab_fb41_bd6b, 0x5be0_cd19_137e_2179,
];

const SHA384_IV: [u64; 8] = [
    0xcbbb_9d5d_c105_9ed8, 0x629a_292a_367c_d507, 0x9159_015a_3070_dd17, 0x152f_ecd8_f70e_5939,
    0x6733_2667_ffc0_0b31, 0x8eb4_4a87_6858_1511, 0xdb0c_2e0d_64f9_8fa7, 0x47b5_481d_befa_4fa4,
];

const SHA512_256_IV: [u64; 8] = [
    0x2231_2194_fc2b_f72c, 0x9f55_5fa3_c84c_64c2, 0x2393_b86b_6f53_b151, 0x9638_7719_5940_eabd,
    0x9628_3ee2_a88e_ffe3, 0xbe5e_1e25_5386_3992, 0x2b01_99fc_2c85_b8aa, 0x0eb7_2ddc_81c5_2ca2,
];

/// SHA-512 family member selected by the 64-bit hash core (ADR-710, ADR-713).
#[derive(Clone, Copy)]
enum Sha512Variant {
    Sha512,
    Sha384,
    Sha512_256,
}

const SHA512_K: [u64; 80] = [
    0x428a_2f98_d728_ae22, 0x7137_4491_23ef_65cd, 0xb5c0_fbcf_ec4d_3b2f, 0xe9b5_dba5_8189_dbbc,
    0x3956_c25b_f348_b538, 0x59f1_11f1_b605_d019, 0x923f_82a4_af19_4f9b, 0xab1c_5ed5_da6d_8118,
    0xd807_aa98_a303_0242, 0x1283_5b01_4570_6fbe, 0x2431_85be_4ee4_b28c, 0x550c_7dc3_d5ff_b4e2,
    0x72be_5d74_f27b_896f, 0x80de_b1fe_3b16_96b1, 0x9bdc_06a7_25c7_1235, 0xc19b_f174_cf69_2694,
    0xe49b_69c1_9ef1_4ad2, 0xefbe_4786_384f_25e3, 0x0fc1_9dc6_8b8c_d5b5, 0x240c_a1cc_77ac_9c65,
    0x2de9_2c6f_592b_0275, 0x4a74_84aa_6ea6_e483, 0x5cb0_a9dc_bd41_fbd4, 0x76f9_88da_8311_53b5,
    0x983e_5152_ee66_dfab, 0xa831_c66d_2db4_3210, 0xb003_27c8_98fb_213f, 0xbf59_7fc7_beef_0ee4,
    0xc6e0_0bf3_3da8_8fc2, 0xd5a7_9147_930a_a725, 0x06ca_6351_e003_826f, 0x1429_2967_0a0e_6e70,
    0x27b7_0a85_46d2_2ffc, 0x2e1b_2138_5c26_c926, 0x4d2c_6dfc_5ac4_2aed, 0x5338_0d13_9d95_b3df,
    0x650a_7354_8baf_63de, 0x766a_0abb_3c77_b2a8, 0x81c2_c92e_47ed_aee6, 0x9272_2c85_1482_353b,
    0xa2bf_e8a1_4cf1_0364, 0xa81a_664b_bc42_3001, 0xc24b_8b70_d0f8_9791, 0xc76c_51a3_0654_be30,
    0xd192_e819_d6ef_5218, 0xd699_0624_5565_a910, 0xf40e_3585_5771_202a, 0x106a_a070_32bb_d1b8,
    0x19a4_c116_b8d2_d0c8, 0x1e37_6c08_5141_ab53, 0x2748_774c_df8e_eb99, 0x34b0_bcb5_e19b_48a8,
    0x391c_0cb3_c5c9_5a63, 0x4ed8_aa4a_e341_8acb, 0x5b9c_ca4f_7763_e373, 0x682e_6ff3_d6b2_b8a3,
    0x748f_82ee_5def_b2fc, 0x78a5_636f_4317_2f60, 0x84c8_7814_a1f0_ab72, 0x8cc7_0208_1a64_39ec,
    0x90be_fffa_2363_1e28, 0xa450_6ceb_de82_bde9, 0xbef9_a3f7_b2c6_7915, 0xc671_78f2_e372_532b,
    0xca27_3ece_ea26_619c, 0xd186_b8c7_21c0_c207, 0xeada_7dd6_cde0_eb1e, 0xf57d_4f7f_ee6e_d178,
    0x06f0_67aa_7217_6fba, 0x0a63_7dc5_a2c8_98a6, 0x113f_9804_bef9_0dae, 0x1b71_0b35_131c_471b,
    0x28db_77f5_2304_7d84, 0x32ca_ab7b_40c7_2493, 0x3c9e_be0a_15c9_bebc, 0x431d_67c4_9c10_0d4c,
    0x4cc5_d4be_cb3e_42b6, 0x597f_299c_fc65_7e2a, 0x5fcb_6fab_3ad6_faec, 0x6c44_198c_4a47_5817,
];

/// Digest choice shared by the HMAC emitters: each selects a block size and
/// digest length for the inner/outer hash (ADR-710).
#[derive(Clone, Copy)]
enum HmacDigest {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl<'a> CodeGenerator<'a> {
    /// Select the target before generating.
    pub fn for_target(mut self, target: crate::target::Target) -> Self {
        self.target = target;
        self
    }

    pub fn new() -> Self {
        let empty_body = std::rc::Rc::new(crate::syntax::Block {
            span: crate::diagnostics::Span::point(0, 1, 1),
            statements: Vec::new(),
        });
        Self {
            size_only: false,
            target: crate::target::Target::Windows,
            assembler: Assembler::new(),
            rodata: ReadOnlyData::default(),
            writable: WritableData::default(),
            str_labels: FastMap::default(),
            counter: 0,
            depth: 0,
            epilogue: std::rc::Rc::from(""),
            delta_slot: -1,
            delta_value: 0,
            inline_depth: 0,
            current_name: Cow::Borrowed(""),
            current_body: std::rc::Rc::clone(&empty_body),
            empty_body,
            arrays: Vec::new(),
            ref_arrays: Vec::new(),
            array_widths: SmallMap::new(),
            float_arrays: SlotSet::default(),
            hoist_plans: SmallMap::new(),
            hoist_imm: SmallMap::new(),
            hoist_homes: Vec::new(),
            string_bounds: SmallMap::new(),
            stdin_base: None,
            stdin_cursor: None,
            stdin_count: None,
            break_targets: Vec::new(),
            continue_targets: Vec::new(),
            functions: &[],
            function_index: FastMap::default(),
            function_labels: Vec::new(),
            struct_slots: FastMap::default(),
            struct_first: FirstByteFilter::default(),
            enum_slots: FastMap::default(),
            enum_first: FirstByteFilter::default(),
            library_token_enum: false,
            const_tables: FastMap::default(),
            const_first: FirstByteFilter::default(),
            externs: FastMap::default(),
            extern_first: FirstByteFilter::default(),
            extern_dlls: FastMap::default(),
            builtin_imports: Vec::new(),
            pure_functions: FastMap::default(),
            nonnegative_slots: SlotSet::default(),
            value_slot: -1,
            chain_loop_depth: 0,
            temporaries: 0,
            shift_through: SmallMap::new(),
            copy_home: None,
            copy_home_used: false,
            stash_busy: false,
            rax_carries: None,
            copy_return: None,
            pad_slot_active: false,
            extra_homes: Vec::new(),
            float_slots: SlotSet::default(),
            float_homes: Vec::new(),
            current_return_float: false,
            current_return_slice: false,
            current_return_aggregate: 0,
            float_labels: FastMap::default(),
            float_hoist_plans: SmallMap::new(),
            float_hoist_imm: SmallMap::new(),
        }
    }

    fn fresh(&mut self, stem: &str) -> std::rc::Rc<str> {
        self.counter += 1;
        self.assembler.intern_generated(stem, self.counter)
    }

    fn loops_within(block: &crate::syntax::Block, found: &mut Vec<*const Stmt>) {
        for statement in &block.statements {
            match statement {
                Stmt::While { body, .. } => {
                    found.push(statement as *const Stmt);
                    Self::loops_within(body, found);
                }
                Stmt::If { then_block, else_block, .. } => {
                    Self::loops_within(then_block, found);
                    if let Some(otherwise) = else_block {
                        Self::loops_within(otherwise, found);
                    }
                }
                _ => {}
            }
        }
    }

    fn count_add_raw(counts: &mut Vec<(i128, usize)>, value: i128) {
        if let Some(entry) = counts.iter_mut().find(|(found, _)| *found == value) {
            entry.1 += 1;
        } else {
            counts.push((value, 1));
        }
    }

    fn count_add(counts: &mut Vec<(i128, usize)>, value: i128) {
        if value < -0x80000000 || value > 0x7FFFFFFF {
            Self::count_add_raw(counts, value);
        }
    }

    fn count_literals(expr: &Expr, counts: &mut Vec<(i128, usize)>) {
        match expr {
            Expr::IntLiteral { value, .. } => Self::count_add(counts, *value),
            Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
                Self::count_literals(inner, counts);
            }
            Expr::Binary {op, children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                if op == "/" || op == "%" {
                    if let Expr::IntLiteral { value: divisor, .. } =
                        crate::optimize::peel_parens(Some(right)).unwrap() {
                        if *divisor >= 2 && *divisor & (*divisor - 1) != 0 {
                            Self::count_add_raw(counts, *divisor);
                            if let Some((multiplier, _)) =
                                crate::codegen::magic_division_parameters(*divisor) {
                                Self::count_add_raw(counts, multiplier);
                            }
                        }
                    }
                }
                if let Some((operand, _)) = logical_shift_shape(expr) {
                    Self::count_literals(operand, counts);
                } else {
                    Self::count_literals(left, counts);
                    Self::count_literals(right, counts);
                }
            }
            Expr::Index { operand: left, index: right, .. } => {
                if let Some((operand, _)) = logical_shift_shape(expr) {
                    Self::count_literals(operand, counts);
                } else {
                    Self::count_literals(left, counts);
                    Self::count_literals(right, counts);
                }
            }
            Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
                for argument in arguments {
                    Self::count_literals(argument, counts);
                }
            }
            Expr::ArrayFill { value, count, .. } => {
                for _ in 0..*count { Self::count_literals(value, counts); }
            }
            _ => {}
        }
    }

    fn count_literals_block(block: &crate::syntax::Block, counts: &mut Vec<(i128, usize)>) {
        for statement in &block.statements {
            match statement {
                Stmt::Let { value, .. } | Stmt::Assign { value, .. } => {
                    Self::count_literals(value, counts);
                }
                Stmt::If { condition, then_block, else_block, .. } => {
                    Self::count_literals(condition, counts);
                    Self::count_literals_block(then_block, counts);
                    if let Some(otherwise) = else_block {
                        Self::count_literals_block(otherwise, counts);
                    }
                }
                Stmt::While { condition, body, .. } => {
                    Self::count_literals(condition, counts);
                    Self::count_literals_block(body, counts);
                }
                Stmt::Return { value, .. } | Stmt::ExprStmt { expression: value, .. } => {
                    Self::count_literals(value, counts);
                }
                _ => {}
            }
        }
    }

    fn count_float_add(counts: &mut Vec<(u64, usize)>, bits: u64) {
        if let Some(entry) = counts.iter_mut().find(|(found, _)| *found == bits) {
            entry.1 += 1;
        } else {
            counts.push((bits, 1));
        }
    }

    fn count_float_literals(expr: &Expr, counts: &mut Vec<(u64, usize)>) {
        match crate::optimize::peel_parens(Some(expr)).unwrap() {
            Expr::FLit { value, .. } => Self::count_float_add(counts, value.to_bits()),
            Expr::FBinary { children, .. } | Expr::Binary { children, .. } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                Self::count_float_literals(left, counts);
                Self::count_float_literals(right, counts);
            }
            Expr::Cast { inner, .. } => Self::count_float_literals(inner, counts),
            Expr::Call { arguments, .. } => {
                for argument in arguments {
                    Self::count_float_literals(argument, counts);
                }
            }
            _ => {}
        }
    }

    fn count_float_literals_block(block: &crate::syntax::Block, counts: &mut Vec<(u64, usize)>) {
        for statement in &block.statements {
            match statement {
                Stmt::Let { value, .. } | Stmt::Assign { value, .. } => {
                    Self::count_float_literals(value, counts);
                }
                Stmt::If { condition, then_block, else_block, .. } => {
                    Self::count_float_literals(condition, counts);
                    Self::count_float_literals_block(then_block, counts);
                    if let Some(otherwise) = else_block {
                        Self::count_float_literals_block(otherwise, counts);
                    }
                }
                Stmt::While { condition, body, .. } => {
                    Self::count_float_literals(condition, counts);
                    Self::count_float_literals_block(body, counts);
                }
                Stmt::Return { value, .. } | Stmt::ExprStmt { expression: value, .. } => {
                    Self::count_float_literals(value, counts);
                }
                _ => {}
            }
        }
    }

    /// Reserve hoist registers for each loop's most-used float literals,
    /// innermost loops first (they run the most iterations and win the pool),
    /// two per loop. The pool registers are written only by materialization
    /// here, so a callee either hoists (and saves the registers it writes
    /// when it makes calls) or never touches them.
    fn plan_float_hoists(&mut self, body: &crate::syntax::Block) {
        self.float_hoist_plans.clear();
        self.float_hoist_imm.clear();
        let mut loops = Vec::new();
        Self::loops_within(body, &mut loops);
        loops.reverse();
        let mut cursor = 0usize;
        for statement in loops {
            let Stmt::While { condition, body: loop_body, .. } =
                (unsafe { &*statement }) else { continue };
            let mut counts: Vec<(u64, usize)> = Vec::new();
            Self::count_float_literals(condition, &mut counts);
            Self::count_float_literals_block(loop_body, &mut counts);
            if counts.is_empty() || cursor >= crate::codegen::FLOAT_HOIST_REGISTERS.len() {
                continue;
            }
            counts.sort_by(|a, b| b.1.cmp(&a.1)); // stable: ties keep first-seen order
            let available = &crate::codegen::FLOAT_HOIST_REGISTERS[cursor..];
            let take = 2.min(available.len());
            let mut plan = Vec::new();
            for ((bits, _), home) in counts.into_iter().take(take)
                .zip(available[..take].iter()) {
                plan.push((bits, home.to_string()));
            }
            cursor += take;
            self.float_hoist_plans.insert(statement as usize, plan);
        }
    }

    /// Reserve spare homes for each loop's most-used big literals, outer loops first.
    fn plan_constant_hoists(&mut self, body: &crate::syntax::Block, homes_len: usize) {
        self.hoist_plans.clear();
        self.hoist_imm.clear();
        self.hoist_homes.clear();
        let spare: Vec<&'static str> = crate::codegen::HOME_REGISTERS
            .iter().skip(homes_len).copied().collect();
        if spare.is_empty() {
            return;
        }
        let mut loops = Vec::new();
        Self::loops_within(body, &mut loops);
        let mut cursor = 0usize;
        let mut caller_saved_used = false;
        for statement in loops {
            let Stmt::While { condition, body: loop_body, .. } =
                (unsafe { &*statement }) else { continue };
            let mut counts = Vec::new();
            Self::count_literals(condition, &mut counts);
            Self::count_literals_block(loop_body, &mut counts);
            if counts.is_empty() {
                continue;
            }
            // r8/r9 are caller-saved argument registers: free after the prologue
            // and never written by call-free lowering, so they can hold a third
            // constant without a spare HOME register.
            let mut available: Vec<&'static str> = spare[cursor.min(spare.len())..].to_vec();
            if !caller_saved_used && !loop_makes_calls(condition, loop_body) {
                available.push("r8");
                available.push("r9");
            }
            if available.is_empty() {
                continue;
            }
            counts.sort_by(|a, b| b.1.cmp(&a.1)); // stable: ties keep first-seen order
            let take = 3.min(available.len());
            let mut plan = Vec::new();
            for ((value, _), home) in counts.into_iter().take(take)
                .zip(available[..take].iter()) {
                plan.push((value, (*home).to_string()));
                self.hoist_homes.push(*home);
            }
            let home_taken = take.min(spare.len().saturating_sub(cursor));
            cursor += home_taken;
            caller_saved_used |= take > home_taken;
            self.hoist_plans.insert(statement as usize, plan);
            if cursor >= spare.len() && caller_saved_used {
                break;
            }
        }
    }

    /// Compute an expression directly into `destination`, using home-offset lea where possible.
    fn emit_into(&mut self, expression: &Expr, destination: &str,
                 homes: &[(i64, &str)]) {
        let expr = crate::optimize::peel_parens(Some(expression)).unwrap();
        if let Expr::Binary {op, children, ..} = expr {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            if op == "+" || op == "-" {
                let (target, value) = match (left.as_ref(), right.as_ref()) {
                    (_, Expr::IntLiteral { value, .. }) => (left.as_ref(), *value),
                    (Expr::IntLiteral { value, .. }, _) if op == "+" => (right.as_ref(), *value),
                    _ => (expr, 0),
                };
                if let Expr::Name { slot, .. } = crate::optimize::peel_parens(Some(target)).unwrap() {
                    if let Some(home) = home_for(*slot, homes) {
                        if value >= -0x80000000 && value < 0x80000000 {
                            let mut effective = if op == "-" { -value } else { value };
                            if *slot == self.delta_slot && self.delta_value != 0 {
                                effective -= self.delta_value as i128;
                            }
                            if home != destination || effective != 0 {
                                self.assembler.lea_imm(destination, home, effective as i64);
                                return;
                            }
                        }
                    }
                }
            }
        }
        if self.try_emit_binary_into(expr, destination, homes) {
            return;
        }
        match expr {
            Expr::IntLiteral { value, .. } => self.emit_literal(*value, destination),
            Expr::Name { slot, .. } => {
                if let Some(home) = home_for(*slot, homes) {
                    if home != destination {
                        self.assembler.mov_reg_reg(destination, home);
                    }
                } else {
                    self.load_slot(*slot, destination, homes);
                }
            }
            _ => {
                self.emit_expression(expr, homes);
                if destination != "rax" {
                    self.assembler.mov_reg_reg(destination, "rax");
                }
            }
        }
    }

    /// Materialise a literal from its hoisted spare home when one is active.
    fn emit_literal(&mut self, value: i128, destination: &str) {
        if let Some(home) = self.hoist_imm.get(&value).cloned() {
            if home != destination {
                self.assembler.mov_reg_reg(destination, &home);
            }
        } else {
            self.assembler.mov_imm64(destination, value as i64);
        }
    }

    fn string_label(&mut self, text: &str) -> std::rc::Rc<str> {
        if let Some(label) = self.str_labels.get(text) {
            return std::rc::Rc::clone(label);
        }
        let label: std::rc::Rc<str> = std::rc::Rc::from(format!("cairn.str.{}", self.str_labels.len()));
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        self.rodata.add(&label, &bytes);
        self.str_labels.insert(text.to_string(), std::rc::Rc::clone(&label));
        label
    }

    /// The `.rodata` label of a constant table.
    fn table_label(&self, name: &str) -> String {
        format!("cairn.const.{}", name)
    }
    fn bytes_label(&mut self, text: &str) -> std::rc::Rc<str> {
        let label = self.fresh("bytes");
        // A byte literal is stored NUL-terminated so a slice over it can be
        // handed to a C API; the slice's length stays the text length (ADR-406).
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        self.rodata.add(&label, &bytes);
        label
    }

    /// The cached `fn.<name>` label for a function index, or a fresh one.
    fn call_target(&self, name: &str, callee_index: Option<usize>) -> std::rc::Rc<str> {
        match callee_index {
            Some(index) => std::rc::Rc::clone(&self.function_labels[index]),
            None => std::rc::Rc::from(function_label(name)),
        }
    }

    /// A call padded so rsp stays 16-byte aligned at the ABI boundary.
    fn call_site(&mut self, target: impl LabelName) {
        for home in &self.extra_homes {
            self.assembler.push(home);
            self.depth += 8;
        }
        let padding = if self.depth % 16 != 0 { 8 } else { 0 };
        if padding > 0 {
            self.assembler.sub_rsp(padding);
        }
        self.assembler.call(target);
        if padding > 0 {
            self.assembler.add_rsp(padding);
        }
        for home in self.extra_homes.iter().rev() {
            self.assembler.pop(home);
            self.depth -= 8;
        }
    }

    fn direct_indirect_call(&mut self, import: &str) {
        let padding = if self.depth % 16 != 0 { 8 } else { 0 };
        if padding > 0 {
            self.assembler.sub_rsp(padding);
        }
        self.assembler.call_indirect_iat(import);
        if padding > 0 {
            self.assembler.add_rsp(padding);
        }
    }

    fn emit_entry(&mut self) {
        if self.target == crate::target::Target::Linux {
            // _start: the kernel enters with the stack holding argc and argv.
            // The return value of main becomes the exit status through syscall 60.
            self.assembler.label(ENTRY_LABEL);
            self.assembler.mov_store_rip("rsp", crate::runtime::INITIAL_STACK_LABEL);
            self.assembler.sub_rsp(40);
            self.assembler.call(&function_label("main"));
            // The program's output is buffered: drain it before exiting, or
            // the last line is lost exactly as it would be on Windows.
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.push("rcx");
            self.assembler.call(OUT_FLUSH_LABEL);
            self.assembler.pop("rdi");
            self.assembler.mov_imm32("rax", 60);
            self.assembler.syscall();
            self.assembler.hlt();
            return;
        }
        self.assembler.label(ENTRY_LABEL);
        self.assembler.sub_rsp(40);
        self.assembler.call(&function_label("main"));
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.push("rcx");
        self.depth += 8;
        self.call_site(OUT_FLUSH_LABEL);
        self.depth -= 8;
        self.assembler.pop("rcx");
        self.direct_indirect_call("ExitProcess");
        self.assembler.hlt();
    }

    /// Slots that keep a register home, in register order (frame functions rank by loop depth,
    /// ties by descending slot; all slots at depth zero here).
    fn home_slots(function: &crate::syntax::Function, arrays: &[(i64, usize)],
                  ranks: &[u32]) -> Vec<i64> {
        let mut ranked: Vec<i64> = Vec::with_capacity(function.slots);
        for slot in 0..function.slots as i64 {
            if !in_array(slot, arrays) {
                ranked.push(slot);
            }
        }
        if (function.slots as usize) <= crate::codegen::HOME_REGISTERS.len() {
            return ranked;
        }
        // Filter before sorting: an array fill reserves thousands of slots that
        // never become homes, so sorting them all would waste n*log(n) lookups.
        ranked.sort_by(|a, b| {
            let ra = if *a >= 0 { ranks.get(*a as usize).copied().unwrap_or(0) } else { 0 };
            let rb = if *b >= 0 { ranks.get(*b as usize).copied().unwrap_or(0) } else { 0 };
            rb.cmp(&ra).then_with(|| b.cmp(a))
        });
        ranked
    }

    /// Emit one function: frameless when every slot has a home, otherwise a frame function.
    fn emit_function(&mut self, function: &crate::syntax::Function, function_name: std::rc::Rc<str>) {
        let mut epilogue = String::with_capacity(function_name.len() + 9);
        epilogue.push_str(&function_name);
        epilogue.push_str(".epilogue");
        self.epilogue = std::rc::Rc::from(epilogue);
        self.assembler.label(&function_name);
        let mut facts = analyze_function(function);
        self.arrays = std::mem::take(&mut facts.arrays);
        self.float_slots = std::mem::take(&mut facts.float_slots);
        self.current_return_float = function.return_type == "f64";
        self.current_return_slice = function.return_type.starts_with("[]");
        self.current_return_aggregate = if self.struct_first.allows(&function.return_type) {
            self.struct_slots.get(&function.return_type).copied()
        } else {
            None
        }
        .or_else(|| {
            if self.enum_first.allows(&function.return_type) {
                self.enum_slots.get(&function.return_type).copied()
            } else {
                None
            }
        })
        .map(|slots| slots as i64)
        .unwrap_or(0);
        let mut ranked = Self::home_slots(function, &self.arrays, &facts.ranks);
        // A float slot never takes a general-purpose home (routing its value
        // through rax would lose the low bits); it takes an xmm home instead,
        // in the same loop-depth rank order the integer homes use.
        let mut float_ranked: Vec<i64> =
            Vec::with_capacity(crate::codegen::FLOAT_HOME_REGISTERS.len());
        ranked.retain(|slot| {
            if self.float_slots.contains(slot) {
                float_ranked.push(*slot);
                false
            } else {
                true
            }
        });
        self.float_homes = float_ranked.iter()
            .zip(crate::codegen::FLOAT_HOME_REGISTERS.iter())
            .map(|(slot, register)| (*slot, *register))
            .collect();
        let callee_homes = crate::codegen::HOME_REGISTERS.len();
        let callee_count = ranked.len().min(callee_homes);
        let extra_count = ranked.len().saturating_sub(callee_homes);
        let mut homes: Vec<(i64, &str)> = ranked[..callee_count]
            .iter()
            .zip(crate::codegen::HOME_REGISTERS.iter().take(callee_count))
            .map(|(slot, register)| (*slot, *register))
            .collect();
        self.extra_homes = crate::codegen::EXTRA_HOME_REGISTERS.iter()
            .take(extra_count).copied().collect();
        homes.extend(
            ranked[callee_count..callee_count + extra_count]
                .iter()
                .zip(crate::codegen::EXTRA_HOME_REGISTERS.iter().take(extra_count))
                .map(|(slot, register)| (*slot, *register)),
        );
        let argument_words: i64 = function.parameters.iter()
            .map(|p| self.parameter_word_count(&p.type_name))
            .sum();
        let frame_function = function.slots > callee_homes
            || argument_words > 4
            || function.return_type.starts_with("[]")
            || (self.struct_first.allows(&function.return_type)
                && self.struct_slots.contains_key(&function.return_type))
            || (self.enum_first.allows(&function.return_type)
                && self.enum_slots.contains_key(&function.return_type))
            || !self.arrays.is_empty()
            || !self.float_slots.is_empty();
        let has_floats = !self.float_slots.is_empty();
        let delta_eligible = !has_floats
            && function.slots == 1
            && function.parameters.len() == 1
            && !facts.body_assigns
            && has_delta_self_call(&function.body, &function.name, function.parameters[0].slot);
        let pair_mode = !frame_function && !delta_eligible && !has_floats
            && is_pair_shape(function);
        self.delta_slot = if delta_eligible || pair_mode {
            function.parameters[0].slot
        } else {
            -1
        };
        self.value_slot = if pair_mode { function.parameters[1].slot } else { -1 };
        self.delta_value = 0;
        self.inline_depth = 0;
        self.current_name = function.name.clone();
        // The body is replayed only by the pair and delta shapes; every other function
        // emits straight from the borrowed AST, so the deep clone is skipped.
        if pair_mode || delta_eligible {
            self.current_body = std::rc::Rc::new(function.body.clone());
        } else {
            self.current_body = std::rc::Rc::clone(&self.empty_body);
        }
        self.ref_arrays = function.parameters.iter()
            .filter_map(|p| p.array_size.map(|size| (p.slot, size)))
            .collect();
        self.array_widths = std::mem::take(&mut facts.array_widths);
        self.float_arrays = std::mem::take(&mut facts.float_arrays);
        let callee_registers: Vec<&str> = homes[..callee_count]
            .iter()
            .map(|(_, register)| *register)
            .collect();
        let body: &crate::syntax::Block = &function.body;
        self.string_bounds = std::mem::take(&mut facts.string_bounds);
        self.nonnegative_slots = std::mem::take(&mut facts.nonnegative_slots);
        if facts.has_while && !frame_function && !delta_eligible && self.inline_depth == 0 {
            self.plan_constant_hoists(body, callee_count);
        } else {
            self.hoist_plans.clear();
            self.hoist_imm.clear();
            self.hoist_homes.clear();
        }
        if facts.has_while {
            self.plan_float_hoists(body);
        } else {
            self.float_hoist_plans.clear();
            self.float_hoist_imm.clear();
        }
        self.stdin_base = None;
        self.stdin_cursor = None;
        self.stdin_count = None;
        let mut pushed: Vec<&'static str> = callee_registers.clone();
        if !frame_function && !delta_eligible && facts.reads_stdin && facts.all_calls_builtin {
            let spare: Vec<&'static str> = crate::codegen::HOME_REGISTERS
                .iter().skip(callee_count).take(3)
                .filter(|name| !self.hoist_homes.iter().any(|home| *home == **name))
                .map(|name| *name).collect();
            if spare.len() >= 2 {
                self.stdin_base = Some(spare[0]);
                self.stdin_cursor = Some(spare[1]);
                self.stdin_count = spare.get(2).copied();
                pushed.reserve(spare.len());
                for register in &spare {
                    pushed.push(*register);
                }
            }
        }
        let saved_units = pushed.len() + self.hoist_homes.len();
        let merging = !frame_function && !delta_eligible && facts.may_hold;
        // Only a function that issues a call needs the stack 16-byte aligned.
        // A leaf can skip the pad even when it has an even number of saved units.
        let leaf = !frame_function && !facts.makes_calls;
        let pad = !leaf && (frame_function || saved_units % 2 == 0 || merging);
        let filler = merging && saved_units % 2 == 1;
        self.pad_slot_active = !frame_function && pad && !filler && !delta_eligible;
        if frame_function {
            // The hoist pool: a function that plans to write some of it saves
            // exactly those registers - unconditionally, because writing a
            // hoist register must preserve it for the caller whether or not
            // this function makes calls.
            let mut hoist_used: Vec<String> = self.float_hoist_plans.values()
                .flat_map(|plan| plan.iter().map(|(_, home)| home.clone()))
                .collect();
            hoist_used.sort();
            hoist_used.dedup();
            let float_hoist_count = hoist_used.len();
            let frame = crate::codegen::align16(
                (function.slots as usize + callee_count
                    + self.float_homes.len() + float_hoist_count) * 8);
            self.assembler.push("rbp");
            self.assembler.mov_reg_reg("rbp", "rsp");
            self.assembler.sub_rsp(frame as i64);
            for (index, register) in callee_registers.iter().enumerate() {
                self.assembler.mov_store_rbp(
                    crate::codegen::slot_offset(function.slots as i64 + index as i64),
                    register,
                );
            }
            // Float homes are callee-preserved: every function that holds
            // them parks them in the save area past the integer callee saves
            // (the xmm0-3 argument registers stay caller-scratch as always).
            // Saving is unconditional - a leaf callee still clobbers xmm4+
            // by writing its own homes, as the scale-probe regression showed.
            for (index, (_, register)) in self.float_homes.iter().enumerate() {
                self.assembler.movsd_store_rbp(
                    crate::codegen::slot_offset(
                        function.slots as i64 + callee_count as i64 + index as i64),
                    register,
                );
            }
            // The hoist pool: saved only by a function that plans to write
            // some of it, so its callees' own hoists cannot destroy a value
            // this function materializes.
            for (index, register) in hoist_used.iter().enumerate() {
                self.assembler.movsd_store_rbp(
                    crate::codegen::slot_offset(
                        function.slots as i64 + callee_count as i64
                            + self.float_homes.len() as i64 + index as i64),
                    register,
                );
            }
            let mut assigned = assigned_slots(&function.body);
            // If every slot is already covered by an assigned scalar, an expanded
            // array, or a register home, frame_slots would be empty. With a large
            // array this would otherwise insert tens of thousands of slots into a
            // tree and scan them all to emit nothing.
            let mut covered = assigned.len() as i64;
            for (base, size) in &self.arrays {
                if assigned.contains(base) {
                    covered += *size as i64 - 1;
                }
            }
            for (slot, _) in &homes {
                if !assigned.contains(slot) {
                    covered += 1;
                }
            }
            if covered != function.slots as i64 {
                for (base, size) in &self.arrays {
                    if assigned.contains(base) {
                        for slot in *base..*base + *size as i64 {
                            assigned.insert(slot);
                        }
                    }
                }
                let homed: SlotSet = homes.iter().map(|(slot, _)| *slot).collect();
                let mut zeroed_rax = false;
                for slot in 0..function.slots as i64 {
                    if !homed.contains(&slot) && !assigned.contains(&slot) {
                        if !zeroed_rax {
                            self.assembler.xor_zero("rax");
                            zeroed_rax = true;
                        }
                        self.assembler.mov_store_rbp(
                            crate::codegen::slot_offset(slot), "rax");
                    }
                }
            }
            for (slot, register) in &homes {
                if *slot as usize >= function.parameters.len() && !assigned.contains(slot) {
                    self.assembler.xor_zero(register);
                }
            }
        } else {
            for register in &pushed {
                self.assembler.push(*register);
            }
            for register in &self.hoist_homes {
                self.assembler.push(register);
            }
            if pair_mode {
                self.assembler.push("r13");
            }
            if delta_eligible {
                self.assembler.sub_rsp(8 * 8);
            } else {
                if filler {
                    self.assembler.push(crate::codegen::HOME_REGISTERS.last().unwrap());
                }
                if pad {
                    self.assembler.sub_rsp(8);
                }
            }
            let assigned = assigned_slots(body);
            for (slot, register) in &homes {
                if *slot as usize >= function.parameters.len() && !assigned.contains(slot) {
                    self.assembler.xor_zero(register);
                }
            }
        }
        self.depth = 0;
        let mut word = 0i64;
        for parameter in function.parameters.iter() {
            let parameter_words = self.parameter_word_count(&parameter.type_name);
            let parameter_float = self.float_slots.contains(&parameter.slot);
            let float_home = self.float_homes.iter()
                .find(|(slot, _)| *slot == parameter.slot)
                .map(|(_, register)| *register);
            if parameter_words > 1 {
                // A slice, struct or enum arrives as one word per value slot
                // (ADR-391, ADR-394); the first four ride the argument registers.
                for offset in 0..parameter_words {
                    let at = word + offset;
                    if at < 4 {
                        let source = crate::codegen::ARGUMENT_REGISTERS[at as usize];
                        self.store_slot(parameter.slot + offset, source, &homes);
                    } else if frame_function {
                        self.assembler.mov_load_rbp("rax", 16 + 8 * (at - 4));
                        self.store_slot(parameter.slot + offset, "rax", &homes);
                    }
                }
            } else if word < 4 {
                if parameter_float {
                    // A float parameter rides the xmm register of its position
                    // and lands in its xmm home when one is assigned.
                    let source = ["xmm0", "xmm1", "xmm2", "xmm3"][word as usize];
                    if let Some(home) = &float_home {
                        self.assembler.movapd_reg(home, source);
                    } else {
                        self.assembler.movsd_store_rbp(
                            crate::codegen::slot_offset(parameter.slot), source);
                    }
                } else {
                    let source = crate::codegen::ARGUMENT_REGISTERS[word as usize];
                    self.store_slot(parameter.slot, source, &homes);
                }

            } else if frame_function {
                if parameter_float {
                    self.assembler.movsd_load_rbp("xmm0", 16 + 8 * (word - 4) as i64);
                    if let Some(home) = &float_home {
                        self.assembler.movapd_reg(home, "xmm0");
                    } else {
                        self.assembler.movsd_store_rbp(
                            crate::codegen::slot_offset(parameter.slot), "xmm0");
                    }
                } else {
                    self.assembler.mov_load_rbp("rax", 16 + 8 * (word - 4));
                    self.store_slot(parameter.slot, "rax", &homes);
                }
            }
            word += parameter_words;
        }
        if let (Some(base), Some(cursor)) = (self.stdin_base.clone(), self.stdin_cursor.clone()) {
            self.assembler.lea_rip(&base, crate::runtime::STDIN_BUFFER_LABEL);
            self.assembler.mov_load_rip(&cursor, crate::runtime::STDIN_CURSOR_LABEL);
            if let Some(count) = self.stdin_count.clone() {
                self.assembler.mov_load_rip(&count, crate::runtime::STDIN_COUNT_LABEL);
            }
        }
        if function.name == "read_i64_le"
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "[]u8"
            && function.parameters[1].type_name == "i64"
            && function.return_type == "i64"
        {
            self.emit_read_i64_le(&function.parameters, &homes);
        } else if (function.name == "token_kind"
            || function.name == "token_a"
            || function.name == "token_b")
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "[]u8"
            && function.parameters[1].type_name == "i64"
            && function.return_type == "i64"
        {
            self.emit_token_reader(&function.name, &function.parameters, &homes);
        } else if function.name == "str_compare"
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "[]u8"
            && function.parameters[1].type_name == "[]u8"
            && function.return_type == "i64"
        {
            self.emit_str_compare(&function.parameters, &homes);
        } else if function.name == "slice_equal"
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "[]u8"
            && function.parameters[1].type_name == "[]u8"
            && function.return_type == "i64"
        {
            self.emit_slice_equal(&function.parameters, &homes);
        } else if function.name == "word_is"
            && function.parameters.len() == 4
            && function.parameters[0].type_name == "[]u8"
            && function.parameters[1].type_name == "[]u8"
            && function.parameters[2].type_name == "i64"
            && function.parameters[3].type_name == "[]u8"
            && function.return_type == "i64"
        {
            self.emit_word_is(&function.parameters, &homes);
        } else if function.name == "buf_set_i64_le"
            && function.parameters.len() == 3
            && function.parameters[0].type_name == "Buf"
            && function.parameters[1].type_name == "i64"
            && function.parameters[2].type_name == "i64"
            && function.return_type == "Buf"
        {
            self.emit_buf_set_i64_le(&function.parameters, &homes);
        } else if function.name == "buf_put_i32_le"
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "Buf"
            && function.parameters[1].type_name == "i64"
            && function.return_type == "Buf"
        {
            self.emit_buf_put_i32_le(&function.parameters, &homes);
        } else if (function.name == "emit_load_slot" || function.name == "emit_store_slot")
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "Buf"
            && function.parameters[1].type_name == "i64"
            && function.return_type == "Buf"
        {
            let opcode = if function.name == "emit_load_slot" { [72, 139, 133] } else { [72, 137, 133] };
            self.emit_slot_op_append(&function.parameters, &homes, opcode);
        } else if function.name == "emit_patch_i32"
            && function.parameters.len() == 3
            && function.parameters[0].type_name == "Buf"
            && function.parameters[1].type_name == "i64"
            && function.parameters[2].type_name == "i64"
            && function.return_type == "Buf"
        {
            self.emit_patch_i32_body(&function.parameters, &homes);
        } else if (function.name == "fixup_put" || function.name == "label_put")
            && function.parameters.len() == 3
            && function.parameters[0].type_name == "Buf"
            && function.parameters[1].type_name == "i64"
            && function.parameters[2].type_name == "i64"
            && function.return_type == "Buf"
        {
            self.emit_table_put_body(&function.parameters, &homes);
        } else if function.name == "node_alloc"
            && function.parameters.len() == 1
            && function.parameters[0].type_name == "Buf"
            && function.return_type == "i64"
        {
            self.emit_node_alloc(&function.parameters, &homes);
        } else if function.name == "node_set"
            && function.parameters.len() == 6
            && function.parameters[0].type_name == "Buf"
            && function.parameters[1].type_name == "i64"
            && function.parameters[2].type_name == "i64"
            && function.parameters[3].type_name == "i64"
            && function.parameters[4].type_name == "i64"
            && function.parameters[5].type_name == "i64"
            && function.return_type == "i64"
        {
            self.emit_node_set(&function.parameters, &homes);
        } else if function.name == "node_field"
            && function.parameters.len() == 3
            && function.parameters[0].type_name == "Buf"
            && function.parameters[1].type_name == "i64"
            && function.parameters[2].type_name == "i64"
            && function.return_type == "i64"
        {
            self.emit_node_field(&function.parameters, &homes);
        } else if function.name == "name_hash"
            && function.parameters.len() == 1
            && function.parameters[0].type_name == "[]u8"
            && function.return_type == "i64"
        {
            self.emit_name_hash(&function.parameters, &homes);
        } else if function.name == "token_at"
            && self.library_token_enum
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "[]u8"
            && function.parameters[1].type_name == "i64"
            && function.return_type == "Token"
        {
            self.emit_token_at(&function.parameters, &homes);
        } else if function.name == "word_at_pack"
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "[]u8"
            && function.parameters[1].type_name == "i64"
            && function.return_type == "[]u8"
        {
            self.emit_word_at_pack(&function.parameters, &homes);
        } else if function.name == "buf_reserve"
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "Buf"
            && function.parameters[1].type_name == "i64"
            && function.return_type == "Buf"
        {
            self.emit_buf_reserve(&function.parameters, &homes);
        } else if function.name == "tokenize"
            && self.library_token_enum
            && function.parameters.len() == 2
            && function.parameters[0].type_name == "[]u8"
            && function.parameters[1].type_name == "Buf"
            && function.return_type == "i64"
        {
            self.emit_tokenize(&function.parameters, &homes);
        } else if function.name == "token_count"
            && self.library_token_enum
            && function.parameters.len() == 1
            && function.parameters[0].type_name == "[]u8"
            && function.return_type == "i64"
        {
            self.emit_token_count(&function.parameters, &homes);
        } else {
            let ends_in_return = matches!(body.statements.last(), Some(Stmt::Return { .. }));
            if !ends_in_return {
                self.assembler.mov_imm64("rax", 0);
            }
            for (index, statement) in body.statements.iter().enumerate() {
                self.emit_statement(statement, index + 1 == body.statements.len(), &homes);
            }
        }
        self.assembler.label(&self.epilogue);
        if let Some(cursor) = self.stdin_cursor.clone() {
            self.assembler.mov_store_rip(&cursor, crate::runtime::STDIN_CURSOR_LABEL);
        }
        if frame_function {
            for (index, register) in callee_registers.iter().enumerate() {
                self.assembler.mov_load_rbp(
                    register,
                    crate::codegen::slot_offset(function.slots as i64 + index as i64),
                );
            }
            for (index, (_, register)) in self.float_homes.iter().enumerate() {
                self.assembler.movsd_load_rbp(
                    register,
                    crate::codegen::slot_offset(
                        function.slots as i64 + callee_count as i64 + index as i64),
                );
            }
            let mut hoist_used: Vec<String> = self.float_hoist_plans.values()
                .flat_map(|plan| plan.iter().map(|(_, home)| home.clone()))
                .collect();
            hoist_used.sort();
            hoist_used.dedup();
            if !hoist_used.is_empty() {
                for (index, register) in hoist_used.iter().enumerate() {
                    self.assembler.movsd_load_rbp(
                        register,
                        crate::codegen::slot_offset(
                            function.slots as i64 + callee_count as i64
                                + self.float_homes.len() as i64 + index as i64),
                    );
                }
            }
            self.assembler.leave_ret();
        } else {
            if delta_eligible {
                self.assembler.add_rsp(8 * 8);
            } else {
                if pad {
                    self.assembler.add_rsp(8);
                }
                if filler {
                    self.assembler.pop(crate::codegen::HOME_REGISTERS.last().unwrap());
                }
            }
            if pair_mode {
                self.assembler.pop("r13");
            }
            for register in self.hoist_homes.iter().rev() {
                self.assembler.pop(register);
            }
            for register in pushed.iter().rev() {
                self.assembler.pop(*register);
            }
            self.assembler.ret();
        }
        self.delta_slot = -1;
        self.delta_value = 0;
        self.value_slot = -1;
        self.inline_depth = 0;
        self.current_name = Cow::Borrowed("");
    }



    fn load_slot(&mut self, slot: i64, destination: &str, homes: &[(i64, &str)]) {
        if let Some((source, count)) = self.shift_through.get(&slot).cloned() {
            self.assembler.mov_reg_reg(destination, &source);
            self.assembler.arith_imm(4, destination, -(1i64 << count));
            return;
        }
        if let Some(home) = home_for(slot, homes) {
            if slot == self.delta_slot && self.delta_value != 0 {
                self.assembler.lea_imm(destination, home, -self.delta_value);
            } else if home != destination {
                self.assembler.mov_reg_reg(destination, home);
            }
        } else {
            self.assembler.mov_load_rbp(destination, crate::codegen::slot_offset(slot));
        }
    }

    fn store_slot(&mut self, slot: i64, source: &str, homes: &[(i64, &str)]) {
        if let Some(home) = home_for(slot, homes) {
            if home != source {
                self.assembler.mov_reg_reg(home, source);
            }
        } else {
            self.assembler.mov_store_rbp(crate::codegen::slot_offset(slot), source);
        }
    }

    /// Is this slot an `[N]i64` parameter (a reference, not a frame array)?
    fn is_ref_array(&self, slot: i64) -> bool {
        self.ref_arrays.iter().any(|(base, _)| *base == slot)
    }

    /// Leave array element `a[index]` in `rax`, matching Python's `_emit_index_load`.
    fn emit_index_load(&mut self, index: &Expr, slot: i64, size: usize,
                       homes: &[(i64, &str)]) -> bool {
        // A reference array reads through the pointer its slot holds; only the
        // fast shapes take this path and the computed-index fallback stays with
        // the general lowering. The scratch registers stay clear of rcx so the
        // uses_rcx guards stay sound.
        if self.is_ref_array(slot) {
            match index {
                Expr::IntLiteral { value, .. } => {
                    self.load_slot(slot, "rax", homes);
                    self.assembler.lea_imm("rax", "rax", 8 * *value as i64);
                    self.assembler.mov_load("rax", "rax");
                    return true;
                }
                Expr::Name { slot: index_slot, .. } => {
                    if let Some(index_home) = home_for(*index_slot, homes) {
                        // The base pointer's home is callee-saved and
                        // nothing evaluated here can write it, so the access
                        // addresses through the home directly.
                        if let Some(base) = home_for(slot, homes) {
                            self.assembler.mov_load_indexed("rax", base, index_home, 3, 0);
                        } else {
                            self.load_slot(slot, "rdx", homes);
                            self.assembler.mov_load_indexed("rax", "rdx", index_home, 3, 0);
                        }
                        return true;
                    }
                }
                Expr::Parens { inner, .. } => {
                    return self.emit_index_load(inner, slot, size, homes);
                }
                _ => {}
            }
            return false;
        }
        match index {
            Expr::IntLiteral { value, .. } => {
                self.assembler.mov_load_rbp(
                    "rax", crate::codegen::slot_offset(slot + size as i64 - 1 - *value as i64));
                true
            }
            Expr::Name { slot: index_slot, .. } => {
                match home_for(*index_slot, homes) {
                    Some(index_home) => {
                        self.assembler.mov_load_indexed(
                            "rax", "rbp", index_home, 3,
                            crate::codegen::array_element_base(slot, size as i64));
                        true
                    }
                    None => false,
                }
            }
            Expr::Parens { inner, .. } => self.emit_index_load(inner, slot, size, homes),
            _ => false,
        }
    }

    fn emit_left_into(&mut self, expression: &Expr, destination: &str,
                      homes: &[(i64, &str)]) -> bool {
        let expr = crate::optimize::peel_parens(Some(expression)).unwrap();
        match expr {
            Expr::IntLiteral { value, .. } => {
                self.emit_literal(*value, destination);
                true
            }
            Expr::Name { slot, .. } => match home_for(*slot, homes) {
                Some(home) if home == destination => true,
                Some(home) if destination == "rax" => {
                    self.assembler.mov_reg_reg("rax", home);
                    true
                }
                Some(home) => {
                    self.assembler.mov_reg_reg(destination, home);
                    true
                }
                None => {
                    self.load_slot(*slot, destination, homes);
                    true
                }
            },
            Expr::Binary { .. } => self.try_emit_binary_into(expr, destination, homes),
            Expr::Call { name, arguments, .. } =>
                self.try_emit_builtin_into(name, arguments, destination, homes),
            _ => false,
        }
    }

    /// True when evaluating this expression reads a slot whose home is `destination`.
    /// A destination-aware lowering must not write the destination first when the
    /// other operand still needs its old value.
    fn reads_slot_in_home(expression: &Expr, destination: &str,
                          homes: &[(i64, &str)]) -> bool {
        match crate::optimize::peel_parens(Some(expression)).unwrap() {
            Expr::Field { operand, .. } => Self::reads_slot_in_home(operand, destination, homes),
            Expr::StructLiteral { arguments, .. } => arguments
                .iter()
                .any(|argument| Self::reads_slot_in_home(argument, destination, homes)),
            Expr::EnumLiteral { arguments, .. } => arguments
                .iter()
                .any(|argument| Self::reads_slot_in_home(argument, destination, homes)),
            Expr::Name { slot, .. } => home_for(*slot, homes) == Some(destination),
            Expr::Binary {children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                Self::reads_slot_in_home(left, destination, homes)
                    || Self::reads_slot_in_home(right, destination, homes)
            }
            Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
                Self::reads_slot_in_home(inner, destination, homes)
            }
            Expr::Index { operand, index, .. } => {
                Self::reads_slot_in_home(operand, destination, homes)
                    || Self::reads_slot_in_home(index, destination, homes)
            }
            Expr::Call { arguments, .. } => arguments
                .iter()
                .any(|argument| Self::reads_slot_in_home(argument, destination, homes)),
            Expr::ArrayLiteral { elements, .. } => elements
                .iter()
                .any(|element| Self::reads_slot_in_home(element, destination, homes)),
            Expr::ArrayFill { value, .. } => Self::reads_slot_in_home(value, destination, homes),
            Expr::FBinary { children, .. } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                Self::reads_slot_in_home(left, destination, homes)
                    || Self::reads_slot_in_home(right, destination, homes)
            }
            Expr::Cast { inner, .. } => Self::reads_slot_in_home(inner, destination, homes),
            Expr::IntLiteral { .. } | Expr::StrLiteral { .. } | Expr::FLit { .. } => false,
        }
    }

    fn combines_in_rax_only(&self, expression: &Expr, destination: &str,
                            parked_noop: bool, homes: &[(i64, &str)]) -> bool {
        let expr = crate::optimize::peel_parens(Some(expression)).unwrap();
        match expr {
            Expr::IntLiteral { .. } => true,
            Expr::Name { slot, .. } => match home_for(*slot, homes) {
                Some(home) => home != destination || parked_noop,
                None => true,
            },
            Expr::Binary {op, children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                if op == "*" {
                    let product = match (crate::optimize::peel_parens(Some(left)).unwrap(),
                                         crate::optimize::peel_parens(Some(right)).unwrap()) {
                        (Expr::Name { slot, .. }, Expr::IntLiteral { .. }) => Some(*slot),
                        (Expr::IntLiteral { .. }, Expr::Name { slot, .. }) => Some(*slot),
                        _ => None,
                    };
                    if let Some(slot) = product {
                        return match home_for(slot, homes) {
                            Some(home) if home == destination => false,
                            Some(_) => true,
                            None => false,
                        };
                    }
                    return false;
                }
                if matches!(op.as_str(), "/" | "%" | "&&" | "||"
                    | "==" | "!=" | "<" | "<=" | ">" | ">=") {
                    return false;
                }
                if op == "&" {
                    if let Some((operand, _)) = logical_shift_shape(expr) {
                        return self.combines_in_rax_only(operand, destination, parked_noop, homes);
                    }
                }
                let right = crate::optimize::peel_parens(Some(right)).unwrap();
                let Expr::IntLiteral { value, .. } = right else { return false };
                let in_range = *value >= -0x80000000 && *value <= 0x7FFFFFFF;
                if matches!(op.as_str(), "+" | "-" | "&" | "|" | "^") && in_range {
                    return self.combines_in_rax_only(left, destination, parked_noop, homes);
                }
                if matches!(op.as_str(), "<<" | ">>") && *value >= 0 && *value <= 63 {
                    return self.combines_in_rax_only(left, destination, parked_noop, homes);
                }
                false
            }
            _ => false,
        }
    }

    /// Compute a binary expression straight into `destination`, matching Python's
    /// `_emit_binary_into`; refuses shapes it cannot keep destination untouched.
    fn try_emit_binary_into(&mut self, expression: &Expr, destination: &str,
                            homes: &[(i64, &str)]) -> bool {
        // An in-place lowering writes its destination before the other operand is
        // evaluated, so the destination must be a register the expression evaluator
        // never uses as scratch: a real home. rax is the expression register, rcx and
        // rsi carry shift counts and division operands, rdx the high half, and r10/r11
        // the nested holds, so none of those may be targeted here.
        if !crate::codegen::HOME_REGISTERS.contains(&destination) {
            return false;
        }
        if let Expr::Call { name, arguments, .. } =
            crate::optimize::peel_parens(Some(expression)).unwrap() {
            return self.try_emit_builtin_into(name, arguments, destination, homes);
        }
        let Expr::Binary {op, children, ..} =
            crate::optimize::peel_parens(Some(expression)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if op == "&" {
            if let Some((operand, shift)) = logical_shift_shape(expression) {
                if self.emit_left_into(operand, destination, homes) {
                    self.assembler.shift_imm(5, destination, shift);
                    return true;
                }
            }
            if self.delta_value == 0 {
                let mask_and_slot = match (crate::optimize::peel_parens(Some(left)).unwrap(),
                                           crate::optimize::peel_parens(Some(right)).unwrap()) {
                    (Expr::IntLiteral { value, .. }, other) => Some((*value, other)),
                    (other, Expr::IntLiteral { value, .. }) => Some((*value, other)),
                    _ => None,
                };
                if let Some((mask, other)) = mask_and_slot {
                    if matches!(mask, 255 | 65535) {
                        if let Some(slot) = expr_slot(other) {
                            if slot != self.delta_slot && slot != self.value_slot {
                                if let Some(home) = home_for(slot, homes) {
                                    if home != destination {
                                        if mask == 255 {
                                            self.assembler.movzx_from8(destination, home);
                                        } else {
                                            self.assembler.movzx_from16(destination, home);
                                        }
                                        return true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let right = crate::optimize::peel_parens(Some(right)).unwrap();
        if let Expr::IntLiteral { value, .. } = right {
            let ext = match op.as_str() {
                "+" => Some(0), "-" => Some(5), "&" => Some(4), "|" => Some(1), "^" => Some(6),
                _ => None,
            };
            if let Some(ext) = ext {
                if *value >= -0x80000000 && *value <= 0x7FFFFFFF
                    && self.emit_left_into(left, destination, homes) {
                    self.assembler.arith_imm(ext, destination, *value as i64);
                    return true;
                }
            }
        }
        if op == "/" || op == "%" {
            // Division by a positive power of two lowers in place, so an assignment
            // whose destination is a home register never round-trips through rax.
            if let Expr::IntLiteral { value: divisor, .. } = right {
                if *divisor > 0 {
                    let power = (127 - (*divisor as u128).leading_zeros()) as u32;
                    if power >= 1 && power <= 63 && (1i128 << power) == *divisor
                        && self.emit_left_into(left, destination, homes)
                    {
                        self.assembler.cqo();
                        self.assembler.shift_imm(5, "rdx", (64 - power) as u8);
                        self.assembler.binary(0x01, destination, "rdx");
                        if op == "/" {
                            self.assembler.shift_imm(7, destination, power as u8);
                        } else {
                            let mask = (1i128 << power) - 1;
                            if mask <= 0x7FFFFFFF {
                                self.assembler.arith_imm(4, destination, mask as i64);
                            } else {
                                self.assembler.mov_imm64("rsi", mask as i64);
                                self.assembler.binary(0x21, destination, "rsi");
                            }
                            self.assembler.binary(0x29, destination, "rdx");
                        }
                        return true;
                    }
                }
            }
            return false;
        }
        if op == "-" {
            if let Expr::Name { slot, .. } = right {
                if let Some(right_home) = home_for(*slot, homes) {
                    if right_home != destination
                        && self.emit_left_into(left, destination, homes)
                    {
                        self.assembler.binary(0x29, destination, right_home);
                        return true;
                    }
                }
            }
            return false;
        }
        if op == "*" {
            let peeled_left = crate::optimize::peel_parens(Some(left)).unwrap();
            // `dest = x * dest_slot_value`: a two-operand imul reads both sources
            // before writing, so the multiply lands in the destination with no copy.
            if let Expr::Name { slot: right_slot, .. } = right {
                if home_for(*right_slot, homes) == Some(destination) {
                    if let Expr::Name { slot: left_slot, .. } = peeled_left {
                        if let Some(left_home) = home_for(*left_slot, homes) {
                            if left_home != destination {
                                self.assembler.imul(destination, left_home);
                                return true;
                            }
                        }
                    }
                }
            }
            if let Expr::Name { slot, .. } = peeled_left {
                if let (Some(home), Expr::IntLiteral { value, .. }) =
                    (home_for(*slot, homes), right) {
                    let scale = match *value { 3 => Some(1u8), 5 => Some(2), 9 => Some(3), _ => None };
                    if let Some(scale) = scale {
                        self.assembler.lea_scale(destination, home, home, scale, 0);
                        return true;
                    }
                    if *value >= -2147483648 && *value <= 2147483647 {
                        self.assembler.imul_imm(destination, home, *value as i64);
                        return true;
                    }
                }
            }
            // The left operand is written into the destination first, so the right
            // operand must not need the destination's old value.
            if !Self::reads_slot_in_home(right, destination, homes)
                && self.emit_left_into(left, destination, homes)
            {
                if let Expr::Name { slot, .. } = right {
                    if let Some(home) = home_for(*slot, homes) {
                        self.assembler.imul(destination, home);
                        return true;
                    }
                }
                if let Expr::IntLiteral { value, .. } = right {
                    if let Some(home) = self.hoist_imm.get(value).cloned() {
                        self.assembler.imul(destination, &home);
                        return true;
                    }
                }
                self.emit_expression(right, homes);
                self.assembler.imul(destination, "rax");
                return true;
            }
            return false;
        }
        if op == "<<" || op == ">>" {
            if let Expr::IntLiteral { value, .. } = right {
                if *value >= 0 && *value <= 63 && self.emit_left_into(left, destination, homes) {
                    self.assembler.shift_imm(if op == "<<" { 4 } else { 7 },
                                             destination, *value as u8);
                    return true;
                }
            }
            return false;
        }
        if let Some(opcode) = match op.as_str() {
            "+" => Some(0x01), "&" => Some(0x21), "|" => Some(0x09), "^" => Some(0x31),
            _ => None,
        } {
            let peeled_left = crate::optimize::peel_parens(Some(left)).unwrap();
            let parked_noop = matches!(peeled_left, Expr::Name { slot, .. }
                if home_for(*slot, homes) == Some(destination));
            // Evaluating the right operand after the destination is written is safe
            // whenever it does not read the destination's home. `combines_in_rax_only`
            // stays as the narrower allow-list for a right operand that reads the
            // destination but is exactly its own value, as in `d = d + d`.
            let safe_right = self.combines_in_rax_only(right, destination, parked_noop, homes)
                || !Self::reads_slot_in_home(right, destination, homes);
            if safe_right && self.emit_left_into(left, destination, homes) {
                if let Expr::Name { slot, .. } = right {
                    if let Some(home) = home_for(*slot, homes) {
                        self.assembler.binary(opcode, destination, home);
                        return true;
                    }
                }
                if let Expr::IntLiteral { value, .. } = right {
                    if let Some(home) = self.hoist_imm.get(value).cloned() {
                        self.assembler.binary(opcode, destination, &home);
                        return true;
                    }
                }
                // A builtin call on the right lowers through the
                // destination-aware path when it can: identical code for the
                // bit builtins, and no push/pop pair for the CMOV family.
                if let Expr::Call { name, arguments, .. } = right {
                    if !self.try_emit_builtin_into(name, arguments, "rax", homes) {
                        self.emit_expression(right, homes);
                    }
                } else {
                    self.emit_expression(right, homes);
                }
                self.assembler.binary(opcode, destination, "rax");
                return true;
            }
        }
        false
    }

    /// Emit `slot = slot op value` as one memory-operand instruction on a frame slot.
    fn try_fold_frame_update(&mut self, slot: i64, expression: &Expr,
                             homes: &[(i64, &str)]) -> bool {
        if home_for(slot, homes).is_some() {
            return false;
        }
        let Expr::Binary {op, children, ..} =
            crate::optimize::peel_parens(Some(expression)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        let opcode = match op.as_str() {
            "+" => Some(0x01), "-" => Some(0x29), "&" => Some(0x21),
            "|" => Some(0x09), "^" => Some(0x31), _ => None,
        };
        let Some(opcode) = opcode else { return false };
        let commutative = op != "-";
        let other = if commutative {
            if expr_slot(left) == Some(slot) {
                right.as_ref()
            } else if expr_slot(right) == Some(slot) {
                left.as_ref()
            } else {
                return false;
            }
        } else if expr_slot(left) == Some(slot) {
            right.as_ref()
        } else {
            return false;
        };
        let offset = crate::codegen::slot_offset(slot);
        let other = crate::optimize::peel_parens(Some(other)).unwrap();
        if op == "+" || op == "-" {
            if let Expr::IntLiteral { value, .. } = other {
                if *value >= -0x80000000 && *value <= 0x7FFFFFFF {
                    let extension = if op == "+" { 0 } else { 5 };
                    self.assembler.group1_store_rbp_imm(extension, offset, *value as i64);
                    return true;
                }
            }
        }
        if let Expr::Name { slot: other_slot, .. } = other {
            if let Some(home) = home_for(*other_slot, homes) {
                self.assembler.binary_store_rbp(opcode, offset, home);
                return true;
            }
        }
        // A builtin call value lowers through the destination-aware path when
        // it can: identical code for the bit builtins, and no push/pop pair
        // for the CMOV family.
        if let Expr::Call { name, arguments, .. } = other {
            if self.try_emit_builtin_into(name, arguments, "rax", homes) {
                self.assembler.binary_store_rbp(opcode, offset, "rax");
                return true;
            }
        }
        self.emit_into(other, "rax", homes);
        self.assembler.binary_store_rbp(opcode, offset, "rax");
        true
    }

    /// Emit `home = home op value` directly when the expression updates its own slot.
    fn try_fold_update(&mut self, slot: i64, expression: &Expr, home: &str,
                       homes: &[(i64, &str)]) -> bool {
        let Expr::Binary {op, children, ..} =
            crate::optimize::peel_parens(Some(expression)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        let commutative = matches!(op.as_str(), "+" | "*" | "&" | "|" | "^");
        let other = if commutative {
            if expr_slot(left) == Some(slot) {
                Some(right.as_ref())
            } else if expr_slot(right) == Some(slot) {
                Some(left.as_ref())
            } else {
                None
            }
        } else if op == "-" && expr_slot(left) == Some(slot) {
            Some(right.as_ref())
        } else {
            None
        };
        let Some(other) = other else { return false };
        let opcode = match op.as_str() {
            "+" => Some(0x01), "-" => Some(0x29), "&" => Some(0x21),
            "|" => Some(0x09), "^" => Some(0x31), _ => None,
        };
        let other = crate::optimize::peel_parens(Some(other)).unwrap();
        if matches!(op.as_str(), "+" | "-") {
            if let Expr::IntLiteral { value, .. } = other {
                if *value >= -0x80000000 && *value <= 0x7FFFFFFF {
                    if op == "+" {
                        self.assembler.add_imm(home, *value as i64);
                    } else {
                        self.assembler.sub_imm(home, *value as i64);
                    }
                    return true;
                }
            }
        }
        if let Expr::Name { slot: other_slot, .. } = other {
            if let Some(other_home) = home_for(*other_slot, homes) {
                if op == "*" {
                    self.assembler.imul(home, other_home);
                } else {
                    self.assembler.binary(opcode.unwrap(), home, other_home);
                }
                return true;
            }
        }
        // A hoisted literal already lives in a register; combine with that home
        // directly instead of copying it through rax first.
        let hoisted = if let Expr::IntLiteral { value, .. } = other {
            self.hoist_imm.get(value).cloned()
        } else {
            None
        };
        if let Some(hoisted) = hoisted {
            if op == "*" {
                self.assembler.imul(home, &hoisted);
            } else {
                self.assembler.binary(opcode.unwrap(), home, &hoisted);
            }
            return true;
        }
        // A builtin call value lowers through the destination-aware path when
        // it can: identical code for the bit builtins, and no push/pop pair
        // for the CMOV family.
        // A builtin call value lowers through the destination-aware path when
        // it can: identical code for the bit builtins, and no push/pop pair
        // for the CMOV family.
        if op != "*" {
            if let Expr::Call { name, arguments, .. } = other {
                if self.try_emit_builtin_into(name, arguments, "rax", homes) {
                    self.assembler.binary(opcode.unwrap(), home, "rax");
                    return true;
                }
            }
        }
        self.emit_expression(other, homes);
        if op == "*" {
            self.assembler.imul(home, "rax");
        } else {
            self.assembler.binary(opcode.unwrap(), home, "rax");
        }
        true
    }

    fn array_base_disp(&self, slot: i64, size: usize) -> i64 {
        let width = self.array_widths.get(&slot).copied().unwrap_or(0);
        crate::codegen::array_element_base(slot, array_slot_count(size, width))
    }

    fn store_compact(&mut self, width: u8, base: &str, displacement: i64) {
        if width == 1 {
            self.assembler.mov_store8(base, displacement, "rax");
        } else {
            self.assembler.mov_store32(base, displacement, "rax");
        }
    }

    fn load_compact(&mut self, width: u8, base: &str, displacement: i64) {
        if width == 1 {
            self.assembler.mov_load8_zx("rax", base, displacement);
        } else {
            self.assembler.mov_load32("rax", base, displacement);
        }
    }

    fn emit_compact_array_init(&mut self, slot: i64, size: usize, width: u8,
                               value: &Expr, homes: &[(i64, &str)]) {
        let element = element_bytes(width);
        let base = self.array_base_disp(slot, size);
        match value {
            Expr::ArrayFill { value: fill, count, .. } => {
                if let Expr::IntLiteral { value: literal, .. } = &**fill {
                    self.emit_literal(*literal, "rax");
                    self.assembler.mov_imm64("rdx", *count as i64);
                    self.assembler.lea_rbp("rcx", base);
                    let again = self.fresh("compact_fill");
                    self.assembler.label(&again);
                    self.store_compact(width, "rcx", 0);
                    self.assembler.add_imm("rcx", element);
                    self.assembler.sub_imm("rdx", 1);
                    self.assembler.jcc("nz", &again);
                } else {
                    for index in 0..*count {
                        self.emit_expression(fill, homes);
                        self.assembler.lea_rbp("rcx", base + index as i64 * element);
                        self.store_compact(width, "rcx", 0);
                    }
                }
            }
            Expr::ArrayLiteral { elements, .. } => {
                for (index, element_expr) in elements.iter().enumerate() {
                    self.emit_expression(element_expr, homes);
                    self.assembler.lea_rbp("rcx", base + index as i64 * element);
                    self.store_compact(width, "rcx", 0);
                }
            }
            _ => {}
        }
    }

    fn emit_compact_index_load(&mut self, slot: i64, size: usize, width: u8,
                               index: &Expr, homes: &[(i64, &str)]) {
        let element = element_bytes(width);
        let base = self.array_base_disp(slot, size);
        let reference = self.ref_arrays.iter().any(|(found, _)| *found == slot);
        if let Some(offset) = literal_offset(index) {
            if reference {
                self.load_slot(slot, "rcx", homes);
                self.assembler.lea_imm("rcx", "rcx", offset * element);
            } else {
                self.assembler.lea_rbp("rcx", base + offset * element);
            }
        } else {
            self.emit_expression(index, homes);
            if reference {
                self.load_slot(slot, "rcx", homes);
                self.assembler.lea_scale("rcx", "rcx", "rax", scale_of(element), 0);
            } else {
                self.assembler.lea_scale("rcx", "rbp", "rax", scale_of(element), base);
            }
        }
        self.load_compact(width, "rcx", 0);
    }

    fn emit_compact_index_store(&mut self, slot: i64, size: usize, width: u8,
                                index: &Expr, value: &Expr, homes: &[(i64, &str)]) {
        let element = element_bytes(width);
        let base = self.array_base_disp(slot, size);
        let reference = self.ref_arrays.iter().any(|(found, _)| *found == slot);
        if let Some(offset) = literal_offset(index) {
            if reference {
                self.load_slot(slot, "rcx", homes);
                self.assembler.lea_imm("rcx", "rcx", offset * element);
            } else {
                self.assembler.lea_rbp("rcx", base + offset * element);
            }
        } else {
            self.emit_expression(index, homes);
            if reference {
                self.load_slot(slot, "rcx", homes);
                self.assembler.lea_scale("rcx", "rcx", "rax", scale_of(element), 0);
            } else {
                self.assembler.lea_scale("rcx", "rbp", "rax", scale_of(element), base);
            }
        }
        self.assembler.push("rcx");
        self.depth += 8;
        self.emit_expression(value, homes);
        self.assembler.pop("rcx");
        self.depth -= 8;
        self.store_compact(width, "rcx", 0);
    }

    /// Emit a struct or enum return: one word per value slot, in order
    /// (ADR-395). The value is always a binding, so each word is a slot load.
    fn emit_aggregate_return(&mut self, value: &Expr, homes: &[(i64, &str)]) {
        match crate::optimize::peel_parens(Some(value)).unwrap() {
            Expr::Name { slot, .. } => {
                for word in 0..self.current_return_aggregate {
                    let register = crate::codegen::RETURN_REGISTERS[word as usize];
                    self.load_slot(*slot + word, register, homes);
                }
            }
            // A call already leaves its words in the return registers, so it must
            // be emitted; handling only names silently dropped the call entirely.
            other => self.emit_expression(other, homes),
        }
    }
    /// Emit a slice in the two-word convention: data in rax, length in rdx (ADR-391).
    /// Park the outgoing word in rax: on the stack while the first four words
    /// are still being collected, into the outgoing area after them.
    fn park_word(&mut self, word: i64, parked: &mut i64) {
        if word < 4 {
            self.assembler.push("rax");
            self.depth += 8;
            *parked += 1;
        } else {
            let offset = 8 * *parked + 8 * (word - 4);
            self.assembler.mov_store_rsp_disp(offset, "rax");
        }
    }

    /// One word of a struct or enum argument: the binding's slot at `offset`.
    fn emit_aggregate_word(&mut self, argument: &Expr, offset: i64, homes: &[(i64, &str)]) {
        if let Expr::Name { slot, .. } = crate::optimize::peel_parens(Some(argument)).unwrap() {
            self.load_slot(*slot + offset, "rax", homes);
        }
    }
    /// Emit the length word of a slice argument into rax.
    fn emit_slice_length(&mut self, argument: &Expr, homes: &[(i64, &str)]) {
        match crate::optimize::peel_parens(Some(argument)).unwrap() {
            Expr::Name { slot, .. } => self.load_slot(*slot + 1, "rax", homes),
            Expr::StrLiteral { bytes: true, text, .. } => {
                self.assembler.mov_imm64("rax", text.len() as i64)
            }
            Expr::Index { slice_all: true, size, .. } => {
                self.assembler.mov_imm64("rax", *size as i64)
            }
            other => self.emit_expression(other, homes),
        }
    }

    fn emit_slice_value(&mut self, value: &Expr, homes: &[(i64, &str)]) {
        match crate::optimize::peel_parens(Some(value)).unwrap() {
            Expr::Name { slot, .. } => {
                self.load_slot(*slot, "rax", homes);
                self.load_slot(*slot + 1, "rdx", homes);
            }
            Expr::StrLiteral { bytes: true, text, .. } => {
                let label = self.bytes_label(text);
                self.assembler.lea_rip("rax", &label);
                self.assembler.mov_imm64("rdx", text.len() as i64);
            }
            Expr::Index { slice_all: true, slot, size, .. } => {
                if self.ref_arrays.iter().any(|(base, _)| base == slot) {
                    self.load_slot(*slot, "rax", homes);
                } else {
                    self.assembler.lea_rbp("rax", self.array_base_disp(*slot, *size));
                }
                self.assembler.mov_imm64("rdx", *size as i64);
            }
            other => self.emit_expression(other, homes),
        }
    }

    fn emit_value(&mut self, slot: i64, expression: &Expr, homes: &[(i64, &str)]) {
        if self.float_arrays.contains(&slot) {
            self.emit_float_array_init(slot, expression, homes);
            return;
        }
        if self.float_slots.contains(&slot) {
            self.emit_float_assignment(slot, expression, homes);
            return;
        }
        if let Some(home) = home_for(slot, homes) {
            if self.try_fold_update(slot, expression, home, homes) {
                return;
            }
        }
        match expression {
            Expr::IntLiteral { value, .. } => {
                if *value == 0 {
                    if let Some(home) = home_for(slot, homes) {
                        self.assembler.xor_zero(home);
                        return;
                    }
                }
                self.emit_literal(*value, "rax");
                self.store_slot(slot, "rax", homes);
            }
            Expr::Name { slot: source, .. } => {
                if let Some(home) = home_for(slot, homes) {
                    self.load_slot(*source, home, homes);
                } else {
                    self.load_slot(*source, "rax", homes);
                    self.store_slot(slot, "rax", homes);
                }
            }
            Expr::Parens { inner, .. } => self.emit_value(slot, inner, homes),
            Expr::ArrayFill { value, count, .. } => {
                if let Expr::IntLiteral { value: fill, .. } = &**value {
                    let loop_label = self.fresh("array_fill");
                    self.assembler.mov_imm64("rdx", *count as i64);
                    self.assembler.mov_imm64("rax", *fill as i64);
                    let base = crate::codegen::array_element_base(slot, *count as i64);
                    self.assembler.lea_rbp("rcx", base);
                    self.assembler.label(&loop_label);
                    self.assembler.mov_store_reg("rcx", "rax");
                    self.assembler.add_imm("rcx", 8);
                    self.assembler.sub_imm("rdx", 1);
                    self.assembler.jcc("nz", &loop_label);
                } else {
                    for index in 0..*count {
                        self.emit_expression(value, homes);
                        self.assembler.mov_store_rbp(
                            crate::codegen::slot_offset(slot + *count as i64 - 1 - index as i64),
                            "rax");
                    }
                }
            }
            Expr::ArrayLiteral { elements, .. } => {
                let fill = if elements.len() > crate::codegen::ARRAY_UNROLL_LIMIT {
                    match elements.first() {
                        Some(Expr::IntLiteral { value, .. })
                            if elements.iter().all(|element| matches!(element,
                                Expr::IntLiteral { value: found, .. } if found == value)) =>
                        {
                            Some(*value)
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(value) = fill {
                    let loop_label = self.fresh("array_fill");
                    self.assembler.mov_imm64("rdx", elements.len() as i64);
                    self.assembler.mov_imm64("rax", value as i64);
                    let base = crate::codegen::array_element_base(slot, elements.len() as i64);
                    self.assembler.lea_rbp("rcx", base);
                    self.assembler.label(&loop_label);
                    self.assembler.mov_store_reg("rcx", "rax");
                    self.assembler.add_imm("rcx", 8);
                    self.assembler.sub_imm("rdx", 1);
                    self.assembler.jcc("nz", &loop_label);
                } else {
                    for (index, element) in elements.iter().enumerate() {
                        self.emit_expression(element, homes);
                        self.assembler.mov_store_rbp(
                            crate::codegen::slot_offset(
                                slot + elements.len() as i64 - 1 - index as i64),
                            "rax");
                    }
                }
            }
            Expr::Binary { op, children, .. }
                if { let crate::syntax::ExprPair { left, right } = &**children;
                         op == "+" && matches!(left.as_ref(), Expr::Name { slot: src, .. } if *src == slot)
                         && matches!(right.as_ref(), Expr::IntLiteral { .. }) }
            =>
            {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                let Expr::IntLiteral { value, .. } = right.as_ref() else { unreachable!() };
                if *value >= -0x80000000 && *value <= 0x7FFFFFFF {
                    if let Some(home) = home_for(slot, homes) {
                        self.assembler.add_imm(home, *value as i64);
                        return;
                    }
                }
                if let Some(home) = home_for(slot, homes) {
                    self.emit_literal(*value, "rax");
                    self.assembler.binary(0x01, home, "rax");
                } else {
                    self.load_slot(slot, "rax", homes);
                    self.emit_literal(*value, "rcx");
                    self.assembler.binary(0x01, "rax", "rcx");
                    self.store_slot(slot, "rax", homes);
                }
            }
            Expr::Binary { op, children, .. }
                if { let crate::syntax::ExprPair { left, right } = &**children;
                         op == "+" && matches!(left.as_ref(), Expr::Name { slot: src, .. } if *src == slot)
                         && matches!(right.as_ref(), Expr::Index { .. }) }
            =>
            {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                let Expr::Index { slot: array_slot, size, index, .. } = right.as_ref()
                    else { unreachable!() };
                let home = home_for(slot, homes);
                if let Some(home) = home {
                    if self.emit_index_load(index, *array_slot, *size, homes) {
                        self.assembler.binary(0x01, home, "rax");
                        return;
                    }
                }
            }
            Expr::Binary { op, children, .. }
                if { let crate::syntax::ExprPair { left, right } = &**children;
                         op == "+" && matches!(right.as_ref(), Expr::Name { slot: src, .. } if *src == slot)
                         && matches!(left.as_ref(), Expr::Index { .. }) }
            =>
            {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                let Expr::Index { slot: array_slot, size, index, .. } = left.as_ref()
                    else { unreachable!() };
                let home = home_for(slot, homes);
                if let Some(home) = home {
                    if self.emit_index_load(index, *array_slot, *size, homes) {
                        self.assembler.binary(0x01, home, "rax");
                        return;
                    }
                }
            }
            other => {
                if let Some(home) = home_for(slot, homes) {
                    if self.try_emit_binary_into(other, home, homes) {
                        return;
                    }
                }
                // The flag belongs to this assignment alone: inside an inlined copy the
                // enclosing call's flag is already set, and reading it here dropped the
                // store of every inner assignment (ADR-223).
                let saved_copy_home = self.copy_home.take();
                let saved_used = std::mem::replace(&mut self.copy_home_used, false);
                if matches!(other, Expr::Call { .. }) {
                    self.copy_home = home_for(slot, homes).map(str::to_string);
                }
                self.emit_expression(other, homes);
                let used = self.copy_home_used;
                self.copy_home = saved_copy_home;
                self.copy_home_used = saved_used;
                if !used {
                    self.store_slot(slot, "rax", homes);
                }
            }
        }
    }

    fn emit_statement(&mut self, statement: &Stmt, tail: bool, homes: &[(i64, &str)]) {
        // The while body's element carry lives only for the FIRST statement:
        // anything else may clobber rax, so every statement emission takes
        // the carry and a statement that cannot use it simply drops it.
        let carried = self.rax_carries.take();
        match statement {
            Stmt::Return { value, .. } => {
                // Inside a copy whose result goes to a destination home, an early return
                // must write that home too, not only rax. A float function returns
                // through xmm0; its copies never take the home path.
                if self.current_return_aggregate > 0 {
                    self.emit_aggregate_return(value, homes);
                } else if self.current_return_slice {
                    self.emit_slice_value(value, homes);
                } else if self.current_return_float {
                    self.emit_float_expr(value, homes);
                } else if let Some(destination) = self.copy_return.clone() {
                    self.emit_into(value, &destination, homes);
                } else {
                    self.emit_expression(value, homes);
                }
                if !tail {
                    self.assembler.jmp(&self.epilogue);
                }
            }
            Stmt::ExprStmt { expression, .. } => self.emit_expression(expression, homes),
            // An enum value is one tag slot plus the widest payload (ADR-393).
            Stmt::Let { slot, type_name, value, .. }
                if self.enum_first.allows(type_name)
                    && self.enum_slots.contains_key(type_name) => {
                let slots = self.enum_slots[type_name];
                match value {
                    Expr::EnumLiteral { tag, arguments, .. } => {
                        self.assembler.mov_imm64("rax", *tag as i64);
                        self.store_slot(*slot, "rax", homes);
                        for (index, argument) in arguments.iter().enumerate() {
                            self.emit_expression(argument, homes);
                            self.store_slot(*slot + 1 + index as i64, "rax", homes);
                        }
                    }
                    Expr::Name { slot: source, .. } => {
                        for index in 0..slots as i64 {
                            self.load_slot(*source + index, "rax", homes);
                            self.store_slot(*slot + index, "rax", homes);
                        }
                    }
                    Expr::Call { .. } => {
                        self.emit_expression(value, homes);
                        for index in 0..slots as i64 {
                            let register = crate::codegen::RETURN_REGISTERS[index as usize];
                            self.store_slot(*slot + index, register, homes);
                        }
                    }
                    _ => {}
                }
            }
            // `match`: compare the tag in order; the last arm is the fallthrough.
            Stmt::Match { scrutinee: _, arms, tag_slot, .. } => {
                let end = self.fresh("match.end");
                let labels: Vec<std::rc::Rc<str>> = arms.iter().map(|_| self.fresh("match.arm")).collect();
                self.load_slot(*tag_slot, "rax", homes);
                for (index, arm) in arms.iter().enumerate().take(arms.len().saturating_sub(1)) {
                    self.assembler.mov_imm32("rcx", arm.tag as i64);
                    self.assembler.cmp_reg_reg("rax", "rcx");
                    self.assembler.jcc("e", &labels[index]);
                }
                // No compare matched: the value is the last variant, so jump over
                // the earlier arm labels instead of falling into the first body.
                if let Some(last) = labels.last() {
                    self.assembler.jmp(last);
                }
                for (index, arm) in arms.iter().enumerate() {
                    self.assembler.label(&labels[index]);
                    // Payload bindings are copies, so an arm may reassign the
                    // scrutinee without changing what its names mean.
                    for (position, binding_slot) in arm.offsets.iter().enumerate() {
                        self.load_slot(*tag_slot + 1 + position as i64, "rax", homes);
                        self.store_slot(*binding_slot, "rax", homes);
                    }
                    self.emit_block(&arm.body, false, homes);
                    self.assembler.jmp(&end);
                }
                    self.assembler.label(&end);
            }            // A struct binding reserves its whole slot run; the literal stores
            // each argument into its field slot and a name copies the run (ADR-392).
            Stmt::Let { slot, type_name, value, .. }
                if self.struct_first.allows(type_name)
                    && self.struct_slots.contains_key(type_name) => {
                let count = self.struct_slots[type_name];
                match value {
                    Expr::StructLiteral { arguments, .. } => {
                        for (index, argument) in arguments.iter().enumerate() {
                            self.emit_expression(argument, homes);
                            self.store_slot(*slot + index as i64, "rax", homes);
                        }
                    }
                    Expr::Name { slot: source, .. } => {
                        for index in 0..count as i64 {
                            self.load_slot(*source + index, "rax", homes);
                            self.store_slot(*slot + index, "rax", homes);
                        }
                    }
                    Expr::Call { .. } => {
                        self.emit_expression(value, homes);
                        for index in 0..count as i64 {
                            let register = crate::codegen::RETURN_REGISTERS[index as usize];
                            self.store_slot(*slot + index, register, homes);
                        }
                    }
                    _ => {}
                }
            }
            // A whole-aggregate assignment copies the run: a call delivers the
            // words in the return registers, a binding copies its slots (ADR-400).
            Stmt::Assign { slot, aggregate, value, .. } if *aggregate > 0 => {
                match value {
                    Expr::Call { .. } => {
                        self.emit_expression(value, homes);
                        for index in 0..*aggregate as i64 {
                            let register = crate::codegen::RETURN_REGISTERS[index as usize];
                            self.store_slot(*slot + index, register, homes);
                        }
                    }
                    Expr::Name { slot: source, .. } => {
                        for index in 0..*aggregate as i64 {
                            self.load_slot(*source + index, "rax", homes);
                            self.store_slot(*slot + index, "rax", homes);
                        }
                    }
                    _ => {}
                }
            }            // A field store resolves to the field's absolute slot in sema.
            Stmt::Assign { slot, field: Some(_), value, .. } => {
                self.emit_value(*slot, value, homes);
            }            Stmt::Let { slot, type_name, value, .. } if type_name.starts_with("[]") => {
                match value {
                    Expr::StrLiteral { bytes: true, text, .. } => {
                        let label = self.bytes_label(text);
                        self.assembler.lea_rip("rax", &label);
                        self.store_slot(*slot, "rax", homes);
                        self.assembler.mov_imm64("rcx", text.len() as i64);
                        self.store_slot(*slot + 1, "rcx", homes);
                    }
                    Expr::Name { slot: source, .. } => {
                        self.load_slot(*source, "rax", homes);
                        self.store_slot(*slot, "rax", homes);
                        self.load_slot(*source + 1, "rcx", homes);
                        self.store_slot(*slot + 1, "rcx", homes);
                    }
                    Expr::Call { .. } => {
                        self.emit_expression(value, homes);
                        self.store_slot(*slot, "rax", homes);
                        self.store_slot(*slot + 1, "rdx", homes);
                    }
                    Expr::Index { operand, slice_all: true, slot: source, size, .. } => {
                        if *source < 0 {
                            // A constant table lives in `.rodata`; its address is
                            // the slice's data word (ADR-397).
                            if let Expr::Name { name, .. } = operand.as_ref() {
                                let label = self.table_label(name);
                                self.assembler.lea_rip("rax", &label);
                            }
                        } else if self.ref_arrays.iter().any(|(base, _)| base == source) {
                            self.load_slot(*source, "rax", homes);
                        } else {
                            self.assembler.lea_rbp("rax", self.array_base_disp(*source, *size));
                        }
                        self.store_slot(*slot, "rax", homes);
                        self.assembler.mov_imm64("rcx", *size as i64);
                        self.store_slot(*slot + 1, "rcx", homes);
                    }
                    _ => {}
                }
            }
            Stmt::Let { slot, value, array_size: Some(size), type_name, .. }
                if compact_width(type_name) > 0 =>
            {
                self.emit_compact_array_init(*slot, *size, compact_width(type_name), value, homes);
            }
            Stmt::Assign { slot, value, index: Some(index), array_size: Some(size),
                           elem_size, .. } if *elem_size < 8 =>
            {
                let width = if *elem_size == 1 { 1 } else { 2 };
                self.emit_compact_index_store(*slot, *size, width, index, value, homes);
            }
            // An f64 element store: the index parks on the stack across the
            // value's evaluation (float lowering may call, and a call clobbers
            // every argument register), then movsd stores through the element
            // address - the frame for a local array, the base slot's pointer
            // for a reference array.
            Stmt::Assign { slot, value, index: Some(index), array_size: Some(size), float: true, .. } => {
                self.emit_expression(index, homes);
                self.assembler.push("rax");
                self.depth += 8;
                self.emit_float_expr_into(value, "xmm0", homes);
                self.assembler.pop("rax");
                self.depth -= 8;
                if self.ref_arrays.iter().any(|(base, _)| *base == *slot) {
                    self.load_slot(*slot, "rdx", homes);
                    self.assembler.movsd_store_indexed("rdx", "rax", 3, 0, "xmm0");
                } else {
                    self.assembler.movsd_store_indexed(
                        "rbp", "rax", 3,
                        crate::codegen::array_element_base(*slot, *size as i64), "xmm0");
                }
            }
            // Both register-home shortcuts below fall through to the general element
            // store when their operands are not in homes; storing through the array's
            // base slot instead would drop the index (ADR-223).
            Stmt::Assign { slot, value, index: Some(index), array_size: Some(size), .. }
                if register_store(index, value, homes).is_some()
                    && !self.ref_arrays.iter().any(|(s, _)| *s == *slot) =>
            {
                let (index_home, value_home) = register_store(index, value, homes).unwrap();
                let displacement = crate::codegen::array_element_base(*slot, *size as i64);
                self.assembler.mov_store_indexed("rbp", index_home, 3, displacement, value_home);
            }
            Stmt::Assign { slot, value, index: Some(index), array_size: Some(size), .. }
                if immediate_store(index, value, homes).is_some()
                    && !self.ref_arrays.iter().any(|(s, _)| *s == *slot) =>
            {
                let (index_home, number) = immediate_store(index, value, homes).unwrap();
                let displacement = crate::codegen::array_element_base(*slot, *size as i64);
                self.assembler.mov_store_indexed_imm("rbp", index_home, 3, displacement, number);
            }
            Stmt::Assign { slot, value, index: Some(index), array_size: Some(size), .. } => {
                // Any other element store: `a[e] = value`. The index is settled first so
                // a value that reads the array or calls cannot disturb it, then the value
                // is evaluated into rax and stored through the element address.
                let displacement = crate::codegen::array_element_base(*slot, *size as i64);
                // The while body's element carry: when rax provably holds the
                // value element on entry, the value load is redundant. The
                // anchor must not have touched rax on the way (home, constant
                // or the lea fast path only).
                let carried = carried.filter(|(array_slot, index_slot)| {
                    let carried = match crate::optimize::peel_parens(Some(value)).unwrap() {
                        Expr::Index { slot: value_slot, index: value_index,
                                      float: false, .. } if value_slot == array_slot => {
                            matches!(
                                crate::optimize::peel_parens(Some(value_index)).unwrap(),
                                Expr::Name { slot: value_index_slot, .. }
                                    if value_index_slot == index_slot)
                        }
                        _ => false,
                    };
                    // The anchor emissions before the value load: a home or
                    // constant emits nothing; a register anchor is rax-safe
                    // only through emit_into's lea fast path, which fires
                    // exactly for name-in-home +/- an in-range literal.
                    carried && match crate::optimize::peel_parens(Some(index)).unwrap() {
                        Expr::Name { slot: anchor_slot, .. } =>
                            home_for(*anchor_slot, homes).is_some(),
                        Expr::IntLiteral { .. } => true,
                        Expr::Binary { op, children, .. } if op.as_str() == "+"
                            || op.as_str() == "-" => {
                            let (target, amount) =
                                match (children.left.as_ref(), children.right.as_ref()) {
                                    (_, Expr::IntLiteral { value, .. }) =>
                                        (children.left.as_ref(), *value),
                                    (Expr::IntLiteral { value, .. }, _)
                                        if op.as_str() == "+" =>
                                        (children.right.as_ref(), *value),
                                    _ => return false,
                                };
                            let effective = if op.as_str() == "-" { -amount } else { amount };
                            let Expr::Name { slot: anchor_slot, .. } =
                                crate::optimize::peel_parens(Some(target)).unwrap()
                            else {
                                return false;
                            };
                            effective >= -0x80000000 && effective < 0x80000000
                                && home_for(*anchor_slot, homes).is_some()
                        }
                        _ => false,
                    }
                });
                enum Anchor<'a> { Home(&'a str), Constant(i128), Register(&'a str), Pushed }
                let anchor = match crate::optimize::peel_parens(Some(index)).unwrap() {
                    Expr::Name { slot: index_slot, .. }
                        if home_for(*index_slot, homes).is_some() =>
                    {
                        Anchor::Home(home_for(*index_slot, homes).unwrap())
                    }
                    Expr::IntLiteral { value, .. } => Anchor::Constant(*value),
                    other => {
                        // The index can live in rcx across the value's
                        // evaluation when that evaluation never writes rcx;
                        // otherwise it parks on the stack.
                        if !self.uses_rcx(value, homes) {
                            self.emit_into(other, "rcx", homes);
                            Anchor::Register("rcx")
                        } else {
                            self.emit_into(other, "rax", homes);
                            self.assembler.push("rax");
                            self.depth += 8;
                            Anchor::Pushed
                        }
                    }
                };
                if carried.is_some() {
                    // The guard's fall-through and the latch's back-edge both
                    // loaded this element into rax last: nothing runs between
                    // but the anchor's rax-safe emission, so reload nothing.
                } else {
                    self.emit_expression(value, homes);
                }
                if self.ref_arrays.iter().any(|(s, _)| *s == *slot) {
                    // A reference-array store: the base is the pointer its
                    // slot holds - used directly from its home when it has
                    // one (the value's evaluation cannot write a callee-saved
                    // home), loaded into rdx otherwise.
                    let base = home_for(*slot, homes);
                    match anchor {
                        Anchor::Home(index_home) => {
                            if let Some(base) = base {
                                self.assembler.mov_store_indexed(base, index_home, 3, 0, "rax");
                            } else {
                                self.load_slot(*slot, "rdx", homes);
                                self.assembler.mov_store_indexed("rdx", index_home, 3, 0, "rax");
                            }
                        }
                        Anchor::Constant(constant) => {
                            if let Some(base) = base {
                                self.assembler.lea_imm("rdx", base, 8 * constant as i64);
                            } else {
                                self.load_slot(*slot, "rdx", homes);
                                self.assembler.lea_imm("rdx", "rdx", 8 * constant as i64);
                            }
                            self.assembler.mov_store_reg("rdx", "rax");
                        }
                        Anchor::Register(register) => {
                            if let Some(base) = base {
                                self.assembler.mov_store_indexed(base, register, 3, 0, "rax");
                            } else {
                                self.load_slot(*slot, "rdx", homes);
                                self.assembler.mov_store_indexed("rdx", register, 3, 0, "rax");
                            }
                        }
                        Anchor::Pushed => {
                            self.assembler.pop("rcx");
                            self.depth -= 8;
                            if let Some(base) = base {
                                self.assembler.mov_store_indexed(base, "rcx", 3, 0, "rax");
                            } else {
                                self.load_slot(*slot, "rdx", homes);
                                self.assembler.mov_store_indexed("rdx", "rcx", 3, 0, "rax");
                            }
                        }
                    }
                } else {
                match anchor {
                    Anchor::Home(index_home) => self.assembler.mov_store_indexed(
                        "rbp", index_home, 3, displacement, "rax"),
                    Anchor::Constant(constant) => {
                        let offset = displacement + 8 * constant as i64;
                        self.assembler.binary_store_rbp(0x89, offset, "rax");
                    }
                    Anchor::Register(register) => self.assembler.mov_store_indexed(
                        "rbp", register, 3, displacement, "rax"),
                    Anchor::Pushed => {
                        self.assembler.pop("rcx");
                        self.depth -= 8;
                        self.assembler.mov_store_indexed("rbp", "rcx", 3, displacement, "rax");
                    }
                }
                }
            }
            Stmt::Let { slot, value, .. } | Stmt::Assign { slot, value, .. } => {
                if self.float_slots.contains(slot) {
                    // The float fast path: no integer fold; the value lands in
                    // the slot's xmm home, or in xmm0 + the frame store.
                    self.emit_float_assignment(*slot, value, homes);
                } else if !self.try_fold_frame_update(*slot, value, homes) {
                    self.emit_value(*slot, value, homes);
                }
            }
            Stmt::Block(block) => {
                for (index, inner) in block.statements.iter().enumerate() {
                    self.emit_statement(inner, tail && index + 1 == block.statements.len(), homes);
                }
            }
            Stmt::If { condition, then_block, else_block, .. } => {
                if else_block.is_none() && then_block.statements.len() == 1 {
                    let target = match &then_block.statements[0] {
                        Stmt::Break { .. } => self.break_targets.last(),
                        Stmt::Continue { .. } => self.continue_targets.last(),
                        _ => None,
                    };
                    if let Some(target) = target.cloned() {
                        self.emit_condition_polarity(condition, &target, homes, true);
                        return;
                    }
                }
                if !self.try_emit_select_if(condition, then_block, else_block.as_deref(), homes)
                    && !self.try_emit_cmov_swap(condition, then_block,
                                                else_block.as_deref(), homes) {
                    self.emit_if(condition, then_block, else_block.as_deref(), tail, homes);
                }
            }
            Stmt::While { condition, body, countdown, .. } => {
                let plan = self.hoist_plans.get(&(statement as *const Stmt as usize)).cloned();
                let saved = self.hoist_imm.clone();
                if let Some(plan) = plan {
                    for (value, home) in &plan {
                        self.assembler.mov_imm64(home, *value as i64);
                    }
                    for (value, home) in &plan {
                        self.hoist_imm.insert(*value, home.clone());
                    }
                }
                let float_plan = self.float_hoist_plans
                    .get(&(statement as *const Stmt as usize)).cloned();
                let float_saved = self.float_hoist_imm.clone();
                if let Some(float_plan) = float_plan {
                    for (bits, home) in &float_plan {
                        let label = self.float_label(f64::from_bits(*bits));
                        self.assembler.movsd_load_rip(home, &label);
                    }
                    for (bits, home) in &float_plan {
                        self.float_hoist_imm.insert(*bits, home.clone());
                    }
                }
                if !self.try_emit_rmw_vector(condition, body, homes)
                    && !self.try_emit_stdin_scan(condition, body, homes)
                    && !self.try_emit_halving_loop(condition, body, homes) {
                    self.emit_while(condition, body, *countdown, homes);
                }
                self.hoist_imm = saved;
                self.float_hoist_imm = float_saved;
            }
            Stmt::Break { .. } => {
                if let Some(target) = self.break_targets.last().cloned() {
                    self.assembler.jmp(&target);
                }
            }
            Stmt::Continue { .. } => {
                if let Some(target) = self.continue_targets.last().cloned() {
                    self.assembler.jmp(&target);
                }
            }
            // Wider shapes are added in later slices; refusing beats emitting wrong bytes.
            Stmt::For { .. } => {}
        }
    }

    fn emit_block(&mut self, block: &crate::syntax::Block, tail: bool, homes: &[(i64, &str)]) {
        let statements = &block.statements;
        let mut index = 0;
        while index < statements.len() {
            let fused = if index + 1 < statements.len() {
                let hex_arg = match &statements[index] {
                    Stmt::ExprStmt { expression: Expr::Call { name, arguments, .. }, .. }
                        if name == "print_hex" && arguments.len() == 1 => Some(&arguments[0]),
                    _ => None,
                };
                hex_arg.filter(|_| match &statements[index + 1] {
                    Stmt::ExprStmt { expression: Expr::Call { name, arguments, .. }, .. } =>
                        name == "print_char" && arguments.len() == 1
                            && matches!(&arguments[0],
                                Expr::IntLiteral { value, .. } if *value == 10),
                    _ => false,
                })
            } else {
                None
            };
            if let Some(argument) = fused {
                self.emit_expression(argument, homes);
                self.assembler.push("rax");
                self.depth += 8;
                self.call_site(crate::runtime::PRINT_HEX_LINE_LABEL);
                self.depth -= 8;
                self.assembler.pop("rax");
                index += 2;
                continue;
            }
            if index + 1 < statements.len()
                && self.try_emit_packed_float_pair(
                    &statements[index], &statements[index + 1], homes)
            {
                index += 2;
                continue;
            }
            self.emit_statement(&statements[index], tail && index + 1 == statements.len(), homes);
            index += 1;
        }
    }

    /// Lower two adjacent f64 element stores into one packed-double
    /// sequence when they write consecutive elements of the same local
    /// array through the same induction variable with parallel values:
    /// `a[i] = l op r` then `a[i+1] = l' op' r'` (same op; each operand
    /// pair is the same scalar, the same literal, or element reads of one
    /// array at i and i+1). Every packed read precedes the single packed
    /// write and no read position equals a write position, so the fusion
    /// is exact even when the arrays alias. Answers false when anything
    /// about the shape does not match; the scalar pair lowering runs.
    fn try_emit_packed_float_pair(&mut self, first: &Stmt, second: &Stmt,
                                  homes: &[(i64, &str)]) -> bool {
        use crate::syntax::ExprPair;
        let Stmt::Assign { slot: target_a, value: value_a,
                           index: Some(index_a), array_size: Some(size_a),
                           float: true, .. } = first else { return false };
        let Stmt::Assign { slot: target_b, value: value_b,
                           index: Some(index_b), array_size: Some(size_b),
                           float: true, .. } = second else { return false };
        if target_a != target_b || size_a != size_b
            || self.ref_arrays.iter().any(|(base, _)| *base == *target_a) {
            return false;
        }
        // The induction variable: the first store indexes it plainly, the
        // second as `i + 1` - the shape the counted-loop duplication's
        // rewritten copies carry.
        let Expr::Name { slot: i_slot, .. } =
            crate::optimize::peel_parens(Some(index_a)).unwrap() else { return false };
        let Expr::Binary { op, children, .. } =
            crate::optimize::peel_parens(Some(index_b)).unwrap() else { return false };
        if op.as_str() != "+" { return false; }
        let ExprPair { left: step_name, right: step_amount } = &**children;
        let matches_step = matches!(
            (crate::optimize::peel_parens(Some(step_name)).unwrap(),
             crate::optimize::peel_parens(Some(step_amount)).unwrap()),
            (Expr::Name { slot: found, .. }, Expr::IntLiteral { value: 1, .. })
                if *found == *i_slot);
        if !matches_step { return false; }
        let Some(plan) = self.packed_pair_plan(value_a, value_b, *i_slot)
            else { return false };
        // One address for the whole pair: element i occupies [i*8,
        // i*8+8), exactly the 16 bytes movupd moves.
        let index_home = match home_for(*i_slot, homes) {
            Some(home) => home,
            None => {
                self.load_slot(*i_slot, "rax", homes);
                "rax"
            }
        };
        self.emit_packed_operand(&plan.left, "xmm0", index_home, homes);
        self.emit_packed_operand(&plan.right, "xmm1", index_home, homes);
        self.assembler.packed_arith(plan.opcode, "xmm0", "xmm1");
        let displacement = crate::codegen::array_element_base(*target_a, *size_a as i64);
        self.assembler.movupd_store_sib("rbp", index_home, 3, displacement, "xmm0");
        true
    }

    /// Match two f64 store values as parallel lanes: same opcode, each
    /// operand pair either the same scalar, the same literal, or element
    /// reads of one array at the induction variable i (first value) and
    /// i+1 (second value). Answers the packed opcode and the lane plans.
    fn packed_pair_plan(&self, first: &Expr, second: &Expr, i_slot: i64)
            -> Option<PackedPairPlan> {
        let Expr::FBinary { op, children: pair_a, .. } =
            crate::optimize::peel_parens(Some(first)).unwrap() else { return None };
        let Expr::FBinary { op: op_b, children: pair_b, .. } =
            crate::optimize::peel_parens(Some(second)).unwrap() else { return None };
        if op.as_str() != op_b.as_str() { return None; }
        let opcode = match op.as_str() {
            "+" => 0x58, "*" => 0x59, "-" => 0x5C, "/" => 0x5E, _ => return None,
        };
        let crate::syntax::ExprPair { left: left_a, right: right_a } = &**pair_a;
        let crate::syntax::ExprPair { left: left_b, right: right_b } = &**pair_b;
        let left = self.packed_operand_plan(left_a, left_b, i_slot)?;
        let right = self.packed_operand_plan(right_a, right_b, i_slot)?;
        Some(PackedPairPlan { opcode, left, right })
    }

    /// One operand's lane plan: the same scalar or literal in both lanes,
    /// or one array read at i and at i+1.
    fn packed_operand_plan(&self, lane_i: &Expr, lane_next: &Expr, i_slot: i64)
            -> Option<PackedOperand> {
        let a = crate::optimize::peel_parens(Some(lane_i)).unwrap();
        let b = crate::optimize::peel_parens(Some(lane_next)).unwrap();
        match (a, b) {
            (Expr::Name { slot: first, .. }, Expr::Name { slot: second, .. })
                if first == second =>
                Some(PackedOperand::Scalar { slot: *first }),
            (Expr::FLit { value: first, .. }, Expr::FLit { value: second, .. })
                if first.to_bits() == second.to_bits() =>
                Some(PackedOperand::Literal { value: *first }),
            (Expr::Index { slot: first, size: first_size, index: index_a, .. },
             Expr::Index { slot: second, size: second_size, index: index_b, .. })
                if first == second && first_size == second_size
                && is_plain_i(index_a, i_slot) && is_stepped_i(index_b, i_slot) =>
                Some(PackedOperand::Elements {
                    slot: *first, size: *first_size,
                    reference: self.ref_arrays.iter().any(|(base, _)| *base == *first),
                }),
            _ => None,
        }
    }

    /// One packed operand pair: how the `i` and `i+1` lanes of one
    /// operand read.
    fn emit_packed_operand(&mut self, operand: &PackedOperand, destination: &str,
                           index_home: &str, homes: &[(i64, &str)]) {
        match operand {
            PackedOperand::Elements { slot, size, reference } => {
                if *reference {
                    self.load_slot(*slot, "rdx", homes);
                    self.assembler.movupd_load_sib(destination, "rdx", index_home, 3, 0);
                } else {
                    let displacement = crate::codegen::array_element_base(*slot, *size as i64);
                    self.assembler.movupd_load_sib(destination, "rbp", index_home, 3,
                                                   displacement);
                }
            }
            PackedOperand::Scalar { slot } => {
                // One scalar in both lanes: load it once, then broadcast.
                if let Some(home) = self.float_homes.iter()
                    .find(|(found, _)| found == slot)
                    .map(|(_, register)| *register)
                {
                    self.assembler.movapd_reg(destination, home);
                } else {
                    self.assembler.movsd_load_rbp(
                        destination, crate::codegen::slot_offset(*slot));
                }
                self.assembler.unpcklpd(destination, destination);
            }
            PackedOperand::Literal { value } => {
                // A hoisted loop constant already lives in a register;
                // the `.rodata` load is the fallback. Either way the
                // broadcast fills both lanes from the low double.
                if let Some(home) = self.float_hoist_imm.get(&value.to_bits()).cloned() {
                    self.assembler.movapd_reg(destination, &home);
                } else {
                    let label = self.float_label(*value);
                    self.assembler.movsd_load_rip(destination, &label);
                }
                self.assembler.unpcklpd(destination, destination);
            }
        }
    }


    /// Lower `while i < N { a[i] = a[i] + r; i = i + 1; }` with two SSE2 lanes.
    /// Emit a fused odd-pair Collatz loop as one unconditional half-step.
    fn try_emit_halving_loop(&mut self, condition: &Expr, body: &crate::syntax::Block,
                             homes: &[(i64, &str)]) -> bool {
        if body.statements.len() != 1 {
            return false;
        }
        let Stmt::If { condition: test, then_block: then_body,
                       else_block: else_body, .. } = &body.statements[0]
            else { return false };
        let Some(else_body) = else_body.as_deref() else { return false };
        let Expr::Binary {op, children, ..} =
            crate::optimize::peel_parens(Some(condition)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if op != ">" && op != ">=" {
            return false;
        }
        let Expr::IntLiteral { value: bound, .. } =
            crate::optimize::peel_parens(Some(right)).unwrap() else { return false };
        if if op == ">" { *bound < 0 } else { *bound < 1 } {
            return false;
        }
        let Some(k_slot) = expr_slot(left) else { return false };
        let Expr::Binary {op: test_op, children, ..} =
            crate::optimize::peel_parens(Some(test)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: parity, right: zero } = &**children;
        if test_op != "==" && test_op != "!=" {
            return false;
        }
        if !matches!(crate::optimize::peel_parens(Some(zero)).unwrap(),
            Expr::IntLiteral { value, .. } if *value == 0) {
            return false;
        }
        let Expr::Binary {op: mod_op, children, ..} =
            crate::optimize::peel_parens(Some(parity)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: modulo_slot, right: divisor } = &**children;
        if mod_op != "%" || expr_slot(modulo_slot) != Some(k_slot) {
            return false;
        }
        if !matches!(crate::optimize::peel_parens(Some(divisor)).unwrap(),
            Expr::IntLiteral { value, .. } if *value == 2) {
            return false;
        }
        let (even, odd) = if test_op == "==" {
            (then_body, else_body)
        } else {
            (else_body, then_body)
        };
        if even.statements.len() != 2 || odd.statements.len() != 2 {
            return false;
        }
        let Stmt::Assign { slot: even_slot, value: even_value, .. } = &even.statements[0]
            else { return false };
        if *even_slot != k_slot {
            return false;
        }
        let Expr::Binary {op: division, children, ..} =
            crate::optimize::peel_parens(Some(&even_value)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: dividend, right: divisor_two } = &**children;
        if division != "/" || expr_slot(dividend) != Some(k_slot) {
            return false;
        }
        if !matches!(crate::optimize::peel_parens(Some(divisor_two)).unwrap(),
            Expr::IntLiteral { value, .. } if *value == 2) {
            return false;
        }
        let Stmt::Assign { slot: odd_slot, value: odd_value, .. } = &odd.statements[0]
            else { return false };
        if *odd_slot != k_slot {
            return false;
        }
        let Expr::Binary {op: fused_div, children, ..} =
            crate::optimize::peel_parens(Some(&odd_value)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: sum, right: fused_two } = &**children;
        if fused_div != "/" {
            return false;
        }
        if !matches!(crate::optimize::peel_parens(Some(fused_two)).unwrap(),
            Expr::IntLiteral { value, .. } if *value == 2) {
            return false;
        }
        let Some((operand, scale_log2, addend)) = scaled_sum_terms(sum) else { return false };
        if operand != k_slot || !matches!(scale_log2, 1 | 2 | 3) {
            return false;
        }
        let multiplier = (1i128 << scale_log2) + 1;
        if addend % 2 == 0 || multiplier + addend < 4
            || (multiplier + addend) / 2 < -0x80000000
            || (multiplier + addend) / 2 > 0x7FFFFFFF {
            return false;
        }
        let Stmt::Assign { slot: step_slot, value: even_step, .. } = &even.statements[1]
            else { return false };
        let Stmt::Assign { slot: odd_step_slot, value: odd_step, .. } = &odd.statements[1]
            else { return false };
        if step_slot != odd_step_slot || *step_slot == k_slot {
            return false;
        }
        if !is_plus_step(&even_step, *step_slot, 1) || !is_plus_step(&odd_step, *step_slot, 2) {
            return false;
        }
        let (Some(k_home), Some(step_home)) =
            (home_for(k_slot, homes), home_for(*step_slot, homes)) else { return false };
        // The generic loop head reserves start/end before the body specialiser runs.
        let _ = self.fresh("while.start");
        let _ = self.fresh("while.end");
        let end = self.fresh("while.end");
        let top = self.fresh("while.half");
        let latch = self.fresh("while.latch");
        self.emit_condition_polarity(condition, &end, homes, false);
        let padding = (16 - self.assembler.here() % 16) % 16;
        if padding > 0 {
            self.assembler.nop_pad(padding);
        }
        self.assembler.label(&top);
        self.assembler.shift_imm(5, k_home, 1);
        self.assembler.lea_scale("rsi", k_home, k_home, scale_log2 as u8,
                                 ((multiplier + addend) / 2) as i64);
        self.assembler.cmov("c", k_home, "rsi");
        self.assembler.adc_imm(step_home, 1);
        self.assembler.label(&latch);
        self.emit_condition_polarity(condition, &top, homes, true);
        self.assembler.jmp(&end);
        self.assembler.label(&end);
        true
    }

    /// Rotate `while true { c = read_char(); if c < 0 break; total += c }`.
    fn try_emit_stdin_scan(&mut self, condition: &Expr, body: &crate::syntax::Block,
                           homes: &[(i64, &str)]) -> bool {
        if !matches!(condition, Expr::IntLiteral { value, .. } if *value != 0) {
            return false;
        }
        if body.statements.len() != 3 {
            return false;
        }
        let Stmt::Let { slot: read_slot, value: read_value, .. } = &body.statements[0]
            else { return false };
        if !matches!(read_value, Expr::Call { name, arguments, .. }
            if name == "read_char" && arguments.is_empty()) {
            return false;
        }
        let Stmt::If { condition: guard, then_block, else_block, .. } = &body.statements[1]
            else { return false };
        if else_block.is_some() || then_block.statements.len() != 1 {
            return false;
        }
        if !matches!(&then_block.statements[0], Stmt::Break { .. }) {
            return false;
        }
        let Expr::Binary {op, children, ..} =
            crate::optimize::peel_parens(Some(guard)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if op != "<" || expr_slot(left) != Some(*read_slot) {
            return false;
        }
        if !matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
            Expr::IntLiteral { value, .. } if *value == 0) {
            return false;
        }
        let Stmt::Assign { slot: total_slot, value: update, .. } = &body.statements[2]
            else { return false };
        let Expr::Binary {op: update_op, children, ..} = update else { return false };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if update_op != "+" {
            return false;
        }
        let pair = [expr_slot(left), expr_slot(right)];
        if !pair.contains(&Some(*total_slot)) || !pair.contains(&Some(*read_slot)) {
            return false;
        }
        let Some(total_home) = home_for(*total_slot, homes) else { return false };
        if total_home == "rax" || self.stdin_cursor.is_none() {
            return false;
        }
        let test = self.fresh("stdin_scan.test");
        let add = self.fresh("stdin_scan.add");
        let fetch = self.fresh("stdin_scan.fetch");
        let end = self.fresh("stdin_scan.end");
        self.assembler.jmp(&fetch);
        self.assembler.label(&add);
        self.assembler.binary(0x01, total_home, "rax");
        self.assembler.label(&fetch);
        if !self.emit_read_char_into(Some(&test)) {
            return false;
        }
        self.assembler.label(&test);
        self.assembler.cmp_imm("rax", 0);
        self.assembler.jcc("ge", &add);
        self.assembler.label(&end);
        true
    }

    fn try_emit_rmw_vector(&mut self, condition: &Expr, body: &crate::syntax::Block,
                           homes: &[(i64, &str)]) -> bool {
        let Expr::Binary {op, children, ..} = condition else { return false };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if op != "<" { return false; }
        let (index_slot, bound) = match (left.as_ref(), right.as_ref()) {
            (Expr::Name { slot, .. }, Expr::IntLiteral { value, .. }) => (*slot, *value),
            _ => return false,
        };
        if bound < 2 || bound % 2 != 0 || body.statements.len() != 2 { return false; }
        let Stmt::Assign { slot: store_slot, index: Some(store_index), value: store_value,
                           array_size, .. } = &body.statements[0] else { return false; };
        let Some(array_size) = array_size else { return false; };
        let Expr::Binary {op: add_op, children, ..} = store_value else {
            return false;
        };
            let crate::syntax::ExprPair { left: add_left, right: add_right } = &**children;
        if add_op != "+" { return false; }
        let element = match (add_left.as_ref(), add_right.as_ref()) {
            (Expr::Index { .. }, _) => Some(add_left.as_ref()),
            (_, Expr::Index { .. }) => Some(add_right.as_ref()),
            _ => None,
        };
        let Some(Expr::Index { operand, index, .. }) = element else { return false; };
        if !matches!(operand.as_ref(), Expr::Name { .. }) { return false; }
        if !matches!(index.as_ref(), Expr::Name { slot, .. } if *slot == index_slot) { return false; }
        if !matches!(&**store_index, Expr::Name { slot, .. } if *slot == index_slot) { return false; }
        let addend = if matches!(add_left.as_ref(), Expr::Index { .. }) {
            add_right.as_ref()
        } else {
            add_left.as_ref()
        };
        let Expr::Name { slot: addend_slot, .. } = addend else { return false; };
        if *addend_slot == index_slot { return false; }
        let Stmt::Assign { slot: step_slot, value: step_value, .. } = &body.statements[1] else {
            return false;
        };
        if *step_slot != index_slot { return false; }
        let Expr::Binary {op: step_op, children, ..} = step_value else {
            return false;
        };
            let crate::syntax::ExprPair { left: step_left, right: step_right } = &**children;
        if step_op != "+" { return false; }
        if !matches!(step_left.as_ref(), Expr::Name { slot, .. } if *slot == index_slot) { return false; }
        if !matches!(step_right.as_ref(), Expr::IntLiteral { value, .. } if *value == 1) { return false; }
        let (Some(index_home), Some(addend_home)) =
            (home_for(index_slot, homes), home_for(*addend_slot, homes)) else { return false };
        if index_home == addend_home { return false; }

        let start = self.fresh("vec_rmw.start");
        let end = self.fresh("vec_rmw.end");
        let wide_start = self.fresh("vec_rmw.wide");
        let wide_done = self.fresh("vec_rmw.wide.done");
        if self.ref_arrays.iter().any(|(s, _)| *s == *store_slot) {
            return false;
        }
        let displacement = crate::codegen::array_element_base(*store_slot, *array_size as i64);
        self.assembler.movq_from_reg("xmm1", addend_home);
        self.assembler.punpcklqdq("xmm1", "xmm1");
        // Four elements per iteration while at least four remain. The second
        // pair sits 16 bytes past the first; both use the same broadcast addend.
        self.assembler.label(&wide_start);
        self.assembler.cmp_imm(index_home, bound as i64 - 4);
        self.assembler.jcc("g", &wide_done);
        self.assembler.movdqu_load_indexed("xmm0", "rbp", index_home, 3, displacement);
        self.assembler.movdqu_load_indexed("xmm2", "rbp", index_home, 3, displacement + 16);
        self.assembler.paddq_reg("xmm0", "xmm1");
        self.assembler.paddq_reg("xmm2", "xmm1");
        self.assembler.movdqu_store_indexed("rbp", index_home, 3, displacement, "xmm0");
        self.assembler.movdqu_store_indexed("rbp", index_home, 3, displacement + 16, "xmm2");
        self.assembler.add_imm(index_home, 4);
        self.assembler.jmp(&wide_start);
        self.assembler.label(&wide_done);
        // Two-element pass for the remaining pair; the guard is `i <= bound - 2` so it
        // never reads past the bound however the loop's start lines up with its bound.
        self.assembler.label(&start);
        self.assembler.cmp_imm(index_home, bound as i64 - 2);
        self.assembler.jcc("g", &end);
        self.assembler.movdqu_load_indexed("xmm0", "rbp", index_home, 3, displacement);
        self.assembler.paddq_reg("xmm0", "xmm1");
        self.assembler.movdqu_store_indexed("rbp", index_home, 3, displacement, "xmm0");
        self.assembler.add_imm(index_home, 2);
        self.assembler.jmp(&start);
        self.assembler.label(&end);
        // A single scalar element when the pair passes leave one behind (an odd start or
        // an odd bound). At most one element can remain, so no loop is needed.
        self.assembler.cmp_imm(index_home, bound as i64);
        let scalar_done = self.fresh("vec_rmw.scalar.done");
        self.assembler.jcc("ge", &scalar_done);
        self.assembler.mov_load_indexed("rax", "rbp", index_home, 3, displacement);
        self.assembler.binary(0x01, "rax", addend_home);
        self.assembler.mov_store_indexed("rbp", index_home, 3, displacement, "rax");
        self.assembler.add_imm(index_home, 1);
        self.assembler.label(&scalar_done);
        true
    }

    fn emit_while(&mut self, condition: &Expr, body: &crate::syntax::Block,
                  countdown: bool, homes: &[(i64, &str)]) {
        let start = self.fresh("while.start");
        let end = self.fresh("while.end");
        self.emit_condition_polarity(condition, &end, homes, false);
        let pad = (16 - self.assembler.here() % 16) % 16;
        if pad > 0 {
            self.assembler.nop_pad(pad);
        }
        self.assembler.label(&start);
        if countdown {
            self.break_targets.push(end.clone());
            self.emit_block(body, false, homes);
            self.break_targets.pop();
            let counter = match crate::optimize::peel_parens(Some(condition)).unwrap() {
                Expr::Binary {children, ..} => {
                    let crate::syntax::ExprPair { left: left, right: right } = &**children;
                    expr_slot(left).or_else(|| expr_slot(right))
                }
                _ => None,
            };
            if let Some(slot) = counter {
                if let Some(home) = home_for(slot, homes) {
                    self.assembler.sub_imm(home, 1);
                } else {
                    self.load_slot(slot, "rax", homes);
                    self.assembler.sub_imm("rax", 1);
                    self.store_slot(slot, "rax", homes);
                }
            }
            self.assembler.jcc("nz", &start);
            self.assembler.label(&end);
            return;
        }
        let latch = self.fresh("while.latch");
        self.break_targets.push(end.clone());
        self.continue_targets.push(latch.clone());
        // Element carry: when the condition ends with an element-vs-name
        // compare, its element load is the last value-writing emission on
        // every path that reaches the body, so the body's first element
        // store of the same element reads rax instead of reloading.
        self.rax_carries = Self::index_carry_condition(condition, homes);
        self.emit_block(body, false, homes);
        self.rax_carries = None;
        self.break_targets.pop();
        self.continue_targets.pop();
        self.assembler.label(&latch);
        self.emit_condition_polarity(condition, &start, homes, true);
        self.assembler.label(&end);
    }

    /// The (array slot, index slot) a while condition's last conjunct loads
    /// into rax, when both loop-entry paths leave it there: an `&&` chain
    /// (or a bare comparison) ending with `a[j] <op> name-with-home`, the
    /// element load the final value-writing emission before the body. A
    /// short-circuit path that skips the load has the whole condition false
    /// and exits the loop, never reaching the body; the index must live in
    /// a home so its register survives from the condition to the store.
    fn index_carry_condition(condition: &Expr, homes: &[(i64, &str)]) -> Option<(i64, i64)> {
        let mut current = crate::optimize::peel_parens(Some(condition)).unwrap();
        loop {
            match current {
                Expr::Binary { op, children, .. } if op.as_str() == "&&" => {
                    current = crate::optimize::peel_parens(Some(&children.right)).unwrap();
                }
                _ => break,
            }
        }
        let Expr::Binary { op, children, .. } = current else {
return None;
        };
        match op.as_str() {
            ">" | "<" | ">=" | "<=" => {}
_ => return None,
        }
        // The element rides the left side: the comparison's general path
        // loads it into rax and keeps rax through the flag test. A literal
        // right side compares without materializing rax, so it never
        // carries.
        let left = crate::optimize::peel_parens(Some(&children.left)).unwrap();
        let right = crate::optimize::peel_parens(Some(&children.right)).unwrap();
        let Expr::Index { slot, index, float: false, .. } = left else {
            return None;
        };
        let Expr::Name { slot: index_slot, .. } =
            crate::optimize::peel_parens(Some(index)).unwrap()
else {
            return None;
        };
        home_for(*index_slot, homes)?;
        let Expr::Name { .. } = right else {
            return None;
        };
Some((*slot, *index_slot))
    }

    /// Emit a comparison that jumps to `target` when the relation holds.
    fn emit_condition(&mut self, expression: &Expr, target: &str, homes: &[(i64, &str)]) {
        self.emit_condition_polarity(expression, target, homes, true);
    }

    fn emit_condition_polarity(&mut self, expression: &Expr, target: &str, homes: &[(i64, &str)],
                               when_true: bool) {
        let peeled = crate::optimize::peel_parens(Some(expression)).unwrap();
        if let Expr::IntLiteral { value, .. } = peeled {
            // Any non-zero literal is true (SPEC Â§6.3), not only 1.
            if (*value != 0) == when_true {
                self.assembler.jmp(target);
            }
            return;
        }
        if let Expr::FBinary { op, children, .. } = peeled {
            let crate::syntax::ExprPair { left, right } = &**children;
            match op.as_str() {
                "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                    self.emit_float_compare_condition(
                        op.as_str(), left, right, target, homes, when_true);
                }
                other => panic!(
                    "float arithmetic '{other}' used as a condition; \
                     semantic analysis rejected it"
                ),
            }
            return;
        }
        let Expr::Binary {op, children, ..} = peeled else {
            self.emit_truth_test(peeled, target, homes, when_true);
            return;
        };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if op == "&&" || op == "||" {
            if op == "&&" {
                if when_true {
                    let skipped = self.fresh("and.short");
                    self.emit_condition_polarity(left, &skipped, homes, false);
                    self.emit_condition_polarity(right, target, homes, true);
                    self.assembler.label(&skipped);
                } else {
                    self.emit_condition_polarity(left, target, homes, false);
                    self.emit_condition_polarity(right, target, homes, false);
                }
            } else if when_true {
                // Either side true takes the branch (ADR-223: a true left side used to
                // jump past the right side into the false path).
                self.emit_condition_polarity(left, target, homes, true);
                self.emit_condition_polarity(right, target, homes, true);
            } else {
                let skipped = self.fresh("or.short");
                self.emit_condition_polarity(left, &skipped, homes, true);
                self.emit_condition_polarity(right, target, homes, false);
                self.assembler.label(&skipped);
            }
            return;
        }
        let base_condition = match op.as_str() {
            "==" => "e", "!=" => "ne", "<" => "l", "<=" => "le", ">" => "g", ">=" => "ge",
            _ => {
                self.emit_truth_test(peeled, target, homes, when_true);
                return;
            }
        };
        // A literal wider than a sign-extended imm32 cannot be a `cmp` operand.
        if !compare_literal_fits(left) || !compare_literal_fits(right) {
            self.emit_register_compare(left, right, condition_code(base_condition, when_true),
                                       target, homes);
            return;
        }
        let condition = if when_true {
            base_condition
        } else {
            match base_condition {
                "e" => "ne", "ne" => "e", "l" => "ge", "ge" => "l", "le" => "g", "g" => "le",
                other => other,
            }
        };
        // `(x & m) == 0` / `x % 2**b == 0` reads the low bits directly with test.
        if matches!(op.as_str(), "==" | "!=") {
            if let Expr::IntLiteral { value: zero, .. } = right.as_ref() {
                if *zero == 0 {
                    if let Expr::Binary {op: inner_op, children, ..} =
                        crate::optimize::peel_parens(Some(left)).unwrap() {
                        let crate::syntax::ExprPair { left: inner_left, right: inner_right } = &**children;
                        let bit_test = if inner_op == "%" {
                            match crate::optimize::peel_parens(Some(inner_right)).unwrap() {
                                Expr::IntLiteral { value: divisor, .. } if *divisor >= 2 => {
                                    let power = (*divisor as u64).trailing_zeros() as u32;
                                    if (1i128 << power) == *divisor {
                                        Some((inner_left.as_ref(), (1i128 << power) - 1))
                                    } else { None }
                                }
                                _ => None,
                            }
                        } else if inner_op == "&" {
                            match (crate::optimize::peel_parens(Some(inner_left)).unwrap(),
                                   crate::optimize::peel_parens(Some(inner_right)).unwrap()) {
                                (Expr::IntLiteral { value: mask, .. }, other)
                                    if *mask > 0 => Some((other, *mask)),
                                (other, Expr::IntLiteral { value: mask, .. })
                                    if *mask > 0 => Some((other, *mask)),
                                _ => None,
                            }
                        } else { None };
                        if let Some((value, mask)) = bit_test {
                            let parity = if op == "==" { "e" } else { "ne" };
                            let parity = if when_true { parity } else {
                                match parity { "e" => "ne", "ne" => "e", other => other }
                            };
                            if mask <= 127 {
                                if let Some(slot) = expr_slot(value) {
                                    if let Some(home) = home_for(slot, homes) {
                                        self.assembler.test_imm(home, mask as i64);
                                        self.assembler.jcc(parity, target);
                                        return;
                                    }
                                }
                            }
                            self.emit_expression(value, homes);
                            if mask <= 127 {
                                self.assembler.test_imm("rax", mask as i64);
                            } else if mask <= 0x7FFFFFFF {
                                self.assembler.arith_imm(4, "rax", mask as i64);
                            } else {
                                self.assembler.mov_imm64("rsi", mask as i64);
                                self.assembler.binary(0x21, "rax", "rsi");
                            }
                            self.assembler.jcc(parity, target);
                            return;
                        }
                    }
                }
            }
        }
        if let (Expr::Name { slot: left_slot, .. }, Expr::Name { slot: right_slot, .. }) =
            (left.as_ref(), right.as_ref()) {
            if let (Some(left_home), Some(right_home)) =
                (home_for(*left_slot, homes), home_for(*right_slot, homes)) {
                self.assembler.cmp_reg_reg(left_home, right_home);
                self.assembler.jcc(condition, target);
                return;
            }
        }
        // `3 < x` means `x > 3`: a literal on the left mirrors an ordered relation.
        let mirror = |code: &'static str| match code {
            "l" => "g", "g" => "l", "le" => "ge", "ge" => "le", other => other,
        };
        let mut condition = condition;
        match (left.as_ref(), right.as_ref()) {
            (Expr::Binary { .. }, Expr::IntLiteral { value, .. }) => {
                self.emit_expression(left.as_ref(), homes);
                self.assembler.cmp_imm("rax", *value as i64);
            }
            (Expr::Binary { .. }, Expr::Name { slot, .. }) => {
                self.emit_into(left.as_ref(), "rcx", homes);
                self.load_slot(*slot, "rax", homes);
                self.assembler.cmp_reg_reg("rcx", "rax");
            }
            (Expr::Index { slot: array_slot, size, index, slice: false, width: 0, .. }, Expr::IntLiteral { value, .. })
                if *array_slot >= 0 => {
                if !self.emit_index_compare_imm(*array_slot, *size, index, *value, homes) {
                    self.emit_expression(left.as_ref(), homes);
                    self.assembler.cmp_imm("rax", *value as i64);
                }
            }
            (Expr::IntLiteral { value, .. }, Expr::Index { slot: array_slot, size, index, slice: false, width: 0, .. })
                if *array_slot >= 0 => {
                condition = mirror(condition);
                if !self.emit_index_compare_imm(*array_slot, *size, index, *value, homes) {
                    self.emit_expression(right.as_ref(), homes);
                    self.assembler.cmp_imm("rax", *value as i64);
                }
            }
            _ => {
                // `cmp left, right` computes left - right, so the relation keeps its
                // order. A literal on the left mirrors it, because x86 cannot compare
                // an immediate with a register operand in the other direction.
                let (name_slot, literal, mirrored) = match (left.as_ref(), right.as_ref()) {
                    (Expr::Name { slot, .. }, Expr::IntLiteral { value, .. }) => {
                        (*slot, *value as i64, false)
                    }
                    (Expr::IntLiteral { value, .. }, Expr::Name { slot, .. }) => {
                        (*slot, *value as i64, true)
                    }
                    _ => {
                        // Last resort: evaluate both sides and compare the
                        // registers. A Name right operand lowers into a
                        // register without touching rax, so no park is
                        // needed: a home compares directly, a stack-slot
                        // name loads into rcx (load_slot writes only its
                        // destination).
                        self.emit_expression(left.as_ref(), homes);
                        let peeled_right =
                            crate::optimize::peel_parens(Some(right.as_ref())).unwrap();
                        if let Expr::Name { slot, .. } = peeled_right {
                            if let Some(home) = home_for(*slot, homes) {
                                self.assembler.cmp_reg_reg("rax", home);
                                self.assembler.jcc(condition, target);
                                return;
                            }
                            self.load_slot(*slot, "rcx", homes);
                            self.assembler.cmp_reg_reg("rax", "rcx");
                            self.assembler.jcc(condition, target);
                            return;
                        }
                        self.assembler.push("rax");
                        self.depth += 8;
                        self.emit_expression(right.as_ref(), homes);
                        self.assembler.mov_reg_reg("rcx", "rax");
                        self.assembler.pop("rax");
                        self.depth -= 8;
                        self.assembler.cmp_reg_reg("rax", "rcx");
                        self.assembler.jcc(condition, target);
                        return;
                    }
                };
                if mirrored {
                    condition = mirror(condition);
                }
                let literal = if name_slot == self.delta_slot {
                    literal + self.delta_value
                } else {
                    literal
                };
                if let Some(home) = home_for(name_slot, homes) {
                    if literal == 0 && matches!(base_condition, "e" | "ne")
                        && self.assembler.zf_status.as_deref() == Some(home) {
                        self.assembler.jcc(condition, target);
                        return;
                    }
                    self.assembler.cmp_imm(home, literal);
                } else {
                    self.load_slot(name_slot, "rax", homes);
                    self.assembler.cmp_imm("rax", literal);
                }
            }
        }
        self.assembler.jcc(condition, target);
    }

    /// Whether lowering `expression` may write rcx. Leaves never do; a binary does unless
    /// it is one of the shapes `emit_binary` lowers as a single `lea`, an immediate-form
    /// op, an op against a home register or an immediate shift. Everything else is
    /// assumed to park an operand in rcx (`expression_uses_rcx`).
    fn uses_rcx(&self, expression: &Expr, homes: &[(i64, &str)]) -> bool {
        let expression = crate::optimize::peel_parens(Some(expression)).unwrap();
        let Expr::Binary {op, children, ..} = expression else {
            return expression_uses_rcx(expression);
        };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        let left = crate::optimize::peel_parens(Some(left)).unwrap();
        let right = crate::optimize::peel_parens(Some(right)).unwrap();
        let home = |e: &Expr| expr_slot(e).is_some_and(|slot| home_for(slot, homes).is_some());
        let imm32 = |e: &Expr| matches!(e, Expr::IntLiteral { value, .. }
            if (-0x8000_0000..=0x7FFF_FFFF).contains(value));
        // Each accepted shape evaluates only one operand and then applies one
        // instruction that names no scratch register, so it is as clean as that operand.
        match op.as_str() {
            "+" | "-" | "&" | "|" | "^" if imm32(right) => self.uses_rcx(left, homes),
            "*" if home(left) && imm32(right) => false,
            "+" | "-" | "&" | "|" | "^" | "*" if home(right) => self.uses_rcx(left, homes),
            "+" | "&" | "|" | "^" if home(left) => self.uses_rcx(right, homes),
            "*" if home(left) && !expr_has_call(right) => self.uses_rcx(right, homes),
            "<<" | ">>" if matches!(right, Expr::IntLiteral { value, .. }
                if (0..=63).contains(value)) => self.uses_rcx(left, homes),
            _ => true,
        }
    }

    /// Leave `left` in rcx and `right` in rax when `right` may write rcx itself: the
    /// left value waits in memory while the right operand is evaluated.
    /// Only a call operand may use the fixed stash slot of the delta and pad modes; any
    /// other operand may park again inside itself, so it always pushes.
    fn emit_parked_left(&mut self, left: &Expr, right: &Expr, homes: &[(i64, &str)]) {
        self.emit_expression(left, homes);
        // The stash is one slot: a park nested inside another's right operand pushes.
        let stash = expr_has_call(right) && !self.stash_busy;
        if stash && self.delta_slot >= 0 {
            let offset = 8 * self.inline_depth as i64 + self.depth;
            self.assembler.mov_store_rsp_disp(offset, "rax");
            self.stash_busy = true;
            self.emit_expression(right, homes);
            self.stash_busy = false;
            self.assembler.mov_load_rsp_disp(offset, "rcx");
        } else if stash && self.pad_slot_active && self.depth == 0 {
            // `[rsp]` is the pad slot only while nothing has been pushed over it.
            self.assembler.mov_store_rsp("rax");
            self.stash_busy = true;
            self.emit_expression(right, homes);
            self.stash_busy = false;
            self.assembler.mov_load_rsp("rcx");
        } else {
            self.assembler.push("rax");
            self.depth += 8;
            self.emit_expression(right, homes);
            self.assembler.pop("rcx");
            self.depth -= 8;
        }
    }

    /// Branch on an arbitrary value's truth: `test rax, rax` after evaluating it.
    fn emit_truth_test(&mut self, value: &Expr, target: &str, homes: &[(i64, &str)],
                       when_true: bool) {
        let jump = if when_true { "ne" } else { "e" };
        if let Some(home) = expr_slot(value).and_then(|slot| home_for(slot, homes)) {
            self.assembler.test(home);
        } else {
            self.emit_expression(value, homes);
            self.assembler.test("rax");
        }
        self.assembler.jcc(jump, target);
    }

    /// Evaluate both operands into registers and `cmp` them: the shape-free compare.
    fn emit_register_compare(&mut self, left: &Expr, right: &Expr, condition: &str,
                             target: &str, homes: &[(i64, &str)]) {
        self.emit_expression(left, homes);
        // A Name right operand lowers without touching rax: no park.
        let peeled_right = crate::optimize::peel_parens(Some(right)).unwrap();
        if let Expr::Name { slot, .. } = peeled_right {
            if let Some(home) = home_for(*slot, homes) {
                self.assembler.cmp_reg_reg("rax", home);
                self.assembler.jcc(condition, target);
                return;
            }
            self.load_slot(*slot, "rcx", homes);
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.jcc(condition, target);
            return;
        }
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_expression(right, homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.pop("rax");
        self.depth -= 8;
        self.assembler.cmp_reg_reg("rax", "rcx");
        self.assembler.jcc(condition, target);
    }

    /// Compare one array element against a literal without loading it: `cmp [mem], imm`.
    /// Reports false when the index shape or the immediate cannot take the fused form.
    fn emit_index_compare_imm(&mut self, array_slot: i64, size: usize, index: &Expr,
                              literal: i128, homes: &[(i64, &str)]) -> bool {
        if !(-0x80000000..=0x7FFFFFFF).contains(&literal)
            || self.ref_arrays.iter().any(|(s, _)| *s == array_slot)
        {
            return false;
        }
        let literal = literal as i64;
        let base = crate::codegen::array_element_base(array_slot, size as i64);
        let index = crate::optimize::peel_parens(Some(index)).unwrap();
        match index {
            Expr::Name { slot, .. } => match home_for(*slot, homes) {
                Some(index_home) => {
                    self.assembler.group1_store_indexed_imm(7, "rbp", index_home, 3, base, literal);
                    true
                }
                None => false,
            },
            Expr::IntLiteral { value, .. } => {
                if !(-0x80000000..=0x7FFFFFFF).contains(value) {
                    return false;
                }
                let offset = base + 8 * (*value as i64);
                self.assembler.group1_store_rbp_imm(7, offset, literal);
                true
            }
            _ => false,
        }
    }

    /// Lower `if t > c { t = t - c; } else { t = t + c; }` as lea, sub, cmov.
    fn try_emit_select_if(&mut self, condition: &Expr, then_block: &crate::syntax::Block,
                          else_block: Option<&crate::syntax::Block>,
                          homes: &[(i64, &str)]) -> bool {
        let Some(else_block) = else_block else { return false };
        if then_block.statements.len() != 1 || else_block.statements.len() != 1 {
            return false;
        }
        let Stmt::Assign { slot, value: then_value, .. } = &then_block.statements[0]
            else { return false };
        let Stmt::Assign { slot: else_slot, value: else_value, .. } = &else_block.statements[0]
            else { return false };
        if slot != else_slot || self.delta_value != 0 {
            return false;
        }
        let Some(home) = home_for(*slot, homes) else { return false };
        let Expr::Binary {op, children, ..} =
            crate::optimize::peel_parens(Some(condition)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        let base = match op.as_str() {
            "==" => "e", "!=" => "ne", "<" => "l", "<=" => "le", ">" => "g", ">=" => "ge",
            _ => return false,
        };
        if expr_slot(left) != Some(*slot) {
            return false;
        }
        let Some(other_slot) = expr_slot(right) else { return false };
        if other_slot == *slot {
            return false;
        }
        let Some(other_home) = home_for(other_slot, homes) else { return false };
        let side = |expression: &Expr, operator: &str| {
            let Expr::Binary {op, children, ..} =
                crate::optimize::peel_parens(Some(expression)).unwrap() else { return false };
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
            op == operator && expr_slot(left) == Some(*slot) && expr_slot(right) == Some(other_slot)
        };
        let move_condition = if side(then_value, "-") && side(else_value, "+") {
            match base {
                "e" => "ne", "ne" => "e", "l" => "ge", "ge" => "l", "le" => "g", "g" => "le",
                other => other,
            }
        } else if side(then_value, "+") && side(else_value, "-") {
            base
        } else {
            return false;
        };
        self.assembler.lea_scale("rax", home, other_home, 0, 0);
        self.assembler.binary(0x29, home, other_home);
        self.assembler.cmov(move_condition, home, "rax");
        true
    }

    /// Lower `if a > b { var t = a; a = b; b = t; }` as a flag-driven pair of cmovs.
    fn try_emit_cmov_swap(&mut self, condition: &Expr, then_block: &crate::syntax::Block,
                          else_block: Option<&crate::syntax::Block>,
                          homes: &[(i64, &str)]) -> bool {
        if else_block.is_some() || then_block.statements.len() != 3 {
            return false;
        }
        let Stmt::Let { slot: temp_slot, value: temp_value, .. } = &then_block.statements[0]
            else { return false };
        let Stmt::Assign { slot: a_slot, value: a_value, .. } = &then_block.statements[1]
            else { return false };
        let Stmt::Assign { slot: b_slot, value: b_value, .. } = &then_block.statements[2]
            else { return false };
        if temp_slot == a_slot || temp_slot == b_slot || a_slot == b_slot {
            return false;
        }
        if expr_slot(temp_value) != Some(*a_slot)
            || expr_slot(a_value) != Some(*b_slot)
            || expr_slot(b_value) != Some(*temp_slot) {
            return false;
        }
        let Expr::Binary {op, children, ..} =
            crate::optimize::peel_parens(Some(condition)).unwrap() else { return false };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        let (left_slot, right_slot) = (expr_slot(left), expr_slot(right));
        if !matches!(left_slot, Some(slot) if slot == *a_slot || slot == *b_slot) {
            return false;
        }
        if !matches!(right_slot, Some(slot) if slot == *a_slot || slot == *b_slot) {
            return false;
        }
        if left_slot == right_slot {
            return false;
        }
        let (Some(a_home), Some(b_home)) = (home_for(*a_slot, homes), home_for(*b_slot, homes))
            else { return false };
        let base = match op.as_str() {
            "==" => "e", "!=" => "ne", "<" => "l", "<=" => "le", ">" => "g", ">=" => "ge",
            _ => return false,
        };
        let move_condition = if left_slot == Some(*a_slot) {
            base
        } else {
            match base {
                "l" => "g", "g" => "l", "le" => "ge", "ge" => "le", other => other,
            }
        };
        let (flags_left, flags_right) = if left_slot == Some(*a_slot) {
            (a_home, b_home)
        } else {
            (b_home, a_home)
        };
        self.assembler.cmp_reg_reg(flags_left, flags_right);
        self.assembler.mov_reg_reg("rax", a_home);
        self.assembler.cmov(move_condition, a_home, b_home);
        self.assembler.cmov(move_condition, b_home, "rax");
        true
    }

    fn emit_if(&mut self, condition: &Expr, then_block: &crate::syntax::Block,
               else_block: Option<&crate::syntax::Block>, tail: bool, homes: &[(i64, &str)]) {
        if let Some(otherwise_block) = else_block {
            let then_label = self.fresh("if.then");
            let end_label = self.fresh("if.end");
            self.emit_condition(condition, &then_label, homes);
            self.emit_block(otherwise_block, tail, homes);
            self.assembler.jmp(&end_label);
            self.assembler.label(&then_label);
            self.emit_block(then_block, tail, homes);
            self.assembler.label(&end_label);
        } else {
            let otherwise = self.fresh("if.else");
            self.emit_condition_polarity(condition, &otherwise, homes, false);
            self.emit_block(then_block, tail, homes);
            self.assembler.label(&otherwise);
        }
    }

    fn emit_expression(&mut self, expression: &Expr, homes: &[(i64, &str)]) {
        match expression {
            Expr::IntLiteral { value, .. } => self.emit_literal(*value, "rax"),
            Expr::Parens { inner, .. } => self.emit_expression(inner, homes),
            Expr::StrLiteral { text, .. } => {
                let label = self.string_label(text);
                self.assembler.lea_rip("rax", &label);
            }
            Expr::Name { slot, .. } => self.load_slot(*slot, "rax", homes),
            Expr::Field { slot, .. } => self.load_slot(*slot, "rax", homes),
            // A struct literal is handled by the binding initializer; elsewhere
            // semantic analysis rejects it.
            Expr::StructLiteral { .. } => self.assembler.xor_zero("rax"),
            Expr::EnumLiteral { .. } => self.assembler.xor_zero("rax"),
            Expr::Call { name, arguments, .. } => self.emit_call(name, arguments, homes),
            Expr::Binary { op, children, .. }
                if { let crate::syntax::ExprPair { left, right } = &**children;
                         op == "+" && matches!(left.as_ref(), Expr::Name { .. })
                         && matches!(right.as_ref(), Expr::Name { .. }) }
            =>
            {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                let Expr::Name { slot: left_slot, .. } = left.as_ref() else { unreachable!() };
                let Expr::Name { slot: right_slot, .. } = right.as_ref() else { unreachable!() };
                match (home_for(*left_slot, homes), home_for(*right_slot, homes)) {
                    (Some(base), Some(index)) => {
                        self.assembler.lea_scale("rax", base, index, 0, 0);
                    }
                    // A frame operand takes the general path; emitting nothing here
                    // left rax holding the previous statement's value (ADR-223).
                    _ => self.emit_binary("+", left, right, homes),
                }
            }
            Expr::Index { operand, index, slot, width, slice_all: false, .. } if *slot < 0 => {
                let Expr::Name { name, .. } = operand.as_ref() else {
                    self.assembler.xor_zero("rax");
                    return;
                };
                let label = self.table_label(name);
                self.emit_expression(index, homes);
                self.assembler.lea_rip("rdx", &label);
                match *width {
                    1 => {
                        self.assembler.lea_scale("rdx", "rdx", "rax", 0, 0);
                        self.assembler.mov_load8_zx("rax", "rdx", 0);
                    }
                    4 => {
                        self.assembler.lea_scale("rdx", "rdx", "rax", 2, 0);
                        self.assembler.mov_load32("rax", "rdx", 0);
                    }
                    _ => {
                        self.assembler.lea_scale("rdx", "rdx", "rax", 3, 0);
                        self.assembler.mov_load("rax", "rdx");
                    }
                }
            }
            Expr::Index { index, slot, width, slice: true, .. } => {
                self.emit_expression(index, homes);
                // The length goes into rdx, not rcx: rcx can hold the left
                // operand of an enclosing expression, and a bounds check that
                // overwrote it made `C + x[i]` read the length as C (ADR-431).
                self.load_slot(*slot + 1, "rdx", homes);
                self.assembler.cmp_reg_reg("rax", "rdx");
                let ok = self.fresh("slice.ok");
                self.assembler.jcc("b", &ok);
                self.emit_arena_trap();
                self.assembler.label(&ok);
                self.load_slot(*slot, "rdx", homes);
                // `width` is the element stride in bytes (ADR-391).
                match *width {
                    1 => {
                        self.assembler.lea_scale("rdx", "rdx", "rax", 0, 0);
                        self.assembler.mov_load8_zx("rax", "rdx", 0);
                    }
                    4 => {
                        self.assembler.lea_scale("rdx", "rdx", "rax", 2, 0);
                        self.assembler.mov_load32("rax", "rdx", 0);
                    }
                    _ => {
                        self.assembler.lea_scale("rdx", "rdx", "rax", 3, 0);
                        self.assembler.mov_load("rax", "rdx");
                    }
                }
            }
            Expr::Index { index, slot, size, width, .. } if *width == 1 || *width == 2 => {
                self.emit_compact_index_load(*slot, *size, *width, index, homes);
            }
            Expr::Index { operand, index, slot: base, .. }
                if matches!(operand.as_ref(), Expr::Name { .. })
                    && matches!(index.as_ref(), Expr::IntLiteral { .. })
                    && self.ref_arrays.iter().any(|(s, _)| *s == *base) =>
            {
                let Expr::IntLiteral { value, .. } = index.as_ref() else { unreachable!() };
                self.load_slot(*base, "rax", homes);
                self.assembler.lea_imm("rax", "rax", 8 * *value as i64);
                self.assembler.mov_load("rax", "rax");
            }
            Expr::Index { operand, index, slot: base, .. }
                if matches!(operand.as_ref(), Expr::Name { .. })
                    && matches!(index.as_ref(), Expr::IntLiteral { .. }) =>
            {
                let Expr::IntLiteral { value, .. } = index.as_ref() else { unreachable!() };
                let size = self.arrays.iter()
                    .find(|(span_base, _)| span_base == base)
                    .map(|(_, size)| *size)
                    .unwrap_or(1);
                self.assembler.mov_load_rbp(
                    "rax", crate::codegen::slot_offset(*base + size as i64 - 1 - *value as i64));
            }
            Expr::Index { index, slot, size, .. }
                if matches!(index.as_ref(), Expr::Name { .. })
                    && self.ref_arrays.iter().any(|(s, _)| *s == *slot) =>
            {
                let Expr::Name { slot: index_slot, .. } = index.as_ref() else { unreachable!() };
                let index_home = match home_for(*index_slot, homes) {
                    Some(home) => home,
                    None => {
                        self.load_slot(*index_slot, "rax", homes);
                        "rax"
                    }
                };
                if let Some(base) = home_for(*slot, homes) {
                    self.assembler.mov_load_indexed("rax", base, index_home, 3, 0);
                } else {
                    self.load_slot(*slot, "rdx", homes);
                    self.assembler.mov_load_indexed("rax", "rdx", index_home, 3, 0);
                }
            }
            Expr::Index { index, slot, size, .. }
                if matches!(index.as_ref(), Expr::Name { .. }) =>
            {
                let Expr::Name { slot: index_slot, .. } = index.as_ref() else { unreachable!() };
                let index_home = match home_for(*index_slot, homes) {
                    Some(home) => home,
                    None => {
                        self.load_slot(*index_slot, "rax", homes);
                        "rax"
                    }
                };
                self.assembler.mov_load_indexed(
                    "rax", "rbp", index_home, 3,
                    crate::codegen::array_element_base(*slot, *size as i64));
            }
            Expr::Index { index, slot, size, .. }
                if self.ref_arrays.iter().any(|(s, _)| *s == *slot) =>
            {
                // A computed index into a reference array: evaluate it into
                // rax, then load through the pointer - the base slot's home
                // directly when it has one, rdx otherwise.
                self.emit_expression(index, homes);
                if let Some(base) = home_for(*slot, homes) {
                    self.assembler.mov_load_indexed("rax", base, "rax", 3, 0);
                } else {
                    self.load_slot(*slot, "rdx", homes);
                    self.assembler.mov_load_indexed("rax", "rdx", "rax", 3, 0);
                }
            }
            Expr::Index { index, slot, size, .. } => {
                // Any computed index: evaluate it into rax, then load through it.
                self.emit_expression(index, homes);
                self.assembler.mov_load_indexed(
                    "rax", "rbp", "rax", 3,
                    crate::codegen::array_element_base(*slot, *size as i64));
            }
            Expr::Unary { op, operand, .. } => {
                self.emit_expression(operand, homes);
                match op.as_str() {
                    "-" => self.assembler.unary(3, "rax"),
                    "~" => self.assembler.unary(2, "rax"),
                    "!" => {
                        self.assembler.test("rax");
                        self.assembler.setcc("e");
                    }
                    other => panic!("unary operator {other} reached code generation"),
                }
            }
            Expr::Binary { op, children, .. }
                if { let crate::syntax::ExprPair { left, right } = &**children; op == "&&" || op == "||" } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                self.emit_logical_value(op, left, right, homes);
            }
            Expr::Binary {op, children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                if op == "<<" {
                    if let Expr::Name { slot, .. } =
                        crate::optimize::peel_parens(Some(left)).unwrap() {
                        if let Some((source, forwarded)) = self.shift_through.get(slot).cloned() {
                            if matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
                                Expr::IntLiteral { value, .. } if *value as u32 == forwarded) {
                                self.assembler.mov_reg_reg("rax", &source);
                                self.assembler.arith_imm(4, "rax", -(1i64 << forwarded));
                                return;
                            }
                        }
                    }
                    if let Some((operand, count)) = shift_through_shape(expression) {
                        if matches!(operand, Expr::Name { .. } | Expr::IntLiteral { .. }) {
                            self.emit_expression(operand, homes);
                            self.assembler.arith_imm(4, "rax", -(1i64 << count));
                            return;
                        }
                    }
                }
                if self.try_emit_power_of_two_division(op, left, right, homes)
                    || self.try_emit_magic_division(op, left, right, homes) {
                    return;
                }
                if op == "&" {
                    if let Some((operand, shift)) = logical_shift_shape(expression) {
                        if matches!(operand, Expr::Name { .. } | Expr::IntLiteral { .. }) {
                            self.emit_expression(operand, homes);
                            self.assembler.shift_imm(5, "rax", shift);
                            return;
                        }
                    }
                }
                self.emit_binary(op, left, right, homes);
            }
            Expr::FLit { .. } => {
                panic!("a float literal reached integer code generation; semantic analysis missed the type");
            }
            Expr::FBinary { op, children, .. } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                match op.as_str() {
                    "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                        self.emit_float_compare_value(op.as_str(), left, right, homes);
                    }
                    other => panic!(
                        "float arithmetic '{other}' reached integer code generation; \
                         semantic analysis missed the context"
                    ),
                }
            }
            Expr::Cast { inner, to_float: false, from_float: true, to_width, .. } => {
                self.emit_float_expr(inner, homes);
                self.assembler.cvttsd2si("rax", "xmm0");
                self.mask_width(*to_width);
            }
            Expr::Cast { inner, to_float: false, from_float: false, to_width, .. } => {
                self.emit_expression(inner, homes);
                self.mask_width(*to_width);
            }
            Expr::Cast { .. } => {
                panic!("'as f64' reached integer code generation; semantic analysis missed the type");
            }
            // An array literal only ever initialises a binding; it is never a value.
            Expr::ArrayLiteral { .. } => {}
            Expr::ArrayFill { .. } => {}
        }
    }

    /// Emit a float expression so its value lands in `destination` (any xmm
    /// register, not just xmm0). The recursion invariant: compound left
    /// operands evaluate into `destination`, leaf right operands ride xmm0,
    /// and compound right operands take the stack park, so no step reads a
    /// register a previous step needed.
    /// Store every element of an `[N]f64` initialiser into the array's frame
    /// slots, element 0 highest (matching the i64 layout). Literals evaluate
    /// once into xmm0 and store in a loop; a literal list stores one per slot.
    fn emit_float_array_init(&mut self, slot: i64, expression: &Expr,
                             homes: &[(i64, &str)]) {
        match crate::optimize::peel_parens(Some(expression)).unwrap() {
            Expr::ArrayFill { value, count, .. } => {
                self.emit_float_expr_into(value, "xmm0", homes);
                if self.ref_arrays.iter().any(|(base, _)| *base == slot) {
                    panic!("an f64 fill initialises a local array; semantic analysis missed the shape");
                }
                let loop_label = self.fresh("array_fill_f64");
                self.assembler.mov_imm64("rdx", *count as i64);
                let base = crate::codegen::array_element_base(slot, *count as i64);
                self.assembler.lea_rbp("rcx", base);
                self.assembler.label(&loop_label);
                self.assembler.movsd_store_reg("rcx", "xmm0");
                self.assembler.add_imm("rcx", 8);
                self.assembler.sub_imm("rdx", 1);
                self.assembler.jcc("nz", &loop_label);
            }
            Expr::ArrayLiteral { elements, .. } => {
                let count = elements.len() as i64;
                for (index, element) in elements.iter().enumerate() {
                    self.emit_float_expr_into(element, "xmm0", homes);
                    self.assembler.movsd_store_rbp(
                        crate::codegen::slot_offset(slot + count - 1 - index as i64),
                        "xmm0");
                }
            }
            other => panic!(
                "non-literal f64 array initialiser reached code generation at span {:?}",
                other.span()
            ),
        }
    }

    /// Load one f64 array element into an xmm register: the index evaluates
    /// into rax, then movsd reads [base+rax*8+offset] - the frame for a local
    /// array, the pointer the base slot holds for a reference array.
    fn emit_float_index_load(&mut self, slot: i64, size: usize, index: &Expr,
                             destination: &str, homes: &[(i64, &str)]) {
        self.emit_expression(index, homes);
        if self.ref_arrays.iter().any(|(base, _)| *base == slot) {
            self.load_slot(slot, "rdx", homes);
            self.assembler.movsd_load_indexed(destination, "rdx", "rax", 3, 0);
        } else {
            self.assembler.movsd_load_indexed(
                destination, "rbp", "rax", 3,
                crate::codegen::array_element_base(slot, size as i64));
        }
    }

    fn emit_float_expr_into(&mut self, expression: &Expr, destination: &str,
                            homes: &[(i64, &str)]) {
        match crate::optimize::peel_parens(Some(expression)).unwrap() {
            Expr::FLit { value, .. } => {
                // A hoisted loop constant reads with movapd - the full-width
                // move carries no false dependence on the destination's old
                // value, unlike the merging movsd register form. The
                // `.rodata` load (itself zeroing) is the fallback.
                if let Some(home) = self.float_hoist_imm.get(&value.to_bits()).cloned() {
                    if home != destination {
                        self.assembler.movapd_reg(destination, &home);
                    }
                } else {
                    let label = self.float_label(*value);
                    self.assembler.movsd_load_rip(destination, &label);
                }
            }
            Expr::Name { slot, .. } => {
                if let Some(home) = self.float_homes.iter()
                    .find(|(found, _)| found == slot)
                    .map(|(_, register)| *register)
                {
                    self.assembler.movapd_reg(destination, home);
                } else {
                    self.assembler.movsd_load_rbp(destination, crate::codegen::slot_offset(*slot));
                }
            }
            Expr::Index { index, slot, size, float: true, .. } => {
                self.emit_float_index_load(*slot, *size, index, destination, homes);
            }
            Expr::FBinary { op, children, .. } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                let opcode = match op.as_str() {
                    "+" => 0x58,
                    "-" => 0x5C,
                    "*" => 0x59,
                    "/" => 0x5E,
                    other => panic!(
                        "float comparison '{other}' yields an i64; it cannot be an xmm value"
                    ),
                };
                // x * 2.0 and 2.0 * x are the exact doubling x + x for every
                // f64 (a power-of-two scale never rounds), so the constant
                // load folds away and the operand doubles in place.
                if op.as_str() == "*" {
                    let two = 2.0f64.to_bits();
                    let (side, doubled) = match (
                        crate::optimize::peel_parens(Some(left)).unwrap(),
                        crate::optimize::peel_parens(Some(right)).unwrap(),
                    ) {
                        (Expr::FLit { value, .. }, other) if value.to_bits() == two => {
                            (other, true)
                        }
                        (other, Expr::FLit { value, .. }) if value.to_bits() == two => {
                            (other, true)
                        }
                        _ => (left.as_ref(), false),
                    };
                    if doubled {
                        self.emit_float_expr_into(side, destination, homes);
                        self.assembler.arithsd(0x58, destination, destination);
                        return;
                    }
                }
                // a op a over one home reads that home twice with no write
                // between: the second read is the destination itself.
                if let (
                    Expr::Name { slot: a, .. },
                    Expr::Name { slot: b, .. },
                ) = (
                    crate::optimize::peel_parens(Some(left)).unwrap(),
                    crate::optimize::peel_parens(Some(right)).unwrap(),
                ) {
                    if a == b {
                        if let Some(home) = self.float_homes.iter()
                            .find(|(found, _)| found == a)
                            .map(|(_, register)| *register)
                        {
                            if home != destination {
                                self.assembler.movapd_reg(destination, home);
                            }
                            self.assembler.arithsd(opcode, destination, destination);
                            return;
                        }
                    }
                }
                let right_leaf = matches!(
                    crate::optimize::peel_parens(Some(right)).unwrap(),
                    Expr::Name { .. } | Expr::FLit { .. },
                );
                // A leaf right operand with a register home rides the
                // arithmetic directly: the fetch into xmm0 disappears and the
                // op reads the home in place. The home always survives the
                // left side's evaluation (expressions are pure and calls keep
                // xmm4+ live), and it can never equal the destination here:
                // the direct-into-home caller refuses values that read their
                // own target slot, so a Name right operand's home differs
                // from any destination home.
                let right_home = if right_leaf { self.float_leaf_home(right) } else { None };
                if right_leaf && destination != "xmm0" {
                    // The result accumulates in the destination while leaf
                    // right operands ride their home, or xmm0 as before.
                    self.emit_float_expr_into(left, destination, homes);
                    match &right_home {
                        Some(home) => self.assembler.arithsd(opcode, destination, home),
                        None => {
                            self.emit_float_expr(right, homes);
                            self.assembler.arithsd(opcode, destination, "xmm0");
                        }
                    }
                } else if right_leaf {
                    // xmm0 is the contract destination; with a home-riding
                    // right operand it stays free, so the left side evaluates
                    // straight into it and the result copy drops too.
                    match &right_home {
                        Some(home) => {
                            self.emit_float_expr_into(left, "xmm0", homes);
                            self.assembler.arithsd(opcode, "xmm0", home);
                        }
                        None => {
                            self.emit_float_expr_into(left, "xmm1", homes);
                            self.emit_float_expr(right, homes);
                            self.assembler.arithsd(opcode, "xmm1", "xmm0");
                            self.assembler.movapd_reg("xmm0", "xmm1");
                        }
                    }
                } else {
                    self.park_float_operands(left, right, homes);
                    self.assembler.arithsd(opcode, "xmm1", "xmm0");
                    if destination != "xmm1" {
                        self.assembler.movapd_reg(destination, "xmm1");
                    }
                }
            }
            Expr::Cast { inner, to_float: true, from_float: false, .. } => {
                self.emit_expression(inner, homes);
                self.assembler.cvtsi2sd(destination, "rax");
            }
            Expr::Cast { inner, to_float: true, from_float: true, .. } => {
                self.emit_float_expr_into(inner, destination, homes);
            }
            Expr::Call { name, arguments, .. } => {
                if self.returns_float(name) {
                    // The callee's result is already in xmm0.
                    self.emit_call(name, arguments, homes);
                    if destination != "xmm0" {
                        self.assembler.movapd_reg(destination, "xmm0");
                    }
                } else {
                    panic!(
                        "integer call '{name}' reached float code generation; \
                         semantic analysis missed the context"
                    );
                }
            }
            other => panic!(
                "integer expression reached float code generation at span {:?}",
                other.span()
            ),
        }
    }

    /// Keep only the low bits of the width in rax (0 = identity/64-bit).
    fn mask_width(&mut self, width: u8) {
        match width {
            1 => self.assembler.movzx_from8("rax", "rax"),
            2 => self.assembler.mov_reg_reg32("rax", "rax"),
            _ => {}
        }
    }

    /// Emit a float expression so its value lands in xmm0.
    /// take register homes and float operands are FBinary/FLit/Cast/Name/Call
    /// only, so the walk never meets an integer lowering.
    fn emit_float_expr(&mut self, expression: &Expr, homes: &[(i64, &str)]) {
        self.emit_float_expr_into(expression, "xmm0", homes)
    }

    /// The xmm home a leaf float operand can ride an arithmetic op through:
    /// a Name with an xmm home, or a hoisted literal's pool register. A Name
    /// on the stack or an unhoisted literal has none and fetches into xmm0
    /// as before.
    fn float_leaf_home(&self, expr: &Expr) -> Option<String> {
        match crate::optimize::peel_parens(Some(expr)).unwrap() {
            Expr::Name { slot, .. } => self.float_homes.iter()
                .find(|(found, _)| found == slot)
                .map(|(_, register)| (*register).to_string()),
            Expr::FLit { value, .. } => self.float_hoist_imm.get(&value.to_bits()).cloned(),
            _ => None,
        }
    }

    /// Stores xmm0 into a float slot: the xmm home when one is assigned, the
    /// frame slot otherwise.
    fn store_float_slot(&mut self, slot: i64) {
        if let Some(home) = self.float_homes.iter()
            .find(|(found, _)| *found == slot)
            .map(|(_, register)| *register)
        {
            self.assembler.movapd_reg(home, "xmm0");
        } else {
            self.assembler.movsd_store_rbp(crate::codegen::slot_offset(slot), "xmm0");
        }
    }

    /// Whether the expression reads the named float slot. An assignment whose
    /// value reads its own target cannot evaluate into that target's home,
    /// because an inner result would land there before the read.
    fn float_expr_reads_slot(expression: &Expr, slot: i64) -> bool {
        fn walk(expr: &Expr, slot: i64) -> bool {
            match crate::optimize::peel_parens(Some(expr)).unwrap() {
                Expr::Name { slot: found, .. } => *found == slot,
                Expr::FLit { .. } => false,
                Expr::FBinary { children, .. } | Expr::Binary { children, .. } => {
                    let crate::syntax::ExprPair { left, right } = &**children;
                    walk(left, slot) || walk(right, slot)
                }
                Expr::Cast { inner, .. } => walk(inner, slot),
                Expr::Call { arguments, .. } => arguments.iter().any(|a| walk(a, slot)),
                _ => false,
            }
        }
        walk(expression, slot)
    }

    /// One float assignment: when the slot holds an xmm home and the value
    /// does not read the slot, the expression evaluates directly into the
    /// home - no xmm0 round trip, no final store. Otherwise the value lands
    /// in xmm0 and stores through `store_float_slot`.
    fn emit_float_assignment(&mut self, slot: i64, value: &Expr, homes: &[(i64, &str)]) {
        let home = self.float_homes.iter()
            .find(|(found, _)| *found == slot)
            .map(|(_, register)| *register);
        let compound = matches!(
            crate::optimize::peel_parens(Some(value)).unwrap(),
            Expr::FBinary { .. },
        );
        if let Some(home) = home {
            if !Self::float_expr_reads_slot(value, slot) {
                self.emit_float_expr_into(value, &home, homes);
                return;
            }
            if compound {
                // The value reads its own target: evaluate into xmm1 (no
                // result copy at any depth) and store once at the end.
                self.emit_float_expr_into(value, "xmm1", homes);
                self.assembler.movapd_reg(&home, "xmm1");
                return;
            }
        }
        self.emit_float_expr(value, homes);
        self.store_float_slot(slot);
    }

    /// The float operand dance shared by arithmetic and comparisons: xmm1
    /// ends holding the left operand and xmm0 the right, with no stack
    /// traffic when the right operand is a leaf.
    fn park_float_operands(&mut self, left: &Expr, right: &Expr, homes: &[(i64, &str)]) {
        let right_leaf = matches!(
            crate::optimize::peel_parens(Some(right)).unwrap(),
            Expr::Name { .. } | Expr::FLit { .. },
        );
        if right_leaf {
            // The left operand evaluates straight into xmm1 (a compound left
            // lands there with no result copy; a home name is one move), then
            // the leaf right rides xmm0.
            self.emit_float_expr_into(left, "xmm1", homes);
            self.emit_float_expr(right, homes);
        } else {
            self.emit_float_expr(left, homes);
            self.assembler.sub_rsp(8);
            self.depth += 8;
            self.assembler.movsd_store_rsp("xmm0");
            self.emit_float_expr(right, homes);
            self.assembler.movsd_load_rsp("xmm1");
            self.assembler.add_rsp(8);
            self.depth -= 8;
        }
    }

    /// Materialize a float literal once in `.rodata`, deduplicated by its bits.
    fn float_label(&mut self, value: f64) -> std::rc::Rc<str> {
        let bits = value.to_bits();
        if let Some(label) = self.float_labels.get(&bits) {
            return std::rc::Rc::clone(label);
        }
        let label: std::rc::Rc<str> = std::rc::Rc::from(format!("cairn.flt.{}", self.float_labels.len()));
        self.rodata.add(&label, &bits.to_le_bytes());
        self.float_labels.insert(bits, std::rc::Rc::clone(&label));
        label
    }

    /// Whether the named user function returns an f64.
    fn returns_float(&self, name: &str) -> bool {
        matches!(name, "sqrt" | "floor" | "ceil" | "fabs" | "ftrunc" | "fround"
            | "fmin" | "fmax" | "f64_from_bits" | "parse_f64" | "bytes_read_f64_le" | "bytes_read_f64_be" | "bytes_read_f32_le" | "bytes_read_f32_be")
            || self.function_index.get(name)
                .is_some_and(|index| self.functions[*index].return_type == "f64")
    }

    /// Whether any register parameter of the named user function is an f64.
    /// Argument words one parameter of this declared type takes: two for a
    /// slice (address, length), one per value slot for a struct or an enum,
    /// one otherwise (ADR-394).
    fn parameter_word_count(&self, type_name: &str) -> i64 {
        if type_name.starts_with("[]") {
            2
        } else if matches!(type_name, "i64" | "f64" | "usize" | "u8" | "u32" | "u64" | "*u8") {
            1
        } else if self.struct_first.allows(type_name) {
            if let Some(slots) = self.struct_slots.get(type_name) {
                *slots as i64
            } else if self.enum_first.allows(type_name) {
                self.enum_slots.get(type_name).copied().unwrap_or(1) as i64
            } else {
                1
            }
        } else if self.enum_first.allows(type_name) {
            self.enum_slots.get(type_name).copied().unwrap_or(1) as i64
        } else {
            1
        }
    }
    /// Whether any argument names a constant table; the ordered path knows how
    /// to address `.rodata`, the one-register-per-argument path does not.
    fn call_has_table_argument(&self, arguments: &[Expr]) -> bool {
        arguments.iter().any(|argument| {
            if let Expr::Name { name, .. } = crate::optimize::peel_parens(Some(argument)).unwrap() {
                self.const_first.allows(name.as_ref())
                    && self.const_tables.contains_key(name.as_ref())
            } else {
                false
            }
        })
    }
    /// A call whose callee has a slice parameter or a slice return always takes
    /// the ordered two-word path; one register per argument would drop a word.
    fn call_takes_multiword(&self, callee_index: Option<usize>) -> bool {
        callee_index.is_some_and(|index| {
            let f = &self.functions[index];
            f.return_type.starts_with("[]")
                || f.parameters.iter().any(|p| self.parameter_word_count(&p.type_name) > 1)
        })
    }

    fn call_takes_float(&self, callee_index: Option<usize>, arguments: &[Expr]) -> bool {
        if arguments.len() > 4 {
            return false;
        }
        callee_index.is_some_and(|index| {
            self.functions[index].parameters.iter().take(arguments.len())
                .any(|p| p.type_name == "f64" && p.array_size.is_none())
        })
    }

    /// A float comparison as a value: 1 or 0 in rax. ucomisd sets PF on any
    /// unordered pair, so the ordered relations filter it before reading the
    /// carry or zero flag; '>' and '>=' read flags the unordered case clears.
    /// The left operand lands in xmm1; a literal right operand is read from
    /// its hoist register or its `.rodata` memory directly, with no xmm0
    /// staging load.
    fn emit_float_compare_value(&mut self, op: &str, left: &Expr, right: &Expr,
                                homes: &[(i64, &str)]) {
        let right_flit = match crate::optimize::peel_parens(Some(right)).unwrap() {
            Expr::FLit { value, .. } => Some(*value),
            _ => None,
        };
        match crate::optimize::peel_parens(Some(left)).unwrap() {
            Expr::Name { slot, .. } if self.float_homes.iter()
                .find(|(found, _)| found == slot).is_some() => {
                let home = self.float_homes.iter()
                    .find(|(found, _)| found == slot)
                    .map(|(_, register)| *register).unwrap();
                self.assembler.movapd_reg("xmm1", home);
            }
            _ => self.emit_float_expr_into(left, "xmm1", homes),
        }
        match right_flit {
            Some(value) => {
                if let Some(home) = self.float_hoist_imm.get(&value.to_bits()) {
                    self.assembler.ucomisd("xmm1", home);
                } else {
                    let label = self.float_label(value);
                    self.assembler.ucomisd_mem("xmm1", &label);
                }
            }
            None => {
                match crate::optimize::peel_parens(Some(right)).unwrap() {
                    Expr::Name { slot, .. } if self.float_homes.iter()
                        .find(|(found, _)| found == slot).is_some() => {
                        let home = self.float_homes.iter()
                            .find(|(found, _)| found == slot)
                            .map(|(_, register)| *register).unwrap();
                        self.assembler.movapd_reg("xmm0", home);
                        self.assembler.ucomisd("xmm1", "xmm0");
                    }
                    _ => {
                        // A compound right operand's lowering may use xmm1 as
                        // scratch, so the parked left rides the stack across it.
                        self.assembler.sub_rsp(8);
                        self.depth += 8;
                        self.assembler.movsd_store_rsp("xmm1");
                        self.emit_float_expr(right, homes);
                        self.assembler.movsd_load_rsp("xmm1");
                        self.assembler.add_rsp(8);
                        self.depth -= 8;
                        self.assembler.ucomisd("xmm1", "xmm0");
                    }
                }
            }
        }
        match op {
            // The ordered combines stay inside rax (al with ah, the REX-less
            // high-byte form): a scratch write to cl would corrupt an outer
            // operation's operand parked in rcx across this evaluation.
            ">" => self.assembler.setcc("a"),
            ">=" => self.assembler.setcc("ae"),
            "<" => {
                self.assembler.setcc_reg("b", "al");
                self.assembler.setcc_ah("np");
                self.assembler.and_al_ah();
                self.assembler.movzx_from_al("rax");
            }
            "<=" => {
                self.assembler.setcc_reg("be", "al");
                self.assembler.setcc_ah("np");
                self.assembler.and_al_ah();
                self.assembler.movzx_from_al("rax");
            }
            "==" => {
                self.assembler.setcc_reg("e", "al");
                self.assembler.setcc_ah("np");
                self.assembler.and_al_ah();
                self.assembler.movzx_from_al("rax");
            }
            "!=" => {
                self.assembler.setcc_reg("ne", "al");
                self.assembler.setcc_ah("p");
                self.assembler.or_al_ah();
                self.assembler.movzx_from_al("rax");
            }
            other => unreachable!("float comparison {other} is not an operator"),
        }
    }

    /// A float comparison as a branch, in either polarity, with the same
    /// unordered-pair semantics as the value form.
    fn emit_float_compare_condition(&mut self, op: &str, left: &Expr, right: &Expr,
                                    target: &str, homes: &[(i64, &str)], when_true: bool) {
        let swapped = matches!(op, "<" | "<=");
        // The left operand rides xmm1 whatever its shape; the right operand is
        // consumed directly - a literal compares from its hoist register or
        // its `.rodata` memory, a name from a movapd of its home, and only a
        // compound expression pays xmm0 (with the left parked on the stack
        // while it evaluates, since its lowering may use xmm1).
        match crate::optimize::peel_parens(Some(left)).unwrap() {
            Expr::Name { slot, .. } if self.float_homes.iter()
                .find(|(found, _)| found == slot).is_some() => {
                let home = self.float_homes.iter()
                    .find(|(found, _)| found == slot)
                    .map(|(_, register)| *register).unwrap();
                self.assembler.movapd_reg("xmm1", home);
            }
            _ => self.emit_float_expr_into(left, "xmm1", homes),
        }
        // The right operand materializes into xmm0 unless it is a literal;
        // the match arms do the work, the bound value no longer matters. A
        // Name with an xmm home compares from its own register and fetches
        // nothing.
        let mut right_source: Option<String> = match crate::optimize::peel_parens(Some(right)).unwrap() {
            Expr::FLit { value, .. } => None,
            Expr::Name { slot, .. } => {
                let home = self.float_homes.iter()
                    .find(|(found, _)| found == slot)
                    .map(|(_, register)| *register);
                match home {
                    Some(found) => Some(found.to_string()),
                    None => {
                        self.assembler.movsd_load_rbp("xmm0", crate::codegen::slot_offset(*slot));
                        Some("xmm0".to_string())
                    }
                }
            }
            _ => {
                // A compound right operand: park the left, evaluate, recall.
                self.assembler.sub_rsp(8);
                self.depth += 8;
                self.assembler.movsd_store_rsp("xmm1");
                self.emit_float_expr(right, homes);
                self.assembler.movsd_load_rsp("xmm1");
                self.assembler.add_rsp(8);
                self.depth -= 8;
                Some("xmm0".to_string())
            }
        };
        // `>`/`>=` describe left against right (xmm1 against the source);
        // `<`/`<=` swap, describing right against left. An unordered pair's
        // flags (CF=1, ZF=1) answer exactly opposite under the swap: ja/jae
        // refuse it and jb/jbe take it, the polarity falsity-on-NaN demands.
        let right_flit = match crate::optimize::peel_parens(Some(right)).unwrap() {
            Expr::FLit { value, .. } => Some(*value),
            _ => None,
        };
        if let Some(value) = right_flit {
            let hoist = self.float_hoist_imm.get(&value.to_bits()).cloned();
            if swapped {
                // The right operand is the compare's destination, so a plain
                // literal must materialize first (memory cannot be the dst);
                // a hoisted literal compares from its own register.
                match hoist {
                    Some(home) => self.assembler.ucomisd(&home, "xmm1"),
                    None => {
                        let label = self.float_label(value);
                        self.assembler.movsd_load_rip("xmm0", &label);
                        self.assembler.ucomisd("xmm0", "xmm1");
                    }
                }
            } else if let Some(home) = hoist {
                // The literal is the source: its hoist register compares
                // directly.
                self.assembler.ucomisd("xmm1", &home);
            } else {
                // The literal's `.rodata` bytes as the source operand.
                let label = self.float_label(value);
                self.assembler.ucomisd_mem("xmm1", &label);
            }
        } else {
            // The right operand's register: its own home when it rode that,
            // otherwise xmm0. The swap makes the right the compare's
            // destination; any xmm register can be the destination.
            let right_reg = right_source.as_deref().unwrap_or("xmm0");
            if swapped {
                self.assembler.ucomisd(right_reg, "xmm1");
            } else {
                self.assembler.ucomisd("xmm1", right_reg);
            }
        }
        match (op, when_true) {
            (">", true) => self.assembler.jcc("a", target),
            (">", false) => self.assembler.jcc("be", target),
            (">=", true) => self.assembler.jcc("ae", target),
            (">=", false) => self.assembler.jcc("b", target),
            ("<", true) => self.assembler.jcc("a", target),
            ("<", false) => self.assembler.jcc("be", target),
            ("<=", true) => self.assembler.jcc("ae", target),
            ("<=", false) => self.assembler.jcc("b", target),
            // Equality has no single-cc shape: unordered sets ZF=1, so `je`
            // and `jne` both need the parity filter.
            ("==", true) => {
                let skipped = self.fresh("flt.cmp");
                self.assembler.jcc("p", &skipped);
                self.assembler.jcc("e", target);
                self.assembler.label(&skipped);
            }
            ("==", false) => {
                self.assembler.jcc("p", target);
                self.assembler.jcc("ne", target);
            }
            ("!=", true) => {
                self.assembler.jcc("p", target);
                self.assembler.jcc("ne", target);
            }
            ("!=", false) => {
                let skipped = self.fresh("flt.cmp");
                self.assembler.jcc("p", &skipped);
                self.assembler.jcc("e", target);
                self.assembler.label(&skipped);
            }
            other => unreachable!("float comparison {:?} is not an operator", other),
        }
    }

    /// Lower division by a positive power of two as a sign-fixup shift chain.
    fn try_emit_power_of_two_division(&mut self, op: &str, left: &Expr, right: &Expr,
                                      homes: &[(i64, &str)]) -> bool {
        if op != "/" && op != "%" {
            return false;
        }
        let Expr::IntLiteral { value: divisor, .. } =
            crate::optimize::peel_parens(Some(right)).unwrap() else { return false };
        if *divisor <= 0 {
            return false;
        }
        let power = (127 - (*divisor as u128).leading_zeros()) as u32;
        if power < 1 || power > 63 || (1i128 << power) != *divisor {
            return false;
        }
        self.emit_expression(left, homes);
        // cqo fills rdx with the dividend's sign (0 or all ones), and a logical shift
        // turns that into the truncation bias 0 or 2^k - 1 in one instruction instead
        // of the copy/sar/shr chain the earlier form spent on rcx.
        self.assembler.cqo();
        self.assembler.shift_imm(5, "rdx", (64 - power) as u8);
        self.assembler.binary(0x01, "rax", "rdx");
        if op == "/" {
            self.assembler.shift_imm(7, "rax", power as u8);
        } else {
            let mask = (1i128 << power) - 1;
            if mask <= 0x7FFFFFFF {
                self.assembler.arith_imm(4, "rax", mask as i64);
            } else {
                self.assembler.mov_imm64("rsi", mask as i64);
                self.assembler.binary(0x21, "rax", "rsi");
            }
            self.assembler.binary(0x29, "rax", "rdx");
        }
        true
    }

    /// Signed variable division with a guarded 32-bit fast path and a zero trap.
    /// On entry `rcx` holds the dividend and `rax` the divisor.
    fn emit_variable_division(&mut self, remainder: bool, nonnegative_divisor: bool) {
        self.assembler.test("rax");
        self.assembler.jcc("z", crate::runtime::DIV_ZERO_LABEL);
        let wide = self.fresh("div.wide");
        let done = self.fresh("div.wide.done");
        self.assembler.cmp_imm("rax", 2147483647);
        self.assembler.jcc("a", &wide);
        self.assembler.cmp_imm("rcx", 2147483647);
        self.assembler.jcc("a", &wide);
        self.assembler.mov_reg_reg("rsi", "rax");
        self.assembler.xor_zero("rdx");
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.divide32("rsi");
        if remainder {
            self.assembler.mov_reg_reg("rax", "rdx");
        }
        self.assembler.jmp(&done);
        self.assembler.label(&wide);
        if !nonnegative_divisor {
            let no_overflow = self.fresh("div.no_overflow");
            self.assembler.cmp_imm("rax", -1);
            self.assembler.jcc("nz", &no_overflow);
            self.assembler.mov_imm64("rsi", i64::MIN);
            self.assembler.cmp_reg_reg("rcx", "rsi");
            self.assembler.jcc("e", crate::runtime::DIV_ZERO_LABEL);
            self.assembler.label(&no_overflow);
        }
        self.assembler.mov_reg_reg("rsi", "rax");
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.cqo();
        self.assembler.divide("rsi", true);
        if remainder {
            self.assembler.mov_reg_reg("rax", "rdx");
        }
        self.assembler.label(&done);
    }

    /// Lower `x / d` or `x % d` for a positive literal divisor as a magic multiply.
    fn try_emit_magic_division(&mut self, op: &str, left: &Expr, right: &Expr,
                               homes: &[(i64, &str)]) -> bool {
        if op != "/" && op != "%" {
            return false;
        }
        let Expr::IntLiteral { value: divisor, .. } =
            crate::optimize::peel_parens(Some(right)).unwrap() else { return false };
        if *divisor < 2 {
            return false;
        }
        let Some((multiplier, shift)) = crate::codegen::magic_division_parameters(*divisor)
            else { return false };
        self.emit_expression(left, homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        match self.hoist_imm.get(&multiplier).cloned() {
            Some(home) => self.assembler.mov_reg_reg("rsi", &home),
            None => self.assembler.mov_imm64("rsi", multiplier as i64),
        }
        self.assembler.imul_high("rsi");
        // The helper reports the magic as `pattern - 2**64`. When that value is
        // below i64::MIN the loaded pattern is positive and the 2**64 wrap has
        // already added the dividend to the high half, so adding it again would
        // be wrong; only a negative pattern needs the add-shift correction.
        if (multiplier as u64) >> 63 == 1 {
            self.assembler.lea_scale("rax", "rdx", "rcx", 0, 0);
        } else {
            self.assembler.mov_reg_reg("rax", "rdx");
        }
        self.assembler.shift_imm(7, "rax", shift as u8);
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.shift_imm(7, "rdx", 63);
        self.assembler.binary(0x29, "rax", "rdx");
        if op == "/" {
            return true;
        }
        self.assembler.mov_reg_reg("rdx", "rax");
        match self.hoist_imm.get(divisor).cloned() {
            Some(home) => self.assembler.imul("rdx", &home),
            None => {
                self.assembler.mov_imm64("rsi", *divisor as i64);
                self.assembler.imul("rdx", "rsi");
            }
        }
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.binary(0x29, "rax", "rdx");
        true
    }

    /// General binary lowering into `rax`, mirroring Python's `_emit_binary` core.
    fn emit_binary(&mut self, op: &str, left: &Expr, right: &Expr,
                   homes: &[(i64, &str)]) {
        let arith: Option<u8> = match op {
            "+" => Some(0x01), "&" => Some(0x21), "|" => Some(0x09), "^" => Some(0x31),
            _ => None,
        };
        let imm_ext: Option<u8> = match op {
            "+" => Some(0), "-" => Some(5), "&" => Some(4), "|" => Some(1), "^" => Some(6),
            _ => None,
        };
        if op == "&" && self.delta_value == 0 {
            let mask_and_slot = match (crate::optimize::peel_parens(Some(left)).unwrap(),
                                       crate::optimize::peel_parens(Some(right)).unwrap()) {
                (Expr::IntLiteral { value, .. }, other) => Some((*value, other)),
                (other, Expr::IntLiteral { value, .. }) => Some((*value, other)),
                _ => None,
            };
            if let Some((mask, other)) = mask_and_slot {
                if matches!(mask, 255 | 65535) {
                    if let Some(slot) = expr_slot(other) {
                        if slot != self.delta_slot && slot != self.value_slot {
                            if let Some(home) = home_for(slot, homes) {
                                if home != "rax" {
                                    if mask == 255 {
                                        self.assembler.movzx_from8("rax", home);
                                    } else {
                                        self.assembler.movzx_from16("rax", home);
                                    }
                                    return;
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Expr::IntLiteral { value, .. } = right {
            if (op == "+" || op == "-") && *value >= -0x80000000 && *value <= 0x7FFFFFFF {
                if let Expr::Name { slot, .. } =
                    crate::optimize::peel_parens(Some(left)).unwrap() {
                    if let Some(home) = home_for(*slot, homes) {
                        let mut effective = if op == "-" { -*value } else { *value };
                        if *slot == self.delta_slot && self.delta_value != 0 {
                            effective -= self.delta_value as i128;
                        }
                        self.assembler.lea_imm("rax", home, effective as i64);
                        return;
                    }
                }
            }
            if *value >= -0x80000000 && *value <= 0x7FFFFFFF {
                if let Some(ext) = imm_ext {
                    self.emit_expression(left, homes);
                    self.assembler.arith_imm(ext, "rax", *value as i64);
                    return;
                }
            }
            if *value >= 0 && *value <= 63 {
                let ext = match op { "<<" => Some(4), ">>" => Some(7), _ => None };
                if let Some(ext) = ext {
                    self.emit_expression(left, homes);
                    self.assembler.shift_imm(ext, "rax", *value as u8);
                    return;
                }
            }
        }
        if op == "*" {
            if let Expr::Name { slot, .. } = left {
                if let (Some(home), Expr::IntLiteral { value, .. }) =
                    (home_for(*slot, homes), right) {
                    let scale = match *value { 3 => Some(1u8), 5 => Some(2), 9 => Some(3), _ => None };
                    if let Some(scale) = scale {
                        self.assembler.lea_scale("rax", home, home, scale, 0);
                        return;
                    }
                    if *value >= -2147483648 && *value <= 2147483647 {
                        self.assembler.imul_imm("rax", home, *value as i64);
                        return;
                    }
                }
            }
        }
        if op == "*" || arith.is_some() {
            if let Expr::Name { slot, .. } = crate::optimize::peel_parens(Some(left)).unwrap() {
                if let Some(left_home) = home_for(*slot, homes) {
                    if op != "*" || !expr_has_call(right) {
                        self.emit_expression(right, homes);
                        if op == "*" {
                            self.assembler.imul("rax", left_home);
                        } else {
                            self.assembler.binary(arith.unwrap(), "rax", left_home);
                        }
                        return;
                    }
                }
            }
        }
        let peeled_right = crate::optimize::peel_parens(Some(right)).unwrap();
        let mut right_home: Option<String> = None;
        if arith.is_some() || op == "-" || op == "*" {
            if let Expr::Name { slot, .. } = peeled_right {
                right_home = home_for(*slot, homes).map(str::to_string);
            } else if let Expr::IntLiteral { value, .. } = peeled_right {
                right_home = self.hoist_imm.get(value).cloned();
            }
        }
        if let Some(right_home) = right_home {
            self.emit_expression(left, homes);
            if op == "-" {
                self.assembler.binary(0x29, "rax", &right_home);
            } else if op == "*" {
                self.assembler.imul("rax", &right_home);
            } else if let Some(opcode) = arith {
                self.assembler.binary(opcode, "rax", &right_home);
            }
            return;
        }
        if op == "/" || op == "%" {
            let nonnegative = expr_slot(right)
                .is_some_and(|slot| self.nonnegative_slots.contains(&slot));
            if self.uses_rcx(right, homes) {
                self.emit_parked_left(left, right, homes);
            } else {
                self.emit_into(left, "rcx", homes);
                self.emit_expression(right, homes);
            }
            self.emit_variable_division(op == "%", nonnegative);
            return;
        }
        if op == "<<" || op == ">>" {
            if self.uses_rcx(right, homes) {
                self.emit_parked_left(left, right, homes);
            } else if !self.emit_left_into(left, "rcx", homes) {
                self.emit_expression(left, homes);
                self.assembler.mov_reg_reg("rcx", "rax");
                self.emit_expression(right, homes);
            } else {
                self.emit_expression(right, homes);
            }
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.mov_reg_reg("rax", "rcx");
            self.assembler.mov_reg_reg("rcx", "rsi");
            self.assembler.shift_cl(if op == "<<" { 4 } else { 7 });
            return;
        }
        let mut hold: &'static str = "rcx";
        if expr_has_call(right) {
            self.emit_parked_left(left, right, homes);
        } else if !matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
            Expr::Name { .. } | Expr::IntLiteral { .. })
            // r10 and r11 double as extra homes; a home register is never a temporary.
            && self.temporaries + self.extra_homes.len() < 2 {
            hold = ["r11", "r10"][self.temporaries];
            self.emit_into(left, hold, homes);
            self.temporaries += 1;
            self.emit_expression(right, homes);
            self.temporaries -= 1;
        } else {
            self.emit_expression(left, homes);
            // rcx parks the left operand, so an operand whose own lowering writes rcx
            // (a division, a variable shift or a call) must not be evaluated over it.
            if self.uses_rcx(right, homes) {
                self.assembler.push("rax");
                self.depth += 8;
                self.emit_expression(right, homes);
                self.assembler.pop("rcx");
                self.depth -= 8;
            } else {
                self.assembler.mov_reg_reg("rcx", "rax");
                self.emit_expression(right, homes);
            }
        }
        match op {
            "+" | "&" | "|" | "^" => self.assembler.binary(arith.unwrap(), "rax", hold),
            "-" => {
                if hold != "rcx" {
                    self.assembler.mov_reg_reg("rcx", hold);
                }
                self.assembler.binary(0x29, "rcx", "rax");
                self.assembler.mov_reg_reg("rax", "rcx");
            }
            "*" => self.assembler.imul("rax", hold),
            // A relation used as a value yields 0 or 1 (SPEC.md line 112), so the
            // flags `cmp left, right` produces are materialised with setcc.
            "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                let condition = match op {
                    "==" => "e", "!=" => "ne", "<" => "l", "<=" => "le",
                    ">" => "g", _ => "ge",
                };
                self.assembler.cmp_reg_reg(hold, "rax");
                self.assembler.setcc(condition);
            }
            _ => {}
        }
    }

    /// Emit `left && right` or `left || right` as a short-circuit value: 0 or 1.
    fn emit_logical_value(&mut self, op: &str, left: &Expr, right: &Expr,
                          homes: &[(i64, &str)]) {
        let done = self.fresh("logic.done");
        let short = self.fresh("logic.short");
        self.emit_expression(left, homes);
        self.assembler.test("rax");
        if op == "&&" {
            self.assembler.jcc("z", &short);
            self.emit_expression(right, homes);
            self.assembler.test("rax");
            self.assembler.setcc("ne");
            self.assembler.jmp(&done);
            self.assembler.label(&short);
            self.assembler.xor_zero("rax");
        } else {
            self.assembler.jcc("nz", &short);
            self.emit_expression(right, homes);
            self.assembler.test("rax");
            self.assembler.setcc("ne");
            self.assembler.jmp(&done);
            self.assembler.label(&short);
            self.assembler.mov_imm64("rax", 1);
        }
        self.assembler.label(&done);
    }

    /// Lower a constant-delta self-call as a pure-text copy of the current body.
    /// Emit one inlined copy of the pair-mode body with an accumulated first-parameter delta.
    fn emit_pair_body_copy(&mut self, delta: i64, homes: &[(i64, &str)]) {
        let saved_epilogue = self.epilogue.clone();
        let saved_delta = self.delta_value;
        let saved_depth = self.inline_depth;
        self.epilogue = self.fresh(&format!(
            "{}.pair", crate::codegen::function_label(&self.current_name)));
        self.delta_value -= delta;
        self.inline_depth += 1;
        let body = std::rc::Rc::clone(&self.current_body);
        for (index, statement) in body.statements.iter().enumerate() {
            self.emit_statement(statement, index + 1 == body.statements.len(), homes);
        }
        self.assembler.label(&self.epilogue);
        self.epilogue = saved_epilogue;
        self.delta_value = saved_delta;
        self.inline_depth = saved_depth;
    }

    /// Lower `f(m - delta, n - 1)` as a counted chain loop around one pair copy.
    fn emit_pair_chain_loop(&mut self, homes: &[(i64, &str)]) {
        let Some(value_home) = home_for(self.value_slot, homes).map(str::to_string) else { return };
        let top = self.fresh("pair.loop");
        let exit = self.fresh("pair.exit");
        let nested = self.chain_loop_depth > 0;
        if nested {
            self.assembler.push("r13");
        }
        self.chain_loop_depth += 1;
        self.assembler.mov_reg_reg("r13", &value_home);
        self.assembler.mov_imm64(&value_home, 1);
        let padding = (16 - self.assembler.here() % 16) % 16;
        if padding > 0 {
            self.assembler.nop_pad(padding);
        }
        self.assembler.label(&top);
        self.assembler.cmp_imm("r13", 0);
        self.assembler.jcc("e", &exit);
        self.emit_pair_body_copy(-1, homes);
        self.assembler.mov_reg_reg(&value_home, "rax");
        self.assembler.sub_imm("r13", 1);
        self.assembler.jcc("nz", &top);
        self.assembler.label(&exit);
        self.assembler.mov_reg_reg("rax", &value_home);
        self.chain_loop_depth -= 1;
        if nested {
            self.assembler.pop("r13");
        }
    }

    /// Lower a two-parameter self-call as a pure-text pair copy.
    fn emit_pair_self_call(&mut self, delta: i64, value: &Expr, homes: &[(i64, &str)]) {
        let Some(value_home) = home_for(self.value_slot, homes).map(str::to_string) else { return };
        let value = crate::optimize::peel_parens(Some(value)).unwrap();
        // A step of exactly `n - 1` is the chain loop's counted iteration.
        if let Expr::Binary {op, children, ..} = value {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            if op == "-" && expr_slot(left) == Some(self.value_slot)
                && matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
                    Expr::IntLiteral { value, .. } if *value == 1) {
                self.emit_pair_chain_loop(homes);
                return;
            }
            if op == "+" || op == "-" {
                if let Expr::IntLiteral { value: amount, .. } =
                    crate::optimize::peel_parens(Some(right)).unwrap() {
                    let effective = if op == "-" { -*amount } else { *amount };
                    self.assembler.lea_imm(&value_home, &value_home, effective as i64);
                    self.emit_pair_body_copy(delta, homes);
                    return;
                }
            }
        }
        if let Expr::Call { .. } = value {
            self.emit_expression(value, homes);
            self.assembler.mov_reg_reg(&value_home, "rax");
        }
        self.emit_pair_body_copy(delta, homes);
    }

    fn emit_delta_self_call(&mut self, delta: i64, homes: &[(i64, &str)]) {
        let saved_epilogue = self.epilogue.clone();
        let saved_value = self.delta_value;
        let saved_depth = self.inline_depth;
        let label = self.fresh(&format!("{}.delta", function_label(&self.current_name)));
        self.epilogue = label;
        self.inline_depth += 1;
        self.delta_value -= delta;
        let body = std::rc::Rc::clone(&self.current_body);
        self.emit_block(&body, true, homes);
        self.assembler.label(&self.epilogue);
        self.epilogue = saved_epilogue;
        self.delta_value = saved_value;
        self.inline_depth = saved_depth;
    }

    /// Lower a promoted `read_char` into `rax`; `done` lets a caller own the join label.
    fn emit_read_char_into(&mut self, done: Option<&str>) -> bool {
        let (Some(base), Some(cursor)) = (self.stdin_base.clone(), self.stdin_cursor.clone()) else {
            return false;
        };
        let have = self.fresh("readchar.cursor.have");
        let done: std::rc::Rc<str> = done.map(std::rc::Rc::from)
            .unwrap_or_else(|| self.fresh("readchar.cursor.done"));
        if let Some(count) = self.stdin_count.clone() {
            self.assembler.cmp_reg_reg(&cursor, &count);
        } else {
            self.assembler.cmp_reg_rip(&cursor, crate::runtime::STDIN_COUNT_LABEL);
        }
        self.assembler.jcc("b", &have);
        self.assembler.mov_store_rip(&cursor, crate::runtime::STDIN_CURSOR_LABEL);
        self.call_site(crate::runtime::READ_CHAR_LABEL);
        self.assembler.mov_load_rip(&cursor, crate::runtime::STDIN_CURSOR_LABEL);
        if let Some(count) = self.stdin_count.clone() {
            self.assembler.mov_load_rip(&count, crate::runtime::STDIN_COUNT_LABEL);
        }
        self.assembler.jmp(&done);
        self.assembler.label(&have);
        self.assembler.movzx_load8_sib("rax", &base, &cursor);
        self.assembler.add_imm(&cursor, 1);
        if done.starts_with("readchar.cursor.done") {
            self.assembler.label(&done);
        }
        true
    }

    /// Copy a copy-free callee into this call site instead of emitting a machine call.
    /// Whether a call to `name` here is guaranteed to inline: the same refusal
    /// conditions `try_emit_foreign_inline` applies, checked without emitting.
    /// The caller-side argument binding skips an aliased parameter only when
    /// this answers true, so a refused inline can never leave an argument
    /// register holding garbage.
    fn foreign_inline_possible(&self, name: &str, arguments: &[Expr],
                               homes: &[(i64, &str)]) -> bool {
        if self.returns_float(name) { return false; }
        if self.inline_depth >= 7 || name == self.current_name {
            return false;
        }
        let Some(callee) = self.function_index.get(name).map(|index| &self.functions[*index])
            else { return false };
        let parameters = callee.parameters.len();
        if parameters == 0 || parameters > 4
            || callee.slots > crate::codegen::HOME_REGISTERS.len() {
            return false;
        }
        if !body_is_copy_free(&callee.body) {
            return false;
        }
        let caller_homes: Vec<&str> = homes.iter().map(|(_, register)| *register).collect();
        let reserved: Vec<&str> = caller_homes.iter().copied()
            .chain(self.hoist_homes.iter().copied())
            .collect();
        self.foreign_inline_registers(callee, &caller_homes, &reserved).is_some()
    }

    /// The register plan for inlining `callee` at this call site: whether the
    /// body rebinds a parameter, each slot's guest home, the caller homes that
    /// must be spilled, and the parameters relocated out of the scratch
    /// argument registers. `None` refuses the inline. Shared by the emitter
    /// and by `foreign_inline_possible`, so the two cannot drift.
    fn foreign_inline_registers<'g>(&self, callee: &crate::syntax::Function,
                                caller_homes: &[&'g str],
                                reserved: &[&str])
        -> Option<(bool, Vec<&'g str>, Vec<&'g str>, Vec<(usize, &'g str)>)> {
        let parameters = callee.parameters.len();
        let rebinds = rebinds_parameters(&callee.body, parameters);
        let mut guest: Vec<&str>;
        let mut spill: Vec<&str> = Vec::new();
        // Parameters moved out of a scratch argument register into a spare home.
        let mut relocated: Vec<(usize, &str)> = Vec::new();
        if rebinds {
            let free: Vec<&str> = crate::codegen::HOME_REGISTERS.iter()
                .filter(|register| !reserved.iter().any(|found| *found == **register)).copied().collect();
            let mut pool = free;
            pool.extend(caller_homes.iter().copied());
            guest = pool.into_iter().take(callee.slots).collect();
            spill = caller_homes.iter().copied().filter(|home| guest.contains(home)).collect();
        } else {
            let entry: Vec<&str> = crate::codegen::ARGUMENT_REGISTERS
                .iter().take(parameters).copied().collect();
            let mut spare: Vec<&str> = crate::codegen::HOME_REGISTERS.iter()
                .filter(|register| !reserved.iter().any(|found| *found == **register)
                    && !entry.contains(register))
                .copied().collect();
            let locals = callee.slots - parameters;
            if spare.len() < locals {
                return None;
            }
            let after_locals = spare.split_off(locals);
            guest = entry;
            guest.extend(spare);
            // rcx and rdx are lowering scratch (a parked operand, a shift count, an array
            // fill), so a parameter must not live in them across the copy (ADR-223).
            let mut relocations = after_locals.into_iter();
            for index in 0..parameters.min(2) {
                let Some(register) = relocations.next() else { return None };
                relocated.push((index, register));
            }
        }
        if guest.len() < callee.slots {
            return None;
        }
        Some((rebinds, guest, spill, relocated))
    }

    fn try_emit_foreign_inline(&mut self, name: &str, arguments: &[Expr], homes: &[(i64, &str)]) -> bool {
        if self.returns_float(name) { return false; }
        if self.inline_depth >= 7 || name == self.current_name {
            return false;
        }
        // The program slice outlives the generator borrow, so the callee is used
        // by reference: cloning every candidate function's AST on every call site
        // was the hot spot the profile found (ADR-558).
        let functions = self.functions;
        let Some(index) = self.function_index.get(name).copied()
            else { return false };
        let callee = &functions[index];
        // An `[N]i64` parameter receives an address, not a value: the copy
        // machinery moves argument values only, so such callees are not inlined.
        if callee.parameters.iter().any(|p| p.array_size.is_some()) {
            return false;
        }
        // A slice parameter or return is two words; the copy machinery moves one
        // word per parameter, so slice callees always take the real call (ADR-391).
        if callee.return_type.starts_with("[]")
            || (self.struct_first.allows(&callee.return_type)
                && self.struct_slots.contains_key(&callee.return_type))
            || (self.enum_first.allows(&callee.return_type)
                && self.enum_slots.contains_key(&callee.return_type))
            || callee.parameters.iter().any(|p| {
                p.type_name.starts_with("[]")
                    || (self.struct_first.allows(&p.type_name)
                        && self.struct_slots.contains_key(&p.type_name))
                    || (self.enum_first.allows(&p.type_name)
                        && self.enum_slots.contains_key(&p.type_name))
            })
        {
            return false;
        }
        let parameters = callee.parameters.len();
        if parameters == 0 || parameters > 4 || callee.slots > crate::codegen::HOME_REGISTERS.len() {
            return false;
        }
        if !body_is_copy_free(&callee.body) {
            return false;
        }
        let caller_homes: Vec<&str> = homes.iter().map(|(_, register)| *register).collect();
        let reserved: Vec<&str> = caller_homes.iter().copied()
            .chain(self.hoist_homes.iter().copied())
            .collect();
        let Some((rebinds, mut guest, spill, mut relocated)) =
            self.foreign_inline_registers(&callee, &caller_homes, &reserved)
            else { return false };
        let copy_home = self.copy_home.clone();
        let copy_return = if !rebinds
            && callee.body.statements.last().is_some_and(|s| matches!(s, Stmt::Return { .. }))
            && copy_home.as_ref().is_some_and(|home| !spill.iter().any(|h| *h == home)) {
            copy_home.clone()
        } else {
            None
        };
        let mut return_slot: Option<i64> = None;
        if let Some(copy_home) = &copy_home {
            if let Some(Stmt::Return { value, .. }) = callee.body.statements.last() {
                if let Expr::Name { slot, .. } =
                    crate::optimize::peel_parens(Some(value)).unwrap() {
                    let slot = *slot;
                    // An argument living in the destination home may be aliased as a
                    // parameter; writing the return slot there would clobber it.
                    let argument_in_destination = arguments.iter().any(|argument| {
                        expr_slot(argument).and_then(|found| home_for(found, homes))
                            == Some(copy_home.as_str())
                    });
                    // A spilled destination is popped back over the result, and a
                    // destination already in the guest map would serve two slots.
                    let destination_borrowed = spill.iter().any(|home| home == copy_home)
                        || guest.contains(&copy_home.as_str());
                    if slot >= parameters as i64 && slot >= 0 && (slot as usize) < guest.len()
                        && !destination_borrowed
                        && !argument_in_destination
                        && assigned_slots(&callee.body).contains(&slot) {
                        return_slot = Some(slot);
                    }
                }
            }
        }
        if let (Some(slot), Some(copy_home)) = (return_slot, &copy_home) {
            guest[slot as usize] = copy_home.as_str();
        }
        // Whenever the result is routed to the destination home, every return of the
        // copy writes that home and the caller must not store rax over it (ADR-223).
        let copy_return = if return_slot.is_some() { copy_home.clone() } else { copy_return };
        if copy_return.is_some() {
            self.copy_home_used = true;
        }
        let mut shift_plan: SmallMap<i64, (String, u32)> = SmallMap::new();
        if !rebinds {
            for (index, argument) in arguments.iter().take(parameters).enumerate() {
                let Expr::Binary {op, children, ..} =
                    crate::optimize::peel_parens(Some(argument)).unwrap() else { continue };
                    let crate::syntax::ExprPair { left: left, right: right } = &**children;
                if op != ">>" {
                    continue;
                }
                let count = match crate::optimize::peel_parens(Some(right)).unwrap() {
                    Expr::IntLiteral { value, .. } if *value >= 1 && *value <= 31 => *value as u32,
                    _ => continue,
                };
                let Some(source_slot) = expr_slot(left) else { continue };
                let Some(source_home) = home_for(source_slot, homes).map(str::to_string)
                    else { continue };
                if spill.iter().any(|home| *home == source_home) {
                    continue;
                }
                if parameter_single_shift_use(&callee.body, index as i64, count as i64) {
                    shift_plan.insert(index as i64, (source_home, count));
                }
            }
        }
        let mut aliases: SmallMap<i64, String> = SmallMap::new();
        if !rebinds && self.delta_value == 0 && self.value_slot < 0 {
            for (index, argument) in arguments.iter().take(parameters).enumerate() {
                if shift_plan.contains_key(&(index as i64)) {
                    continue;
                }
                if let Expr::Name { slot, .. } =
                    crate::optimize::peel_parens(Some(argument)).unwrap() {
                    if let Some(home) = home_for(*slot, homes) {
                        if !spill.iter().any(|borrowed| *borrowed == home) {
                            aliases.insert(index as i64, home.to_string());
                        }
                    }
                }
            }
        }
        for (index, home) in &aliases {
            guest[*index as usize] = home.as_str();
        }
        // An aliased or shift-fused parameter never occupies its argument register.
        relocated.retain(|(index, _)| {
            !aliases.contains_key(&(*index as i64)) && !shift_plan.contains_key(&(*index as i64))
        });
        for (index, register) in &relocated {
            guest[*index] = register;
        }
        let saved = (
            self.current_name.clone(), std::rc::Rc::clone(&self.current_body), self.epilogue.clone(),
            self.inline_depth, self.delta_slot, self.delta_value,
            self.hoist_plans.clone(), self.hoist_imm.clone(), self.hoist_homes.clone(),
            self.string_bounds.clone(), self.stdin_base.clone(), self.stdin_cursor.clone(),
            self.stdin_count.clone(), self.arrays.clone(), self.shift_through.clone(),
            self.copy_return.clone(), self.ref_arrays.clone(), self.float_arrays.clone(),
        );
        self.current_name = callee.name.clone();
        self.current_body = std::rc::Rc::new(callee.body.clone());
        self.epilogue = self.fresh(&format!("{}.copy", crate::codegen::function_label(name)));
        self.inline_depth += 1;
        self.delta_slot = -1;
        self.delta_value = 0;
        self.hoist_plans.clear();
        self.hoist_imm.clear();
        self.hoist_homes.clear();
        self.string_bounds.clear();
        self.stdin_base = None;
        self.stdin_cursor = None;
        self.stdin_count = None;
        self.arrays.clear();
        self.ref_arrays.clear();
        self.float_arrays.clear();
        collect_arrays(&callee.body, &mut self.arrays);
        collect_float_arrays(&callee.body, &mut self.float_arrays);
        for parameter in callee.parameters.iter()
            .filter(|p| p.array_size.is_some() && p.type_name == "f64")
        {
            self.float_arrays.insert(parameter.slot);
        }
        self.shift_through = shift_plan.clone();
        self.copy_return = copy_return;
        for home in &spill {
            self.assembler.push(home);
        }
        for (index, register) in &relocated {
            self.assembler.mov_reg_reg(register, crate::codegen::ARGUMENT_REGISTERS[*index]);
        }
        let guest_homes: Vec<(i64, &str)> = guest.iter().enumerate()
            .map(|(slot, register)| (slot as i64, *register)).collect();
        if rebinds {
            for (index, register) in guest.iter().take(parameters).enumerate() {
                if shift_plan.contains_key(&(index as i64)) {
                    continue;
                }
                self.assembler.mov_reg_reg(register, crate::codegen::ARGUMENT_REGISTERS[index]);
            }
        }
        let assigned = assigned_slots(&callee.body);
        for slot in parameters..callee.slots {
            if !assigned.contains(&(slot as i64)) {
                self.assembler.xor_zero(guest[slot]);
            }
        }
        let statements = &callee.body.statements;
        if !statements.last().is_some_and(|last| matches!(last, Stmt::Return { .. })) {
            self.assembler.mov_imm64("rax", 0);
        }
        for (index, statement) in statements.iter().enumerate() {
            self.emit_statement(statement, index + 1 == statements.len(), &guest_homes);
        }
        let epilogue = self.epilogue.clone();
        self.assembler.label(&epilogue);
        for home in spill.iter().rev() {
            self.assembler.pop(home);
        }
        self.current_name = saved.0;
        self.current_body = saved.1;
        self.epilogue = saved.2;
        self.inline_depth = saved.3;
        self.delta_slot = saved.4;
        self.delta_value = saved.5;
        self.hoist_plans = saved.6;
        self.hoist_imm = saved.7;
        self.hoist_homes = saved.8;
        self.string_bounds = saved.9;
        self.stdin_base = saved.10;
        self.stdin_cursor = saved.11;
        self.stdin_count = saved.12;
        self.arrays = saved.13;
        self.shift_through = saved.14;
        self.copy_return = saved.15;
        self.ref_arrays = saved.16;
        self.float_arrays = saved.17;
        true
    }

    /// Arguments whose value is fused into a parameter's sole `<<` use in the copy (bitmask).
    fn shift_through_skips(&self, name: &str, arguments: &[Expr],
                           homes: &[(i64, &str)]) -> u8 {
        let mut skips = 0u8;
        let Some(callee) = self.function_index.get(name).map(|index| &self.functions[*index])
            else { return skips };
        if rebinds_parameters(&callee.body, callee.parameters.len())
            || !body_is_copy_free(&callee.body)
            || callee.parameters.len() != arguments.len() {
            return skips;
        }
        let aliasable = self.delta_value == 0 && self.value_slot < 0;
        for (index, argument) in arguments.iter().enumerate() {
            if aliasable {
                if let Expr::Name { slot, .. } =
                    crate::optimize::peel_parens(Some(argument)).unwrap() {
                    if home_for(*slot, homes).is_some() && index < 8 {
                        skips |= 1u8 << index;
                    }
                    continue;
                }
            }
            let Expr::Binary {op, children, ..} =
                crate::optimize::peel_parens(Some(argument)).unwrap() else { continue };
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
            if op != ">>" {
                continue;
            }
            let count = match crate::optimize::peel_parens(Some(right)).unwrap() {
                Expr::IntLiteral { value, .. } if *value >= 1 && *value <= 31 => *value as u32,
                _ => continue,
            };
            let Some(source_slot) = expr_slot(left) else { continue };
            if home_for(source_slot, homes).is_none() {
                continue;
            }
            if parameter_single_shift_use(&callee.body, index as i64, count as i64) && index < 8 {
                skips |= 1u8 << index;
            }
        }
        skips
    }

    /// Load a rotate count into rcx without disturbing any home register.
    fn rotate_count_into_rcx(&mut self, count: &Expr, homes: &[(i64, &str)]) {
        let mut count = crate::optimize::peel_parens(Some(count)).unwrap();
        if let Expr::Binary {op, children, ..} = count {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            if op == "&" {
                if let Expr::IntLiteral { value: mask, .. } =
                    crate::optimize::peel_parens(Some(right)).unwrap()
                {
                    if *mask & 63 == 63 {
                        count = crate::optimize::peel_parens(Some(left)).unwrap();
                    }
                }
            }
        }
        match count {
            Expr::IntLiteral { value: number, .. } => self.emit_literal(*number, "rcx"),
            Expr::Name { slot, .. } => match home_for(*slot, homes) {
                Some(home) if home != "rcx" => self.assembler.mov_reg_reg("rcx", home),
                Some(_) => {}
                None => self.load_slot(*slot, "rcx", homes),
            },
            other => {
                self.emit_expression(other, homes);
                self.assembler.mov_reg_reg("rcx", "rax");
            }
        }
    }

    /// True when the count can be loaded into rcx before the value is evaluated.
    fn rotate_count_is_simple(count: &Expr) -> bool {
        let count = crate::optimize::peel_parens(Some(count)).unwrap();
        let peeled = if let Expr::Binary { op, children, .. } = count {
            let crate::syntax::ExprPair { left, right } = &**children;
            if op == "&" {
                match crate::optimize::peel_parens(Some(right)).unwrap() {
                    Expr::IntLiteral { value: mask, .. } if *mask & 63 == 63 =>
                        crate::optimize::peel_parens(Some(left)).unwrap(),
                    _ => count,
                }
            } else {
                count
            }
        } else {
            count
        };
        matches!(peeled, Expr::Name { .. } | Expr::IntLiteral { .. })
    }

    /// Lower a `leaf_binary_shape` into the destination register, leaving rax
    /// untouched so it can hold the other operand of a builtin's fast path.
    fn emit_leaf_binary_into(&mut self, expression: &Expr, destination: &str,
                             homes: &[(i64, &str)]) -> bool {
        let Expr::Binary { op, children, .. } = expression else { return false };
        let crate::syntax::ExprPair { left, right } = &**children;
        let l = crate::optimize::peel_parens(Some(left)).unwrap();
        let r = crate::optimize::peel_parens(Some(right)).unwrap();
        let opcode = match op.as_str() {
            "+" => 0x01, "-" => 0x29, "&" => 0x21, "|" => 0x09, "^" => 0x31,
            // A literal shift lowers in place below (the arms at the tail);
            // it must never be reversed, since the shift count is the literal.
            "<<" | ">>" => 0,
            _ => return false,
        };
        let (first, second, reversed) = if matches!(r, Expr::IntLiteral { .. }) {
            (l, r, false)
        } else if matches!(l, Expr::IntLiteral { .. }) {
            if matches!(op.as_str(), "<<" | ">>") { return false; }
            (r, l, true)
        } else {
            return false;
        };
        let Expr::IntLiteral { value, .. } = second else { return false };
        if op.as_str() == "-" && reversed {
            // K - x: the literal becomes the destination's first value.
            self.emit_literal(*value, destination);
            if let Expr::Name { slot, .. } = first {
                if let Some(home) = home_for(*slot, homes) {
                    self.assembler.binary(0x29, destination, home);
                    return true;
                }
            }
            return false;
        }
        if reversed && opcode == 0x29 {
            return false;
        }
        if !self.emit_left_into(first, destination, homes) {
            return false;
        }
        match op.as_str() {
            "<<" => {
                if !(0..=63).contains(value) { return false; }
                self.assembler.shift_imm(4, destination, *value as u8);
            }
            ">>" => {
                if !(0..=63).contains(value) { return false; }
                self.assembler.shift_imm(7, destination, *value as u8);
            }
            _ => {
                if (-0x80000000..=0x7FFFFFFF).contains(value) {
                    let ext = match opcode {
                        0x01 => 0, 0x29 => 5, 0x21 => 4, 0x09 => 1, _ => 6,
                    };
                    self.assembler.arith_imm(ext, destination, *value as i64);
                } else if opcode != 0x29 {
                    // A hoisted literal already sits in a spare home; combine
                    // from it instead of re-materialising the constant in the
                    // loop body on every iteration.
                    if let Some(home) = self.hoist_imm.get(value).cloned() {
                        self.assembler.binary(opcode, destination, &home);
                    } else {
                        self.assembler.mov_imm64("r9", *value as i64);
                        self.assembler.binary(opcode, destination, "r9");
                    }
                } else {
                    return false;
                }
            }
        }
        true
    }

    /// Evaluate one value into the requested register: rax keeps the plain
    /// expression path, any other register uses the in-place lowering.
    fn emit_value_into(&mut self, value: &Expr, destination: &str,
                       homes: &[(i64, &str)]) -> bool {
        if destination == "rax" {
            self.emit_expression(value, homes);
            return true;
        }
        if self.emit_left_into(value, destination, homes) {
            return true;
        }
        self.emit_expression(value, homes);
        self.assembler.mov_reg_reg(destination, "rax");
        true
    }

    /// Bind a two-argument builtin's second argument in place into rcx using
    /// only forms that write rcx: home copies, stack-slot loads, immediate
    /// arithmetic and immediate shifts. Any other shape returns false and the
    /// caller takes the generic bind, which evaluates through rax. rcx must be
    /// free when this runs — it is, because a builtin lowering emits its bind
    /// before anything else, and no hoist home is ever rcx.
    fn bind_second_into_rcx(&mut self, expression: &Expr,
                            homes: &[(i64, &str)]) -> bool {
        let expr = crate::optimize::peel_parens(Some(expression)).unwrap();
        match expr {
            Expr::IntLiteral { value, .. } => {
                self.emit_literal(*value, "rcx");
                true
            }
            Expr::Name { slot, .. } => {
                self.load_slot(*slot, "rcx", homes);
                true
            }
            Expr::Binary { op, children, .. } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                let l = crate::optimize::peel_parens(Some(left)).unwrap();
                let r = crate::optimize::peel_parens(Some(right)).unwrap();
                match op.as_str() {
                    "+" | "-" | "&" | "|" | "^" => {
                        let ext = match op.as_str() {
                            "+" => 0, "-" => 5, "&" => 4, "|" => 1, _ => 6,
                        };
                        if let Expr::IntLiteral { value, .. } = r {
                            if (-0x80000000..=0x7FFFFFFF).contains(value)
                                && self.bind_second_into_rcx(l, homes) {
                                self.assembler.arith_imm(ext, "rcx", *value as i64);
                                return true;
                            }
                            return false;
                        }
                        // +, &, | and ^ are commutative, so a literal on the
                        // left binds the same way.
                        if op.as_str() != "-" {
                            if let Expr::IntLiteral { value, .. } = l {
                                if (-0x80000000..=0x7FFFFFFF).contains(value)
                                    && self.bind_second_into_rcx(r, homes) {
                                    self.assembler.arith_imm(ext, "rcx", *value as i64);
                                    return true;
                                }
                            }
                        }
                        false
                    }
                    ">>" | "<<" => {
                        if let Expr::IntLiteral { value, .. } = r {
                            if (0..=63).contains(value)
                                && self.bind_second_into_rcx(l, homes) {
                                self.assembler.shift_imm(
                                    if op == "<<" { 4 } else { 7 }, "rcx", *value as u8);
                                return true;
                            }
                        }
                        false
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Lower a rotate into a destination register, setting rcx first when that is safe.
    /// Extension 0 is ROL and 1 is ROR.
    fn emit_rotate_into(&mut self, value: &Expr, count: &Expr, destination: &str,
                        homes: &[(i64, &str)], extension: u8) {
        if Self::rotate_count_is_simple(count)
            && destination != "rcx"
            && !self.uses_rcx(value, homes)
        {
            self.rotate_count_into_rcx(count, homes);
            self.emit_value_into(value, destination, homes);
            self.assembler.rotate_cl_reg(destination, extension);
            return;
        }
        // The value parks on the stack instead of living in the destination:
        // writing the destination first would feed the count's read a clobbered
        // slot whenever the count itself names the destination (rotl(x, d)
        // assigned to d). The count's original value must survive the value's
        // lowering, so the value only reaches the destination after the count
        // is in rcx.
        self.emit_expression(value, homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_expression(count, homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.pop(destination);
        self.depth -= 8;
        self.assembler.rotate_cl_reg(destination, extension);
    }

    /// Lower a one-argument bit builtin straight into a destination register.
    /// popcount is a runtime call, so it keeps the rax path.
    fn try_emit_builtin_into(&mut self, name: &str, arguments: &[Expr],
                            destination: &str, homes: &[(i64, &str)]) -> bool {
        match name {
            "clz" | "ctz" | "bswap" | "popcount" if arguments.len() == 1 => {
                if destination != "rax"
                    && !matches!(crate::optimize::peel_parens(Some(&arguments[0])).unwrap(),
                        Expr::Name { .. } | Expr::IntLiteral { .. } | Expr::Binary { .. })
                {
                    return false;
                }
                self.emit_value_into(&arguments[0], destination, homes);
                match name {
                    "clz" => self.assembler.lzcnt(destination, destination),
                    "ctz" => self.assembler.tzcnt(destination, destination),
                    "popcount" => self.assembler.popcnt(destination, destination),
                    _ => self.assembler.bswap(destination),
                }
                true
            }
            // The rotate count travels in cl, so rcx cannot also receive the result.
            "rotl" if arguments.len() == 2 && destination != "rcx" => {
                self.emit_rotate_into(&arguments[0], &arguments[1], destination, homes, 0);
                true
            }
            // abs and saturating_abs evaluate their one argument, then fold in
            // place; rcx (abs's copy) and rdx/r8 (the saturating bound) are
            // scratch and never the destination.
            "abs" | "saturating_abs" if arguments.len() == 1 && destination != "rcx" => {
                self.emit_value_into(&arguments[0], destination, homes);
                if name == "abs" {
                    self.assembler.mov_reg_reg("rcx", destination);
                    self.assembler.unary(3, destination);
                    self.assembler.cmov("s", destination, "rcx");
                } else {
                    self.assembler.xor_zero("rdx");
                    self.assembler.binary(0x29, "rdx", destination);
                    self.assembler.mov_imm64("r8", i64::MAX);
                    self.assembler.cmov("o", "rdx", "r8");
                    self.assembler.test(destination);
                    self.assembler.cmov("ns", "rdx", destination);
                    self.assembler.mov_reg_reg(destination, "rdx");
                }
                true
            }
            // Two-argument CMOV forms. A home destination takes both operands
            // through rax and rcx; an rax destination (a call on the right of
            // an add chain) still skips the push/pop pair when the second
            // operand lands in rcx without touching rax, so it must be a name
            // or a literal.
            "min" | "max" | "abs_diff" | "saturating_add" | "saturating_sub"
            if arguments.len() == 2 => {
                let second = crate::optimize::peel_parens(Some(&arguments[1])).unwrap();
                // A constant already sitting in a callee-saved home is read in
                // place instead of being rebound into rcx first: in the abs_diff
                // benchmark loop that rebind is one dead move of eighteen per
                // iteration (ADR-628). The destination is written first, so the
                // home must not be the destination itself.
                let home_second = match second {
                    Expr::IntLiteral { value, .. } => self
                        .hoist_imm
                        .get(value)
                        .cloned()
                        .filter(|home| {
                            home != destination
                                && matches!(home.as_str(), "rbx" | "r12" | "r13" | "r14" | "r15")
                        }),
                    _ => None,
                };
                let second_reg: &str = home_second.as_deref().unwrap_or("rcx");
                if destination == "rax" {
                    let ok = matches!(second, Expr::Name { .. } | Expr::IntLiteral { .. })
                        || (matches!(second, Expr::Binary { .. }) && leaf_binary_shape(second));
                    if !ok {
                        return false;
                    }
                } else if !crate::codegen::HOME_REGISTERS.contains(&destination)
                    // The destination is written first, so a later argument
                    // that reads its slot would read the new value, not the
                    // old one (the same rule try_emit_binary_into applies).
                    || arguments.iter().skip(1)
                        .any(|argument| Self::reads_slot_in_home(argument, destination, homes))
                    || !matches!(crate::optimize::peel_parens(Some(&arguments[0])).unwrap(),
                        Expr::Name { .. } | Expr::IntLiteral { .. } | Expr::Binary { .. })
                    || !matches!(second,
                        Expr::Name { .. } | Expr::IntLiteral { .. } | Expr::Binary { .. }) {
                    return false;
                }
                self.emit_value_into(&arguments[0], destination, homes);
                // A Binary second operand lowers leaf-shaped straight into
                // rcx; anything else (a division, a nested call) takes the
                // generic path, which evaluates through rax — safe for a home
                // destination, refused by the guard for rax.
                if home_second.is_none() {
                    if matches!(second, Expr::Binary { .. })
                        && !self.emit_leaf_binary_into(second, "rcx", homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    } else if !matches!(second, Expr::Binary { .. }) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                }
                match name {
                    "min" => {
                        self.assembler.cmp_reg_reg(destination, second_reg);
                        self.assembler.cmov("g", destination, second_reg);
                    }
                    "max" => {
                        self.assembler.cmp_reg_reg(destination, second_reg);
                        self.assembler.cmov("l", destination, second_reg);
                    }
                    "abs_diff" => {
                        self.assembler.mov_reg_reg("r8", destination);
                        self.assembler.binary(0x29, destination, second_reg);
                        self.assembler.mov_reg_reg("r9", second_reg);
                        self.assembler.binary(0x29, "r9", "r8");
                        // The signed compare is the last flag write, so the
                        // CMOV reads a-b's sign, not the subtraction's.
                        self.assembler.cmp_reg_reg("r8", second_reg);
                        self.assembler.cmov("l", destination, "r9");
                    }
                    _ => {
                        self.assembler.mov_reg_reg("r8", destination);
                        self.assembler.shift_imm(7, "r8", 63);
                        self.assembler.mov_imm64("r9", i64::MAX);
                        self.assembler.binary(0x31, "r8", "r9");
                        let opcode = if name == "saturating_add" { 0x01 } else { 0x29 };
                        self.assembler.binary(opcode, destination, second_reg);
                        self.assembler.cmov("o", destination, "r8");
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn emit_call(&mut self, name: &str, arguments: &[Expr], homes: &[(i64, &str)]) {
        if self.extern_first.allows(name) && self.externs.contains_key(name) {
            self.emit_extern_call(name, arguments, homes);
            return;
        }
        match name {
            "sqrt" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.sqrtsd("xmm0", "xmm0");
                return;
            }
            "floor" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.roundsd("xmm0", "xmm0", 1);
                return;
            }
            "ceil" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.roundsd("xmm0", "xmm0", 2);
                return;
            }
            "fabs" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.movq_to_reg("rax", "xmm0");
                self.assembler.mov_imm64("rcx", 0x7FFF_FFFF_FFFF_FFFFi64);
                self.assembler.binary(0x21, "rax", "rcx");
                self.assembler.movq_from_reg("xmm0", "rax");
                return;
            }
            "ftrunc" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.roundsd("xmm0", "xmm0", 3);
                return;
            }
            "fround" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.roundsd("xmm0", "xmm0", 0);
                return;
            }
            "fmin" | "fmax" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.movq_to_reg("rax", "xmm0");
                self.assembler.push("rax");
                self.depth += 8;
                self.emit_float_expr(&arguments[1], homes);
                self.assembler.movapd_reg("xmm1", "xmm0");
                self.assembler.pop("rax");
                self.depth -= 8;
                self.assembler.movq_from_reg("xmm0", "rax");
                if name == "fmin" {
                    self.assembler.minsd("xmm0", "xmm1");
                } else {
                    self.assembler.maxsd("xmm0", "xmm1");
                }
                return;
            }
            "is_nan" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.ucomisd("xmm0", "xmm0");
                self.assembler.setcc("p");
                return;
            }
            "is_inf" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.movq_to_reg("rax", "xmm0");
                self.assembler.mov_imm64("rcx", 0x7FFF_FFFF_FFFF_FFFFi64);
                self.assembler.binary(0x21, "rax", "rcx");
                self.assembler.mov_imm64("rcx", 0x7FF0_0000_0000_0000i64);
                self.assembler.cmp_reg_reg("rax", "rcx");
                self.assembler.setcc("e");
                return;
            }
            "f64_bits" => {
                self.emit_float_expr(&arguments[0], homes);
                self.assembler.movq_to_reg("rax", "xmm0");
                return;
            }
            "f64_from_bits" => {
                self.emit_expression(&arguments[0], homes);
                self.assembler.movq_from_reg("xmm0", "rax");
                return;
            }
            "print_float" => {
                self.emit_float_expr(&arguments[0], homes);
                self.call_site(crate::runtime::PRINT_FLOAT_LABEL);
                return;
            }
            "ucmp_lt" | "ucmp_le" | "ucmp_gt" | "ucmp_ge" => {
                self.emit_expression(&arguments[0], homes);
                self.assembler.push("rax");
                self.depth += 8;
                self.emit_expression(&arguments[1], homes);
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.pop("rax");
                self.depth -= 8;
                self.assembler.cmp_reg_reg("rax", "rcx");
                let condition = match name {
                    "ucmp_lt" => "b",
                    "ucmp_le" => "be",
                    "ucmp_gt" => "a",
                    _ => "ae",
                };
                self.assembler.setcc(condition);
                return;
            }
            "udiv" | "umod" => {
                self.emit_expression(&arguments[0], homes);
                self.assembler.push("rax");
                self.depth += 8;
                self.emit_expression(&arguments[1], homes);
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.pop("rax");
                self.depth -= 8;
                self.assembler.xor_zero("rdx");
                self.assembler.divide("rcx", false);
                if name == "umod" {
                    self.assembler.mov_reg_reg("rax", "rdx");
                }
                return;
            }
            "ushr" => {
                self.emit_expression(&arguments[0], homes);
                self.assembler.push("rax");
                self.depth += 8;
                self.emit_expression(&arguments[1], homes);
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.pop("rax");
                self.depth -= 8;
                self.assembler.shift_cl(5);
                return;
            }
            // P3 arena and buffer builtins (ADR-399, ADR-400).
            "arena_alloc" => self.emit_arena_alloc(arguments, homes),
            "arena_mark" => {
                self.assembler.mov_load_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
                return;
            }
            "arena_reset" => {
                self.emit_arena_reset(arguments, homes);
                return;
            }
            "slice_from" => self.emit_slice_from(arguments, homes),
            "buf_new" => self.emit_buf_new(arguments, homes),
            "buf_at" => self.emit_buf_at(arguments, homes),
            "buf_push" => self.emit_buf_push(arguments, homes),
            "buf_view" => self.emit_buf_view(arguments, homes),
            "buf_set" => self.emit_buf_set(arguments, homes),
            "buf_set_u16_le" => {
                self.emit_buf_set_int(arguments, homes, 2, false);
                return;
            }
            "buf_set_u32_le" => {
                self.emit_buf_set_int(arguments, homes, 4, false);
                return;
            }
            "buf_set_u16_be" => {
                self.emit_buf_set_int(arguments, homes, 2, true);
                return;
            }
            "buf_set_u32_be" => {
                self.emit_buf_set_int(arguments, homes, 4, true);
                return;
            }
            "buf_set_u64_le" => {
                self.emit_buf_set_int(arguments, homes, 8, false);
                return;
            }
            "buf_set_u64_be" => {
                self.emit_buf_set_int(arguments, homes, 8, true);
                return;
            }
            "buf_set_f32_le" => {
                self.emit_buf_set_float(arguments, homes, 4, false);
                return;
            }
            "buf_set_f32_be" => {
                self.emit_buf_set_float(arguments, homes, 4, true);
                return;
            }
            "buf_set_f64_le" => {
                self.emit_buf_set_float(arguments, homes, 8, false);
                return;
            }
            "buf_set_f64_be" => {
                self.emit_buf_set_float(arguments, homes, 8, true);
                return;
            }
            "buf_len" => {
                let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
                self.load_slot(slot + 1, "rax", homes);
                return;
            }
            "buf_clear" => {
                self.emit_buf_clear(arguments, homes);
                return;
            }
            "map_new" => self.emit_map_new(arguments, homes),
            "map_set" => self.emit_map_set(arguments, homes),
            "map_get" => self.emit_map_get(arguments, homes, false),
            "map_has" => self.emit_map_get(arguments, homes, true),
            "map_len" => {
                let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
                self.load_slot(slot + 2, "rax", homes);
                return;
            }
            "map_del" => {
                self.emit_map_del(arguments, homes);
                return;
            }
            "mem_set" => {
                self.emit_mem_set(arguments, homes);
                return;
            }
            "mem_copy" => {
                self.emit_mem_copy(arguments, homes);
                return;
            }
            "mem_cmp" => {
                self.emit_mem_cmp(arguments, homes);
                return;
            }
            "parse_i64" => {
                self.emit_parse_i64(arguments, homes, false);
                return;
            }
            "is_i64" => {
                self.emit_parse_i64(arguments, homes, true);
                return;
            }
            "eprint_str" => {
                self.push_extra_homes();
                self.emit_eprint_str(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "time_ms" => {
                self.push_extra_homes();
                self.emit_time_ms();
                self.pop_extra_homes();
                return;
            }
            "epoch_ms" => {
                self.push_extra_homes();
                self.emit_epoch_ms();
                self.pop_extra_homes();
                return;
            }
            "sleep_ms" => {
                self.push_extra_homes();
                self.emit_sleep_ms(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "fs_exists" => {
                self.push_extra_homes();
                self.emit_fs_exists(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "fs_remove" => {
                self.push_extra_homes();
                self.emit_fs_remove(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "fs_write" => {
                self.push_extra_homes();
                self.emit_fs_write(arguments, homes, false);
                self.pop_extra_homes();
                return;
            }
            "fs_append" => {
                self.push_extra_homes();
                self.emit_fs_write(arguments, homes, true);
                self.pop_extra_homes();
                return;
            }
            "fs_size" => {
                self.push_extra_homes();
                self.emit_fs_size(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "proc_run" => {
                self.push_extra_homes();
                self.emit_proc_run(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "fs_read" => {
                self.push_extra_homes();
                self.emit_fs_read(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "fs_mkdir" => {
                self.push_extra_homes();
                self.emit_fs_mkdir(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "fs_rmdir" => {
                self.push_extra_homes();
                self.emit_fs_rmdir(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "fs_rename" => {
                self.push_extra_homes();
                self.emit_fs_rename(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "env_get" => {
                self.push_extra_homes();
                self.emit_env_get(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "rand_u64" => {
                self.push_extra_homes();
                self.emit_rand_u64();
                self.pop_extra_homes();
                return;
            }
            "slice_eq" => {
                self.emit_slice_eq(arguments, homes);
                return;
            }
            "fs_cwd" => {
                self.push_extra_homes();
                self.emit_fs_cwd();
                self.pop_extra_homes();
                return;
            }
            "fs_chdir" => {
                self.push_extra_homes();
                self.emit_fs_chdir(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "env_set" => {
                self.push_extra_homes();
                self.emit_env_set(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "buf_push_str" => {
                self.push_extra_homes();
                self.emit_buf_push_str(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "buf_push_i64" => {
                self.push_extra_homes();
                self.emit_buf_push_i64(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "buf_push_hex" => {
                self.push_extra_homes();
                self.emit_buf_push_hex(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "bytes_trim" => {
                self.emit_bytes_trim(arguments, homes, true, true);
                return;
            }
            "bytes_trim_left" => {
                self.emit_bytes_trim(arguments, homes, true, false);
                return;
            }
            "bytes_trim_right" => {
                self.emit_bytes_trim(arguments, homes, false, true);
                return;
            }
            "bytes_trim_chars" => {
                self.emit_bytes_trim_chars(arguments, homes);
                return;
            }
            "bytes_hexdump" => {
                self.emit_bytes_hexdump(arguments, homes);
                return;
            }
            "bytes_line_count" => {
                self.emit_bytes_line_count(arguments, homes);
                return;
            }
            "bytes_line" => {
                self.emit_bytes_line(arguments, homes);
                return;
            }
            "bytes_index_of_from" => {
                self.emit_bytes_index_of_from(arguments, homes);
                return;
            }
            "bytes_chomp" => {
                self.emit_bytes_chomp(arguments, homes);
                return;
            }
            "bytes_split_whitespace" => {
                self.emit_bytes_split_whitespace(arguments, homes);
                return;
            }
            "bytes_find" => {
                self.emit_bytes_find(arguments, homes, false, false);
                return;
            }
            "bytes_find_nocase" => {
                self.emit_bytes_find(arguments, homes, false, true);
                return;
            }
            "bytes_contains" => {
                self.emit_bytes_find(arguments, homes, true, false);
                return;
            }
            "bytes_contains_nocase" => {
                self.emit_bytes_find(arguments, homes, true, true);
                return;
            }
            "bytes_rfind" => {
                self.emit_bytes_rfind(arguments, homes, false);
                return;
            }
            "bytes_rfind_nocase" => {
                self.emit_bytes_rfind(arguments, homes, true);
                return;
            }
            "bytes_swap_case" => {
                self.emit_bytes_swap_case(arguments, homes);
                return;
            }
            "bytes_center" => {
                self.emit_bytes_center(arguments, homes);
                return;
            }
            "bytes_starts_with" => {
                self.emit_bytes_affix(arguments, homes, false, false);
                return;
            }
            "bytes_starts_with_nocase" => {
                self.emit_bytes_affix(arguments, homes, false, true);
                return;
            }
            "bytes_ends_with" => {
                self.emit_bytes_affix(arguments, homes, true, false);
                return;
            }
            "bytes_ends_with_nocase" => {
                self.emit_bytes_affix(arguments, homes, true, true);
                return;
            }
            "bytes_count_byte" => {
                self.emit_bytes_count_byte(arguments, homes);
                return;
            }
            "bytes_word_count" => {
                self.emit_bytes_word_count(arguments, homes);
                return;
            }
            "bytes_to_lower" => {
                self.emit_bytes_case(arguments, homes, false);
                return;
            }
            "bytes_to_upper" => {
                self.emit_bytes_case(arguments, homes, true);
                return;
            }
            "bytes_chr" => {
                self.emit_bytes_chr(arguments, homes, false);
                return;
            }
            "bytes_rchr" => {
                self.emit_bytes_chr(arguments, homes, true);
                return;
            }
            "bytes_sub" => {
                self.emit_bytes_sub(arguments, homes);
                return;
            }
            "bytes_concat" => {
                self.emit_bytes_concat(arguments, homes);
                return;
            }
            "hash_fnv64" => {
                self.emit_hash_fnv64(arguments, homes);
                return;
            }
            "map_key_at" => {
                self.emit_map_at(arguments, homes, false);
                return;
            }
            "map_val_at" => {
                self.emit_map_at(arguments, homes, true);
                return;
            }
            "print_bytes" => {
                self.emit_print_bytes(arguments, homes);
                return;
            }
            "fs_is_dir" => {
                self.push_extra_homes();
                self.emit_fs_is_dir(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "proc_pid" => {
                self.push_extra_homes();
                self.emit_proc_pid();
                self.pop_extra_homes();
                return;
            }
            "parse_hex" => {
                self.emit_parse_hex(arguments, homes, false);
                return;
            }
            "is_hex" => {
                self.emit_parse_hex(arguments, homes, true);
                return;
            }
            "bytes_count" => {
                self.emit_bytes_count(arguments, homes, false);
                return;
            }
            "bytes_count_nocase" => {
                self.emit_bytes_count(arguments, homes, true);
                return;
            }
            "bytes_replace" => {
                self.emit_bytes_replace(arguments, homes, false);
                return;
            }
            "bytes_replace_nocase" => {
                self.emit_bytes_replace(arguments, homes, true);
                return;
            }
            "bytes_repeat" => {
                self.emit_bytes_repeat(arguments, homes);
                return;
            }
            "bytes_reverse" => {
                self.emit_bytes_reverse(arguments, homes);
                return;
            }
            "bytes_cmp" => {
                self.emit_bytes_cmp(arguments, homes);
                return;
            }
            "fs_is_file" => {
                self.push_extra_homes();
                self.emit_fs_is_file(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "fs_copy" => {
                self.push_extra_homes();
                self.emit_fs_copy(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "stdin_read_all" => {
                self.push_extra_homes();
                self.emit_stdin_read_all();
                self.pop_extra_homes();
                return;
            }
            "stdin_read_line" => {
                self.push_extra_homes();
                self.emit_stdin_read_line();
                self.pop_extra_homes();
                return;
            }
            "fs_temp_dir" => {
                self.push_extra_homes();
                self.emit_fs_temp_dir();
                self.pop_extra_homes();
                return;
            }
            "env_unset" => {
                self.push_extra_homes();
                self.emit_env_unset(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "bytes_eq_ignore_case" => {
                self.emit_bytes_eq_ignore_case(arguments, homes);
                return;
            }
            "parse_f64" => {
                self.emit_parse_f64(arguments, homes, false);
                return;
            }
            "is_f64" => {
                self.emit_parse_f64(arguments, homes, true);
                return;
            }
            "rand_range" => {
                self.push_extra_homes();
                self.emit_rand_range(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "fs_mtime" => {
                self.push_extra_homes();
                self.emit_fs_mtime(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "arg_slice" => {
                self.push_extra_homes();
                self.emit_arg_slice(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "bytes_is_ascii" => {
                self.emit_bytes_is_ascii(arguments, homes);
                return;
            }
            "hash_crc32" => {
                self.emit_hash_crc32(arguments, homes);
                return;
            }
            "hash_crc32c" => {
                self.emit_hash_crc32c(arguments, homes);
                return;
            }
            "hash_sha256" => {
                self.emit_hash_sha256(arguments, homes, false);
                return;
            }
            "hash_sha256_hex" => {
                self.emit_hash_sha256(arguments, homes, true);
                return;
            }
            "hash_sha1" => {
                self.emit_hash_sha1(arguments, homes, false);
                return;
            }
            "hash_sha1_hex" => {
                self.emit_hash_sha1(arguments, homes, true);
                return;
            }
            "hash_sha512" => {
                self.emit_hash_sha512(arguments, homes, false, Sha512Variant::Sha512);
                return;
            }
            "hash_sha512_hex" => {
                self.emit_hash_sha512(arguments, homes, true, Sha512Variant::Sha512);
                return;
            }
            "hash_sha384" => {
                self.emit_hash_sha512(arguments, homes, false, Sha512Variant::Sha384);
                return;
            }
            "hash_sha384_hex" => {
                self.emit_hash_sha512(arguments, homes, true, Sha512Variant::Sha384);
                return;
            }
            "hash_sha512_256" => {
                self.emit_hash_sha512(arguments, homes, false, Sha512Variant::Sha512_256);
                return;
            }
            "hash_sha512_256_hex" => {
                self.emit_hash_sha512(arguments, homes, true, Sha512Variant::Sha512_256);
                return;
            }
            "hash_sha224" => {
                self.emit_hash_sha224(arguments, homes, false);
                return;
            }
            "hash_sha224_hex" => {
                self.emit_hash_sha224(arguments, homes, true);
                return;
            }
            "hash_hmac_sha256" => {
                self.emit_hmac_core(arguments, homes, HmacDigest::Sha256, false);
                return;
            }
            "hash_hmac_sha256_hex" => {
                self.emit_hmac_core(arguments, homes, HmacDigest::Sha256, true);
                return;
            }
            "hash_hmac_sha1" => {
                self.emit_hmac_core(arguments, homes, HmacDigest::Sha1, false);
                return;
            }
            "hash_hmac_sha1_hex" => {
                self.emit_hmac_core(arguments, homes, HmacDigest::Sha1, true);
                return;
            }
            "hash_hmac_sha512" => {
                self.emit_hmac_core(arguments, homes, HmacDigest::Sha512, false);
                return;
            }
            "hash_hmac_sha512_hex" => {
                self.emit_hmac_core(arguments, homes, HmacDigest::Sha512, true);
                return;
            }
            "hash_hmac_sha384" => {
                self.emit_hmac_core(arguments, homes, HmacDigest::Sha384, false);
                return;
            }
            "hash_hmac_sha384_hex" => {
                self.emit_hmac_core(arguments, homes, HmacDigest::Sha384, true);
                return;
            }
            "hash_adler32" => {
                self.emit_hash_adler32(arguments, homes);
                return;
            }
            "hash_djb2" => {
                self.emit_hash_djb2(arguments, homes);
                return;
            }
            "hash_sdbm" => {
                self.emit_hash_sdbm(arguments, homes);
                return;
            }
            "bytes_pad_left" => {
                self.emit_bytes_pad(arguments, homes, true);
                return;
            }
            "bytes_pad_right" => {
                self.emit_bytes_pad(arguments, homes, false);
                return;
            }
            "buf_push_f64" => {
                self.push_extra_homes();
                self.emit_buf_push_f64(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "buf_push_f64_le" => {
                self.push_extra_homes();
                self.emit_buf_push_float_bits(arguments, homes, 8, false);
                self.pop_extra_homes();
                return;
            }
            "buf_push_f64_be" => {
                self.push_extra_homes();
                self.emit_buf_push_float_bits(arguments, homes, 8, true);
                self.pop_extra_homes();
                return;
            }
            "buf_push_f32_le" => {
                self.push_extra_homes();
                self.emit_buf_push_float_bits(arguments, homes, 4, false);
                self.pop_extra_homes();
                return;
            }
            "buf_push_f32_be" => {
                self.push_extra_homes();
                self.emit_buf_push_float_bits(arguments, homes, 4, true);
                self.pop_extra_homes();
                return;
            }
            "hex_encode" => {
                self.emit_hex_encode(arguments, homes);
                return;
            }
            "hex_decode" => {
                self.emit_hex_decode(arguments, homes);
                return;
            }
            "base64_encode" => {
                self.emit_base64_encode(arguments, homes, false, true);
                return;
            }
            "base64_decode" => {
                self.emit_base64_decode(arguments, homes, false);
                return;
            }
            "base64url_encode" => {
                self.emit_base64_encode(arguments, homes, true, true);
                return;
            }
            "base64url_encode_unpadded" => {
                self.emit_base64_encode(arguments, homes, true, false);
                return;
            }
            "base64url_decode" => {
                self.emit_base64_decode(arguments, homes, true);
                return;
            }
            "path_is_absolute" => {
                self.emit_path_is_absolute(arguments, homes);
                return;
            }
            "path_normalize" => {
                self.emit_path_normalize(arguments, homes);
                return;
            }
            "path_join" => {
                self.emit_path_join(arguments, homes);
                return;
            }
            "path_ext" => {
                self.emit_path_ext(arguments, homes);
                return;
            }
            "path_basename" => {
                self.emit_path_part(arguments, homes, 0);
                return;
            }
            "path_dirname" => {
                self.emit_path_part(arguments, homes, 1);
                return;
            }
            "path_stem" => {
                self.emit_path_part(arguments, homes, 2);
                return;
            }
            "bytes_strip_prefix" => {
                self.emit_bytes_strip_affix(arguments, homes, false, false);
                return;
            }
            "bytes_strip_prefix_nocase" => {
                self.emit_bytes_strip_affix(arguments, homes, false, true);
                return;
            }
            "bytes_strip_suffix" => {
                self.emit_bytes_strip_affix(arguments, homes, true, false);
                return;
            }
            "buf_push_repeat" => {
                self.push_extra_homes();
                self.emit_buf_push_repeat(arguments, homes);
                self.pop_extra_homes();
                return;
            }
            "buf_pop" => {
                self.emit_buf_pop(arguments, homes);
                return;
            }
            "buf_truncate" => {
                self.emit_buf_truncate(arguments, homes);
                return;
            }
            "bytes_before" => {
                self.emit_bytes_split_part(arguments, homes, false);
                return;
            }
            "bytes_after" => {
                self.emit_bytes_split_part(arguments, homes, true);
                return;
            }
            "url_encode" => {
                self.emit_url_encode(arguments, homes);
                return;
            }
            "url_decode" => {
                self.emit_url_decode(arguments, homes);
                return;
            }
            "bytes_utf8_valid" => {
                self.emit_bytes_utf8_len(arguments, homes, true);
                return;
            }
            "bytes_utf8_len" => {
                self.emit_bytes_utf8_len(arguments, homes, false);
                return;
            }
            "bytes_utf8_codepoint_at" => {
                self.emit_bytes_utf8_codepoint_at(arguments, homes);
                return;
            }
            "bytes_utf8_next" => {
                self.emit_bytes_utf8_next(arguments, homes);
                return;
            }
            "bytes_utf8_byte_len" => {
                self.emit_expression(&arguments[0], homes);
                self.emit_utf8_cp_len();
                self.assembler.mov_reg_reg("rax", "rcx");
                return;
            }
            "bytes_utf8_encode" => {
                self.emit_bytes_utf8_encode(arguments, homes);
                return;
            }
            "bytes_utf16le_valid" => {
                self.emit_utf16_scan(arguments, homes, false, true);
                return;
            }
            "bytes_utf16le_len" => {
                self.emit_utf16_scan(arguments, homes, false, false);
                return;
            }
            "bytes_utf16le_encode" => {
                self.emit_utf16_encode(arguments, homes, false, false);
                return;
            }
            "bytes_utf16le_decode" => {
                self.emit_utf16_decode(arguments, homes, false);
                return;
            }
            "bytes_utf16be_valid" => {
                self.emit_utf16_scan(arguments, homes, true, true);
                return;
            }
            "bytes_utf16be_len" => {
                self.emit_utf16_scan(arguments, homes, true, false);
                return;
            }
            "bytes_utf16be_encode" => {
                self.emit_utf16_encode(arguments, homes, true, false);
                return;
            }
            "bytes_utf16be_decode" => {
                self.emit_utf16_decode(arguments, homes, true);
                return;
            }
            "bytes_has_bom" => {
                self.emit_bytes_has_bom(arguments, homes);
                return;
            }
            "bytes_strip_bom" => {
                self.emit_bytes_strip_bom(arguments, homes);
                return;
            }
            "bytes_utf8_with_bom" => {
                self.emit_bytes_utf8_with_bom(arguments, homes);
                return;
            }
            "bytes_utf16le_encode_bom" => {
                self.emit_utf16_encode(arguments, homes, false, true);
                return;
            }
            "bytes_utf16be_encode_bom" => {
                self.emit_utf16_encode(arguments, homes, true, true);
                return;
            }
            "bytes_utf16_decode_auto" => {
                self.emit_utf16_decode_auto(arguments, homes);
                return;
            }
            "bytes_utf32le_valid" => {
                self.emit_utf32_scan(arguments, homes, false, true);
                return;
            }
            "bytes_utf32le_len" => {
                self.emit_utf32_scan(arguments, homes, false, false);
                return;
            }
            "bytes_utf32le_encode" => {
                self.emit_utf32_encode(arguments, homes, false, false);
                return;
            }
            "bytes_utf32le_decode" => {
                self.emit_utf32_decode(arguments, homes, false);
                return;
            }
            "bytes_utf32be_valid" => {
                self.emit_utf32_scan(arguments, homes, true, true);
                return;
            }
            "bytes_utf32be_len" => {
                self.emit_utf32_scan(arguments, homes, true, false);
                return;
            }
            "bytes_utf32be_encode" => {
                self.emit_utf32_encode(arguments, homes, true, false);
                return;
            }
            "bytes_utf32be_decode" => {
                self.emit_utf32_decode(arguments, homes, true);
                return;
            }
            "bytes_utf32le_encode_bom" => {
                self.emit_utf32_encode(arguments, homes, false, true);
                return;
            }
            "bytes_utf32be_encode_bom" => {
                self.emit_utf32_encode(arguments, homes, true, true);
                return;
            }
            "bytes_utf32_decode_auto" => {
                self.emit_utf32_decode_auto(arguments, homes);
                return;
            }
            "bytes_before_last" => {
                self.emit_bytes_split_part_last(arguments, homes, false);
                return;
            }
            "bytes_after_last" => {
                self.emit_bytes_split_part_last(arguments, homes, true);
                return;
            }
            "buf_push_u16_le" => {
                self.push_extra_homes();
                self.emit_buf_push_int(arguments, homes, 2, false);
                self.pop_extra_homes();
                return;
            }
            "buf_push_u16_be" => {
                self.push_extra_homes();
                self.emit_buf_push_int(arguments, homes, 2, true);
                self.pop_extra_homes();
                return;
            }
            "buf_push_u32_le" => {
                self.push_extra_homes();
                self.emit_buf_push_int(arguments, homes, 4, false);
                self.pop_extra_homes();
                return;
            }
            "buf_push_i64_le" => {
                self.push_extra_homes();
                self.emit_buf_push_int(arguments, homes, 8, false);
                self.pop_extra_homes();
                return;
            }
            "buf_push_u32_be" => {
                self.push_extra_homes();
                self.emit_buf_push_int(arguments, homes, 4, true);
                self.pop_extra_homes();
                return;
            }
            "buf_push_i64_be" => {
                self.push_extra_homes();
                self.emit_buf_push_int(arguments, homes, 8, true);
                self.pop_extra_homes();
                return;
            }
            "bytes_read_u16_le" => {
                self.emit_bytes_read_int(arguments, homes, 2, false);
                return;
            }
            "bytes_read_u32_le" => {
                self.emit_bytes_read_int(arguments, homes, 4, false);
                return;
            }
            "bytes_read_i64_le" => {
                self.emit_bytes_read_int(arguments, homes, 8, false);
                return;
            }
            "bytes_read_u32_be" => {
                self.emit_bytes_read_int(arguments, homes, 4, true);
                return;
            }
            "bytes_read_i64_be" => {
                self.emit_bytes_read_int(arguments, homes, 8, true);
                return;
            }
            "bytes_read_u16_be" => {
                self.emit_bytes_read_int(arguments, homes, 2, true);
                return;
            }
            "bytes_read_f64_le" => {
                self.emit_bytes_read_float_bits(arguments, homes, 8, false);
                return;
            }
            "bytes_read_f64_be" => {
                self.emit_bytes_read_float_bits(arguments, homes, 8, true);
                return;
            }
            "bytes_read_f32_le" => {
                self.emit_bytes_read_float_bits(arguments, homes, 4, false);
                return;
            }
            "bytes_read_f32_be" => {
                self.emit_bytes_read_float_bits(arguments, homes, 4, true);
                return;
            }
            "bytes_write_u32_le" => {
                self.emit_bytes_write_int(arguments, homes, 4, false);
                return;
            }
            "bytes_write_i64_le" => {
                self.emit_bytes_write_int(arguments, homes, 8, false);
                return;
            }
            "bytes_write_u16_le" => {
                self.emit_bytes_write_int(arguments, homes, 2, false);
                return;
            }
            "bytes_write_u16_be" => {
                self.emit_bytes_write_int(arguments, homes, 2, true);
                return;
            }
            "bytes_write_u32_be" => {
                self.emit_bytes_write_int(arguments, homes, 4, true);
                return;
            }
            "bytes_write_i64_be" => {
                self.emit_bytes_write_int(arguments, homes, 8, true);
                return;
            }
            "bytes_write_f64_le" => {
                self.emit_bytes_write_float(arguments, homes, 8, false);
                return;
            }
            "bytes_write_f64_be" => {
                self.emit_bytes_write_float(arguments, homes, 8, true);
                return;
            }
            "bytes_write_f32_le" => {
                self.emit_bytes_write_float(arguments, homes, 4, false);
                return;
            }
            "bytes_write_f32_be" => {
                self.emit_bytes_write_float(arguments, homes, 4, true);
                return;
            }
            "syscall" => self.emit_syscall(arguments, homes),
            // `slice_data(s)` answers the data word: the address a sub-slice
            // starts from (ADR-407).
            "slice_data" => {
                match &arguments[0] {
                    Expr::Name { slot, .. } => self.load_slot(*slot, "rax", homes),
                    Expr::StrLiteral { text, bytes, .. } => {
                        let label = if *bytes { self.bytes_label(text) } else { self.string_label(text) };
                        self.assembler.lea_rip("rax", &label);
                    }
                    _ => self.emit_expression(&arguments[0], homes),
                }
            }
            "slice_len" => {
                if matches!(crate::optimize::peel_parens(Some(&arguments[0])).unwrap(), Expr::Call { .. }) {
                    // A nested call leaves the slice length in rdx.
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.mov_reg_reg("rax", "rdx");
                } else {
                match &arguments[0] {
                    Expr::Name { slot, .. } => {
                        if let Some((_, size)) = self.arrays.iter().find(|(base, _)| base == slot) {
                            self.assembler.mov_imm64("rax", *size as i64);
                        } else {
                            self.load_slot(*slot + 1, "rax", homes);
                        }
                    }
                    Expr::StrLiteral { text, .. } => {
                        self.assembler.mov_imm64("rax", text.len() as i64);
                    }
                    _ => self.assembler.xor_zero("rax"),
                }
                }
                return;
            }
            "clz" => {
                self.emit_expression(&arguments[0], homes);
                self.assembler.lzcnt("rax", "rax");
                return;
            }
            "ctz" => {
                self.emit_expression(&arguments[0], homes);
                self.assembler.tzcnt("rax", "rax");
                return;
            }
            "bswap" => {
                self.emit_expression(&arguments[0], homes);
                self.assembler.bswap("rax");
                return;
            }
            "popcount" => {
                // POPCNT has been in every x86-64 part since 2007 and the compiler
                // already requires LZCNT and TZCNT, so the runtime helper's call and
                // return are pure overhead in a hot loop.
                self.emit_expression(&arguments[0], homes);
                self.assembler.popcnt("rax", "rax");
                return;
            }
            "str_len" => {
                // SSE2 scan inline: the same chunk shape as str_chr's
                // terminator loop. rax walks the text in 16-byte chunks;
                // pcmpeqb against a zero broadcast produces the terminator
                // mask and tzcnt its position, so the length answers one
                // pass over 16 bytes per step instead of one byte at a
                // time. Only rax rcx rdx r9, xmm1 and xmm2 are touched, all
                // scratch that can never be a variable home.
                self.emit_expression(&arguments[0], homes);
                self.assembler.mov_reg_reg("r9", "rax");
                self.assembler.pxor("xmm2", "xmm2");
                let simd = self.fresh("str_len.simd");
                let done = self.fresh("str_len.done");
                self.assembler.label(&simd);
                self.assembler.movdqu_load_base("xmm1", "rax");
                self.assembler.pcmpeqb("xmm1", "xmm2");
                self.assembler.movmskb("rdx", "xmm1");
                self.assembler.test("rdx");
                self.assembler.jcc("nz", &done);
                self.assembler.add_imm("rax", 16);
                self.assembler.jmp(&simd);
                self.assembler.label(&done);
                self.assembler.tzcnt("rcx", "rdx");
                self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
                self.assembler.binary(0x29, "rax", "r9");
                return;
            }
            "arg_byte" => {
                let index = crate::optimize::peel_parens(Some(&arguments[1])).unwrap();
                if self.temporaries == 0
                    && matches!(&arguments[0], Expr::IntLiteral { value, .. } if *value == 0)
                    && !expr_has_call(index)
                    && !self.extra_homes.iter().any(|home| *home == "r10" || *home == "r11") {
                    let miss = self.fresh("arg_byte.miss");
                    let done = self.fresh("arg_byte.done");
                    self.emit_expression(index, homes);
                    self.assembler.mov_load_rip("r10", crate::runtime::ARGV_PTR0_LABEL);
                    self.assembler.mov_load_rip("r11", crate::runtime::ARGV_LEN0_LABEL);
                    self.assembler.cmp_reg_reg("rax", "r11");
                    self.assembler.jcc("ge", &miss);
                    let masked_nonnegative = matches!(index,
                        Expr::Binary { op, children, .. }
                            if { let crate::syntax::ExprPair { right, .. } = &**children;
                                 op == "&"
                                 && matches!(crate::optimize::peel_parens(Some(right)).unwrap(),
                                     Expr::IntLiteral { value, .. } if *value >= 0) });
                    let known_nonnegative = masked_nonnegative
                        || match index {
                            Expr::Name { slot, .. } => self.nonnegative_slots.contains(slot),
                            Expr::IntLiteral { value, .. } => *value >= 0,
                            _ => false,
                        };
                    if !known_nonnegative {
                        self.assembler.test("rax");
                        self.assembler.jcc("s", &miss);
                    }
                    self.assembler.movzx_load8_sib("rax", "r10", "rax");
                    self.assembler.jmp(&done);
                    self.assembler.label(&miss);
                    self.assembler.mov_reg_reg("rdx", "rax");
                    self.assembler.xor_zero("rcx");
                    self.call_site(crate::runtime::ARG_BYTE_LABEL);
                    self.assembler.label(&done);
                    return;
                }
                // Any other index: pass it in rcx and the byte in rdx. An
                // argument expression can clobber rcx, so the index is parked
                // while the byte index is evaluated.
                self.emit_expression(&arguments[0], homes);
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.push("rcx");
                self.depth += 8;
                self.emit_expression(index, homes);
                self.assembler.mov_reg_reg("rdx", "rax");
                self.assembler.pop("rcx");
                self.depth -= 8;
                self.call_site(crate::runtime::ARG_BYTE_LABEL);
                return;
            }
            "read_char" => {
                if self.emit_read_char_into(None) {
                    return;
                }
                self.call_site(crate::runtime::READ_CHAR_LABEL);
                return;
            }
            "str_byte" => {
                let pointer = crate::optimize::peel_parens(Some(&arguments[0])).unwrap();
                let index = crate::optimize::peel_parens(Some(&arguments[1])).unwrap();
                if let (Expr::Name { slot: pointer_slot, .. },
                        Expr::Name { slot: index_slot, .. }) = (pointer, index) {
                    if let (Some(base), Some(index_home)) =
                        (home_for(*pointer_slot, homes), home_for(*index_slot, homes)) {
                        if self.string_bounds.get(index_slot) == Some(pointer_slot) {
                            self.assembler.movzx_load8_sib("rax", base, index_home);
                            return;
                        }
                        let miss = self.fresh("str_byte.inline.miss");
                        let done = self.fresh("str_byte.inline.done");
                        self.assembler.test(index_home);
                        self.assembler.jcc("s", &miss);
                        self.assembler.movzx_load8_sib("rax", base, index_home);
                        self.assembler.test("rax");
                        self.assembler.jcc("nz", &done);
                        self.assembler.label(&miss);
                        self.assembler.mov_imm64("rax", -1);
                        self.assembler.label(&done);
                        return;
                    }
                }
                // Any other shape (a computed index, or an operand without a
                // register home) takes the runtime helper: rcx = text,
                // rdx = index. Evaluate both operands for real: rax was NOT
                // guaranteed to hold the text here (a preceding call in the
                // same statement leaves its return value in rax), which the
                // differential seeds caught as a NULL-text crash.
                self.emit_expression(&arguments[0], homes);
                self.assembler.push("rax");
                self.depth += 8;
                self.emit_expression(&arguments[1], homes);
                self.assembler.mov_reg_reg("rdx", "rax");
                self.assembler.pop("rax");
                self.depth -= 8;
                self.assembler.mov_reg_reg("rcx", "rax");
                self.call_site(crate::runtime::STR_BYTE_LABEL);
            }
            "rotl" => {
                self.emit_rotate_into(&arguments[0], &arguments[1], "rax", homes, 0);
                return;
            }
            "mulhi" => {
                // Signed high 64 bits of the 128-bit product. Evaluate left to
                // right, keep the left operand on the stack while the right one
                // is computed, then use the one-operand IMUL form (RDX:RAX).
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.imul_high("rcx");
                self.assembler.mov_reg_reg("rax", "rdx");
                return;
            }
            "argc" => {
                self.call_site(crate::runtime::ARGC_LABEL);
            }
            "flush" => {
                self.call_site(crate::runtime::OUT_FLUSH_LABEL);
            }
            "abs" => {
                // abs(x) is x or -x. NEG leaves SF set when its result is
                // negative, which happens exactly when x was positive, so one
                // CMOVS picks the original value back. i64::MIN wraps to itself.
                self.emit_expression(&arguments[0], homes);
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.unary(3, "rax");
                self.assembler.cmov("s", "rax", "rcx");
                return;
            }
            "sign" => {
                // (x > 0) - (x < 0) without branches: SAR makes -1 for a
                // negative input, SETG makes 1 for a positive one, and OR
                // combines the two disjoint cases. Zero stays zero.
                self.emit_expression(&arguments[0], homes);
                self.assembler.mov_reg_reg("rdx", "rax");
                self.assembler.shift_imm(7, "rdx", 63);
                self.assembler.test("rax");
                self.assembler.setcc("g");
                self.assembler.binary(0x09, "rax", "rdx");
                return;
            }
            "saturating_abs" => {
                // Magnitude with a MAX answer for i64::MIN, where plain abs
                // wraps to MIN. 0 - x sets OF only for MIN, and CMOVO takes
                // MAX; the non-negative case keeps x.
                self.emit_expression(&arguments[0], homes);
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.xor_zero("rdx");
                self.assembler.binary(0x29, "rdx", "rcx");
                self.assembler.mov_imm64("r8", i64::MAX);
                self.assembler.cmov("o", "rdx", "r8");
                self.assembler.test("rax");
                self.assembler.cmov("ns", "rdx", "rax");
                self.assembler.mov_reg_reg("rax", "rdx");
                return;
            }
            "saturating_add" | "saturating_sub" => {
                // One arithmetic instruction sets OF exactly on overflow. The
                // saturation bound is computed before the arithmetic so the
                // XOR/SAR sequence cannot clobber OF.
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.mov_reg_reg("r8", "rax");
                self.assembler.shift_imm(7, "r8", 63);
                self.assembler.mov_imm64("r9", i64::MAX);
                self.assembler.binary(0x31, "r8", "r9");
                let opcode = if name == "saturating_add" { 0x01 } else { 0x29 };
                self.assembler.binary(opcode, "rax", "rcx");
                self.assembler.cmov("o", "rax", "r8");
                return;
            }
            "saturating_mul" => {
                // One-operand IMUL writes the full 128-bit product and sets OF
                // when it does not fit. The bound is MIN when the operands'
                // signs differ and MAX when they agree.
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.mov_reg_reg("r8", "rax");
                self.assembler.mov_reg_reg("r9", "rcx");
                self.assembler.binary(0x31, "r8", "r9");
                self.assembler.shift_imm(7, "r8", 63);
                self.assembler.mov_imm64("r9", i64::MAX);
                self.assembler.binary(0x31, "r8", "r9");
                self.assembler.imul_high("rcx");
                self.assembler.cmov("o", "rax", "r8");
                return;
            }
            "abs_diff" => {
                // |a - b| without the wrap: the exact difference always fits
                // in 64 unsigned bits, so the wrapping a-b IS |a-b| whenever
                // a >= b, and b-a takes over otherwise. The signed compare
                // decides; r8 and r9 are scratch and never a variable home.
                // A second argument that is a variable homed in a callee-saved
                // register is used in place: binding it into rcx first is one
                // dead move per evaluation, and in the benchmark loop that is
                // one instruction of eighteen (ADR-628).
                let hoisted = {
                    let peeled = crate::optimize::peel_parens(Some(&arguments[1])).unwrap();
                    match peeled {
                        Expr::IntLiteral { value, .. } => self.hoist_imm.get(value).cloned(),
                        _ => None,
                    }
                };
                let hoisted = hoisted
                    .filter(|home| matches!(home.as_str(), "rbx" | "r12" | "r13" | "r14" | "r15"));
                if let Some(home) = hoisted {
                    // A constant already sitting in a callee-saved home is read in
                    // place: rebinding it into rcx first is one dead move per
                    // evaluation, and in the benchmark loop that is one instruction
                    // of eighteen (ADR-628).
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.mov_reg_reg("r8", "rax");
                    self.assembler.binary(0x29, "rax", &home);
                    self.assembler.mov_reg_reg("r9", &home);
                    self.assembler.binary(0x29, "r9", "r8");
                    self.assembler.cmp_reg_reg("r8", &home);
                    self.assembler.cmov("l", "rax", "r9");
                    return;
                }
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.mov_reg_reg("r8", "rax");
                self.assembler.binary(0x29, "rax", "rcx");
                self.assembler.mov_reg_reg("r9", "rcx");
                self.assembler.binary(0x29, "r9", "r8");
                // The signed compare is the last flag write, so the CMOV
                // reads a-b's sign and not the second subtraction's.
                self.assembler.cmp_reg_reg("r8", "rcx");
                self.assembler.cmov("l", "rax", "r9");
                return;
            }
            "saturating_div" => {
                // Like `/` but never traps or overflows: a zero divisor
                // answers 0 and i64::MIN / -1 answers MAX. A -1 divisor
                // becomes one NEG whose OF is set exactly for MIN, so CMOVO
                // picks MAX; every other divisor takes the plain IDIV, whose
                // only faulting edges the two checks above already removed.
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                let normal = self.fresh("satdiv.normal");
                let zero = self.fresh("satdiv.zero");
                let done = self.fresh("satdiv.done");
                self.assembler.test("rcx");
                self.assembler.jcc("z", &zero);
                self.assembler.cmp_imm("rcx", -1);
                self.assembler.jcc("ne", &normal);
                self.assembler.mov_imm64("r8", i64::MAX);
                self.assembler.unary(3, "rax");
                self.assembler.cmov("o", "rax", "r8");
                self.assembler.jmp(&done);
                self.assembler.label(&normal);
                self.assembler.cqo();
                self.assembler.divide("rcx", true);
                self.assembler.jmp(&done);
                self.assembler.label(&zero);
                self.assembler.xor_zero("rax");
                self.assembler.label(&done);
                return;
            }
            "min" => {
                // Signed minimum: evaluate left to right, keep the left
                // operand on the stack, then CMOVG picks the right one when
                // left > right. i64::MIN and i64::MAX compare like any value.
                self.emit_expression(&arguments[0], homes);
                // A literal or home-having name loads into the compare
                // register without touching rax, so the push/pop dance that
                // shields the left operand is pure waste for it.
                let rax_safe = match crate::optimize::peel_parens(Some(&arguments[1])) {
                    Some(Expr::IntLiteral { .. }) => true,
                    Some(Expr::Name { slot, .. }) => home_for(*slot, homes).is_some(),
                    _ => false,
                };
                if rax_safe {
                    self.emit_into(&arguments[1], "rcx", homes);
                } else {
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.cmp_reg_reg("rax", "rcx");
                self.assembler.cmov("g", "rax", "rcx");
                return;
            }
            "max" => {
                // Signed maximum, the mirror of min: stack the left operand,
                // evaluate the right, then CMOVL takes the right one when
                // left < right.
                self.emit_expression(&arguments[0], homes);
                let rax_safe = match crate::optimize::peel_parens(Some(&arguments[1])) {
                    Some(Expr::IntLiteral { .. }) => true,
                    Some(Expr::Name { slot, .. }) => home_for(*slot, homes).is_some(),
                    _ => false,
                };
                if rax_safe {
                    self.emit_into(&arguments[1], "rcx", homes);
                } else {
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.cmp_reg_reg("rax", "rcx");
                self.assembler.cmov("l", "rax", "rcx");
                return;
            }
            "clamp" => {
                // clamp(x, lo, hi) is min(max(x, lo), hi). Evaluate the three
                // arguments left to right, keeping each earlier value on the
                // stack while the next one is computed. When lo > hi the
                // outer min wins and the result is hi.
                self.emit_expression(&arguments[0], homes);
                // A literal or home-having bound loads straight into the
                // compare register: rax is untouched, so no dance is needed.
                // The clamp twin's lo and hi are exactly this shape.
                let lo_safe = match crate::optimize::peel_parens(Some(&arguments[1])) {
                    Some(Expr::IntLiteral { .. }) => true,
                    Some(Expr::Name { slot, .. }) => home_for(*slot, homes).is_some(),
                    _ => false,
                };
                if lo_safe {
                    self.emit_into(&arguments[1], "rcx", homes);
                } else {
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.cmp_reg_reg("rax", "rcx");
                self.assembler.cmov("l", "rax", "rcx");
                let hi_safe = match crate::optimize::peel_parens(Some(&arguments[2])) {
                    Some(Expr::IntLiteral { .. }) => true,
                    Some(Expr::Name { slot, .. }) => home_for(*slot, homes).is_some(),
                    _ => false,
                };
                if hi_safe {
                    self.emit_into(&arguments[2], "rcx", homes);
                } else {
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[2], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.cmp_reg_reg("rax", "rcx");
                self.assembler.cmov("g", "rax", "rcx");
                return;
            }
            "pow" => {
                // Exponentiation by squaring with wrapping multiplies. A
                // negative exponent is 0 by definition; exponent 0 is 1,
                // including 0^0. The loop runs at most 63 times.
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                let exponent_bound = proven_nonnegative_bound(&arguments[1]);
                if let Some(bound) = exponent_bound.filter(|b| *b <= 15) {
                    // The proof caps the exponent under 16, so a straight-line
                    // bit chain replaces the loop and the negative-exponent
                    // check drops: one 5-instruction step per possible bit,
                    // each selecting between the identity and the current base
                    // with CMOV and squaring the base for the next bit.
                    let bits = (u128::BITS - bound.leading_zeros()) as usize;
                    self.assembler.mov_imm32("rdx", 1);
                    for bit in 0..bits {
                        // The identity must be reloaded every step: a clear
                        // bit multiplies by 1, not by the running result.
                        self.assembler.mov_imm32("r8", 1);
                        self.assembler.test_imm("rcx", 1 << bit);
                        self.assembler.cmov("ne", "r8", "rax");
                        self.assembler.imul("rdx", "r8");
                        if bit + 1 < bits {
                            self.assembler.imul("rax", "rax");
                        }
                    }
                    self.assembler.mov_reg_reg("rax", "rdx");
                    return;
                }
                let zero = self.fresh("pow.zero");
                let loop_label = self.fresh("pow.loop");
                let end = self.fresh("pow.end");
                if exponent_bound.is_none() {
                    self.assembler.test("rcx");
                    self.assembler.jcc("s", &zero);
                }
                self.assembler.mov_imm32("rdx", 1);
                self.assembler.label(&loop_label);
                // Multiply by the base only when the current bit is set, using
                // CMOV instead of a second branch. r8 reloads the identity
                // every iteration: the CMOV overwrites it from rax when the
                // bit is set, so a clear bit must reset it to 1.
                self.assembler.test_imm("rcx", 1);
                self.assembler.mov_imm32("r8", 1);
                self.assembler.cmov("ne", "r8", "rax");
                self.assembler.imul("rdx", "r8");
                self.assembler.imul("rax", "rax");
                self.assembler.shift_imm(5, "rcx", 1);
                self.assembler.jcc("ne", &loop_label);
                self.assembler.mov_reg_reg("rax", "rdx");
                self.assembler.jmp(&end);
                if exponent_bound.is_none() {
                    self.assembler.label(&zero);
                    self.assembler.xor_zero("rax");
                }
                self.assembler.label(&end);
                return;
            }
            "gcd" => {
                // Euclidean GCD over unsigned magnitudes. abs wraps at
                // i64::MIN like the abs builtin, so gcd(i64.min, 0) is
                // i64::min; the remainder loop itself never divides by zero
                // because the zero divisor ends the loop instead.
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                // Range provenance: when both arguments are provably
                // non-negative (a literal or a value masked by one) the
                // SAR-mask XOR-SUB abs chain is dead and drops. When both are
                // additionally under 2^32 the remainder loop divides in 32
                // bits, about twice the throughput of a 64-bit div; the
                // loop-carried values stay under 2^32 because every remainder
                // is below its divisor.
                let bound_a = proven_nonnegative_bound(&arguments[0]);
                let bound_b = proven_nonnegative_bound(&arguments[1]);
                let small = matches!(
                    (bound_a, bound_b),
                    (Some(a), Some(b)) if a < 1u128 << 32 && b < 1u128 << 32
                );
                if bound_a.is_none() || bound_b.is_none() {
                    // |a| lands directly in rax and |b| directly in rcx through
                    // the SAR-mask XOR-SUB chain. The masks travel in r9 and r8:
                    // scratch registers that can never be a variable home, since
                    // a home may occupy r10 or r11 and must survive the builtin.
                    self.assembler.mov_reg_reg("r9", "rax");
                    self.assembler.mov_reg_reg("r8", "rcx");
                    self.assembler.shift_imm(7, "r9", 63);
                    self.assembler.shift_imm(7, "r8", 63);
                    self.assembler.binary(0x31, "rax", "r9");
                    self.assembler.binary(0x29, "rax", "r9");
                    self.assembler.binary(0x31, "rcx", "r8");
                    self.assembler.binary(0x29, "rcx", "r8");
                }
                if small {
                    // Defensive zero-extends: the proof shapes already leave
                    // the upper halves clean, but two 3-byte moves make the
                    // 32-bit loop's precondition explicit.
                    self.assembler.mov_reg_reg32("rax", "rax");
                    self.assembler.mov_reg_reg32("rcx", "rcx");
                }
                let loop_label = self.fresh("gcd.loop");
                let done = self.fresh("gcd.done");
                let wide = self.fresh("gcd.wide");
                let step = self.fresh("gcd.step");
                self.assembler.label(&loop_label);
                self.assembler.test("rcx");
                self.assembler.jcc("z", &done);
                if small {
                    self.assembler.xor_zero("rdx");
                    self.assembler.divide32("rcx");
                } else {
                    // Dynamic narrowing, the shape rustc emits for `u64 %`:
                    // `(x | y) >> 32 == 0` costs a dead rdx probe (div
                    // overwrites it anyway) and, when both operands sit
                    // under 2^32, a 32-bit divide runs at about twice the
                    // throughput. The Euclid remainder is below its divisor,
                    // so once the pair narrows it stays narrow; the probe
                    // re-verifies every iteration.
                    self.assembler.mov_reg_reg("rdx", "rax");
                    self.assembler.binary(0x09, "rdx", "rcx");
                    self.assembler.shift_imm(5, "rdx", 32);
                    self.assembler.jcc("ne", &wide);
                    self.assembler.xor_zero("rdx");
                    self.assembler.divide32("rcx");
                    self.assembler.jmp(&step);
                    self.assembler.label(&wide);
                    self.assembler.xor_zero("rdx");
                    self.assembler.divide("rcx", false);
                    self.assembler.label(&step);
                }
                self.assembler.mov_reg_reg("rax", "rcx");
                self.assembler.mov_reg_reg("rcx", "rdx");
                self.assembler.jmp(&loop_label);
                self.assembler.label(&done);
                return;
            }
            "lcm" => {
                // lcm(a,b) is |a| / gcd(|a|,|b|) * |b|. The magnitudes use
                // the abs NEG/CMOVS sequence; the gcd loop is the same as the
                // gcd builtin. Zero divisors answer 0. The final multiply
                // wraps like every other Cairn multiply.
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                // Range provenance, as in gcd: proven non-negative
                // arguments drop the abs chain; both under 2^32 switch the
                // remainder loop and the final quotient to 32-bit divides.
                // The loop-carried g and the divisor copy stay under 2^32
                // because every remainder is below its divisor.
                let bound_a = proven_nonnegative_bound(&arguments[0]);
                let bound_b = proven_nonnegative_bound(&arguments[1]);
                let small = matches!(
                    (bound_a, bound_b),
                    (Some(a), Some(b)) if a < 1u128 << 32 && b < 1u128 << 32
                );
                if bound_a.is_none() || bound_b.is_none() {
                    // The magnitudes use the same in-place SAR-mask XOR-SUB
                    // chain as gcd, in r8 and r9 only: scratch registers that
                    // can never be a variable home, since a home may occupy
                    // r10 or r11 and must survive the builtin.
                    self.assembler.mov_reg_reg("r9", "rax");
                    self.assembler.mov_reg_reg("r8", "rcx");
                    self.assembler.shift_imm(7, "r9", 63);
                    self.assembler.shift_imm(7, "r8", 63);
                    self.assembler.binary(0x31, "rax", "r9");
                    self.assembler.binary(0x29, "rax", "r9");
                    self.assembler.binary(0x31, "rcx", "r8");
                    self.assembler.binary(0x29, "rcx", "r8");
                }
                // r8 keeps |a| and r9 keeps |b| for the final multiply.
                self.assembler.mov_reg_reg("r8", "rax");
                self.assembler.mov_reg_reg("r9", "rcx");
                if small {
                    self.assembler.mov_reg_reg32("rax", "rax");
                    self.assembler.mov_reg_reg32("rcx", "rcx");
                    // The keepers must be zero-extended too: they feed the
                    // 32-bit quotient's multiply.
                    self.assembler.mov_reg_reg32("r8", "r8");
                    self.assembler.mov_reg_reg32("r9", "r9");
                }
                let loop_label = self.fresh("lcm.loop");
                let done = self.fresh("lcm.done");
                let zero = self.fresh("lcm.zero");
                let end = self.fresh("lcm.end");
                let wide = self.fresh("lcm.wide");
                let step = self.fresh("lcm.step");
                let final_wide = self.fresh("lcm.final_wide");
                let final_step = self.fresh("lcm.final_step");
                self.assembler.label(&loop_label);
                self.assembler.test("rcx");
                self.assembler.jcc("z", &done);
                if small {
                    self.assembler.xor_zero("rdx");
                    self.assembler.divide32("rcx");
                } else {
                    // Dynamic narrowing, as in gcd.
                    self.assembler.mov_reg_reg("rdx", "rax");
                    self.assembler.binary(0x09, "rdx", "rcx");
                    self.assembler.shift_imm(5, "rdx", 32);
                    self.assembler.jcc("ne", &wide);
                    self.assembler.xor_zero("rdx");
                    self.assembler.divide32("rcx");
                    self.assembler.jmp(&step);
                    self.assembler.label(&wide);
                    self.assembler.xor_zero("rdx");
                    self.assembler.divide("rcx", false);
                    self.assembler.label(&step);
                }
                self.assembler.mov_reg_reg("rax", "rcx");
                self.assembler.mov_reg_reg("rcx", "rdx");
                self.assembler.jmp(&loop_label);
                self.assembler.label(&done);
                self.assembler.test("rax");
                self.assembler.jcc("z", &zero);
                // r8 keeps |a| and r9 |b| across the loop; the divisor copy
                // takes rcx and the multiply reads both keepers.
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.mov_reg_reg("rax", "r8");
                if small {
                    self.assembler.xor_zero("rdx");
                    self.assembler.divide32("rcx");
                } else {
                    // The quotient runs once per lcm; the same probe still
                    // pays when both operands sit under 2^32.
                    self.assembler.mov_reg_reg("rdx", "rax");
                    self.assembler.binary(0x09, "rdx", "rcx");
                    self.assembler.shift_imm(5, "rdx", 32);
                    self.assembler.jcc("ne", &final_wide);
                    self.assembler.xor_zero("rdx");
                    self.assembler.divide32("rcx");
                    self.assembler.jmp(&final_step);
                    self.assembler.label(&final_wide);
                    self.assembler.xor_zero("rdx");
                    self.assembler.divide("rcx", false);
                    self.assembler.label(&final_step);
                }
                self.assembler.imul("rax", "r9");
                self.assembler.jmp(&end);
                self.assembler.label(&zero);
                self.assembler.xor_zero("rax");
                self.assembler.label(&end);
                return;
            }
            "isqrt" => {
                // floor(sqrt(x)) via SSE2: convert, sqrtsd, truncate, then
                // correct by at most one either way, since sqrtsd's nearest
                // rounding can cross an integer boundary for large squares
                // (x = k*k - 1 truncates to k). The down step squares t; the
                // up step guards t+1 against 3037000499 so (t+1)^2 cannot
                // overflow. A negative argument answers 0.
                self.emit_expression(&arguments[0], homes);
                self.assembler.mov_reg_reg("rdx", "rax");
                let zero = self.fresh("isqrt.zero");
                let up = self.fresh("isqrt.up");
                let end = self.fresh("isqrt.end");
                let proven = proven_nonnegative_bound(&arguments[0]).is_some();
                if !proven {
                    self.assembler.test("rax");
                    self.assembler.jcc("s", &zero);
                }
                self.assembler.pxor("xmm0", "xmm0");
                self.assembler.cvtsi2sd("xmm0", "rax");
                self.assembler.sqrtsd("xmm0", "xmm0");
                self.assembler.cvttsd2si("rax", "xmm0");
                // Down: t squared above x means t came from a rounded-up
                // square root of x = k*k - 1.
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.imul("rcx", "rcx");
                self.assembler.cmp_reg_reg("rcx", "rdx");
                self.assembler.jcc("le", &up);
                self.assembler.step("rax", true);
                // Up: a rounded-down square root truncates one low.
                self.assembler.label(&up);
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.step("rcx", false);
                self.assembler.mov_imm64("r8", 3037000499);
                self.assembler.cmp_reg_reg("rcx", "r8");
                self.assembler.jcc("g", &end);
                self.assembler.imul("rcx", "rcx");
                self.assembler.cmp_reg_reg("rcx", "rdx");
                self.assembler.jcc("g", &end);
                self.assembler.step("rax", false);
                self.assembler.jmp(&end);
                if !proven {
                    self.assembler.label(&zero);
                    self.assembler.xor_zero("rax");
                }
                self.assembler.label(&end);
                return;
            }
            "str_eq" => {
                // rep-string equality: repne scasb measures a's length into
                // rcx (rcx ends at -1 - (len+1), so NOT rcx recovers len+1),
                // rdi rewinds to a's start, and one repz cmpsb compares
                // len+1 bytes against b; ZF then answers directly. rax is
                // zeroed so the setcc helper's widening movzx is safe. rsi
                // and rdi are variable homes, saved and restored on the
                // single exit path.
                self.emit_expression(&arguments[0], homes);
                self.assembler.push("rax");
                self.depth += 8;
                self.emit_expression(&arguments[1], homes);
                self.assembler.mov_reg_reg("rdx", "rax");
                self.assembler.pop("rax");
                self.depth -= 8;
                self.assembler.push("rsi");
                self.assembler.push("rdi");
                self.depth += 16;
                let end = self.fresh("str_eq.end");
                self.assembler.mov_reg_reg("rdi", "rax");
                self.assembler.xor_zero("rax");
                self.assembler.mov_imm64("rcx", -1);
                self.assembler.repne_scasb();
                // rcx ends at -1 - (len+1), so NOT rcx recovers len+1.
                self.assembler.unary(2, "rcx");
                // repne scasb left rdi one past a's terminator; rewind it
                // to a's start, or the compare would read past a.
                self.assembler.binary(0x29, "rdi", "rcx");
                self.assembler.mov_reg_reg("rsi", "rdx");
                self.assembler.repz_cmpsb();
                self.assembler.setcc("z");
                self.assembler.label(&end);
                self.assembler.pop("rdi");
                self.assembler.pop("rsi");
                self.depth -= 16;
                return;
            }
            "str_cmp" => {
                // Lexicographic byte compare: -1, 0 or 1. One repz cmpsb
                // over a's length (terminator included) does the walking; a
                // mismatch leaves both pointers one past the differing
                // bytes, so they step back and the unsigned byte order
                // decides: rax loads a's byte from rdi, r8 b's byte from
                // rsi, so the cmp matches the byte-loop's operand order and
                // SETAE plus LEA turns the carry into -1/1 without branches.
                // A shared terminator sets ZF and answers 0; a prefix
                // answers -1 because its terminator 0 loses. rsi and rdi
                // are variable homes, saved and restored on the single exit.
                self.emit_expression(&arguments[0], homes);
                self.assembler.push("rax");
                self.depth += 8;
                self.emit_expression(&arguments[1], homes);
                self.assembler.mov_reg_reg("rdx", "rax");
                self.assembler.pop("rax");
                self.depth -= 8;
                self.assembler.push("rsi");
                self.assembler.push("rdi");
                self.depth += 16;
                let equal = self.fresh("str_cmp.equal");
                let end = self.fresh("str_cmp.end");
                self.assembler.mov_reg_reg("rdi", "rax");
                self.assembler.xor_zero("rax");
                self.assembler.mov_imm64("rcx", -1);
                self.assembler.repne_scasb();
                // rcx ends at -1 - (len+1), so NOT rcx recovers len+1.
                self.assembler.unary(2, "rcx");
                // repne scasb left rdi one past a's terminator; rewind it
                // to a's start, or the compare would read past a.
                self.assembler.binary(0x29, "rdi", "rcx");
                self.assembler.mov_reg_reg("rsi", "rdx");
                self.assembler.repz_cmpsb();
                self.assembler.jcc("z", &equal);
                self.assembler.step("rsi", true);
                self.assembler.step("rdi", true);
                self.assembler.movzx_load8("rax", "rdi");
                self.assembler.movzx_load8("r8", "rsi");
                self.assembler.cmp_reg_reg("rax", "r8");
                self.assembler.setcc("ae");
                self.assembler.lea_scale("rax", "rax", "rax", 0, -1);
                self.assembler.jmp(&end);
                self.assembler.label(&equal);
                self.assembler.xor_zero("rax");
                self.assembler.label(&end);
                self.assembler.pop("rdi");
                self.assembler.pop("rsi");
                self.depth -= 16;
                return;
            }
            "str_chr" => {
                // SSE2 scan inline: rax walks the text, rcx holds the search
                // byte masked to 0-255 (print_char's convention) and is then
                // broadcast across xmm0, r9 keeps the start so the found
                // branches answer the index, and the terminator answers -1.
                // A byte-at-a-time prologue walks to 16-byte alignment, then a
                // pcmpeqb/movmskb loop tests 16 bytes per step; rax is aligned
                // at the SIMD loop, so the 16-byte load never crosses a page.
                // r8 and r9 are scratch registers that can never be a variable
                // home, and only rcx rdx r8 r9 and xmm0..xmm3 are clobbered.
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.mov_reg_reg("r9", "rax");
                self.assembler.arith_imm(4, "rcx", 255);
                self.assembler.movq_from_reg("xmm0", "rcx");
                // Four doublings take one byte to a full 16-byte broadcast;
                // stopping at punpckldq leaves the high 8 lanes zero, which
                // would spuriously match terminator and padding bytes.
                self.assembler.punpcklbw("xmm0", "xmm0");
                self.assembler.punpcklwd("xmm0", "xmm0");
                self.assembler.punpckldq("xmm0", "xmm0");
                self.assembler.punpcklqdq("xmm0", "xmm0");
                // A literal argument has a compile-time length: an unrolled
                // needle-only scan replaces the alignment prologue and the
                // terminator-carrying loop. Each chunk's match bits are
                // masked to positions up to and including the terminator, so
                // bytes read past the literal can never match, and the
                // terminator chunk keeps the zero-byte answer at the length.
                let literal_length = match
                    crate::optimize::peel_parens(Some(&arguments[0])).unwrap()
                {
                    Expr::StrLiteral { text, .. }
                        if text.len() <= 256 && !text.as_bytes().contains(&0) =>
                        Some(text.len() as i64),
                    _ => None,
                };
                if let Some(length) = literal_length {
                    let found = self.fresh("str_chr.chunk");
                    let end = self.fresh("str_chr.end");
                    let mut offset = 0i64;
                    loop {
                        if offset > 0 {
                            self.assembler.add_imm("rax", 16);
                        }
                        self.assembler.movdqu_load_base("xmm1", "rax");
                        self.assembler.pcmpeqb("xmm1", "xmm0");
                        self.assembler.movmskb("rdx", "xmm1");
                        let valid = length - offset + 1;
                        if valid < 16 {
                            self.assembler.arith_imm(4, "rdx", (1i64 << valid) - 1);
                        }
                        self.assembler.test("rdx");
                        self.assembler.jcc("nz", &found);
                        offset += 16;
                        if offset > length {
                            break;
                        }
                    }
                    self.assembler.mov_imm64("rax", -1);
                    self.assembler.jmp(&end);
                    self.assembler.label(&found);
                    self.assembler.tzcnt("rcx", "rdx");
                    self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
                    self.assembler.binary(0x29, "rax", "r9");
                    self.assembler.label(&end);
                    return;
                }
                self.assembler.pxor("xmm2", "xmm2");
                // No alignment prologue: movdqu is architecturally
                // unaligned-safe and the chunk loop's masks are
                // position-based, so the walk to a 16-byte boundary was pure
                // per-call overhead. The match mask goes to rdx, the
                // terminator mask to r8; rcx is free after the broadcast.
                let simd = self.fresh("str_chr.simd");
                let simd_found = self.fresh("str_chr.simd_found");
                let simd_no_match = self.fresh("str_chr.simd_no_match");
                let simd_absent = self.fresh("str_chr.simd_absent");
                let end = self.fresh("str_chr.end");
                self.assembler.label(&simd);
                self.assembler.movdqu_load_base("xmm1", "rax");
                self.assembler.pcmpeqb("xmm1", "xmm0");
                self.assembler.movmskb("rdx", "xmm1");
                self.assembler.movdqu_load_base("xmm1", "rax");
                self.assembler.pcmpeqb("xmm1", "xmm2");
                self.assembler.movmskb("r8", "xmm1");
                self.assembler.test("rdx");
                self.assembler.jcc("z", &simd_no_match);
                self.assembler.tzcnt("rcx", "rdx");
                self.assembler.test("r8");
                self.assembler.jcc("z", &simd_found);
                self.assembler.tzcnt("r8", "r8");
                // Strictly lower, not at-or-equal: a byte cannot equal both a
                // nonzero search byte and zero, so an equal match bit means
                // the search byte is 0 and the match IS the terminator, which
                // answers its index (the length) per the contract.
                self.assembler.cmp_reg_reg("r8", "rcx");
                self.assembler.jcc("b", &simd_absent);
                self.assembler.label(&simd_found);
                self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
                self.assembler.binary(0x29, "rax", "r9");
                self.assembler.jmp(&end);
                self.assembler.label(&simd_no_match);
                self.assembler.test("r8");
                self.assembler.jcc("nz", &simd_absent);
                self.assembler.add_imm("rax", 16);
                self.assembler.jmp(&simd);
                self.assembler.label(&simd_absent);
                self.assembler.mov_imm64("rax", -1);
                self.assembler.label(&end);
                return;
            }
            "str_str" => {
                // SSE2 first-byte filter: rax walks 16-byte-aligned blocks,
                // pcmpeqb against the broadcast first byte produces the
                // candidate mask, and each candidate is verified with one
                // repz cmpsb of sublen bytes against the sub start. The
                // verify stops at the text's own zero terminator (sub bytes
                // are never zero), so it never reads past the text;
                // candidates at or past the terminator are clipped before
                // the bit loop, since a byte past the text that coincides
                // with the first sub byte could otherwise verify against
                // garbage. rsi and rdi are variable homes, saved and
                // restored on the single exit path.
                if !self.uses_rcx(&arguments[0], homes) {
                    // The base's own lowering never writes rcx, so bind the
                    // second argument in place first and skip the stack park.
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.push("rdi");
                self.assembler.push("rsi");
                self.depth += 16;
                let sublen_scan = self.fresh("str_str.sublen_scan");
                let sublen_done = self.fresh("str_str.sublen_done");
                let block = self.fresh("str_str.block");
                let bit_iter = self.fresh("str_str.bit_iter");
                let block_found = self.fresh("str_str.block_found");
                let exhausted = self.fresh("str_str.exhausted");
                let found = self.fresh("str_str.found");
                let absent = self.fresh("str_str.absent");
                let zero = self.fresh("str_str.zero");
                let end = self.fresh("str_str.end");
                self.assembler.mov_reg_reg("r9", "rax");
                self.assembler.mov_reg_reg("r8", "rcx");
                // Sub length: a NUL-free literal's length is compile-time
                // known, so the byte walk folds to an immediate; any other
                // shape walks the sub with rcx until the terminator.
                let sublen = match
                    crate::optimize::peel_parens(Some(&arguments[1])).unwrap()
                {
                    Expr::StrLiteral { text, .. }
                        if !text.as_bytes().contains(&0) =>
                        Some(text.len() as i64),
                    _ => None,
                };
                if let Some(length) = sublen {
                    self.assembler.mov_imm32("rdx", length);
                } else {
                    self.assembler.xor_zero("rdx");
                    self.assembler.label(&sublen_scan);
                    self.assembler.movzx_load8("rsi", "rcx");
                    self.assembler.test("rsi");
                    self.assembler.jcc("z", &sublen_done);
                    self.assembler.step("rcx", false);
                    self.assembler.step("rdx", false);
                    self.assembler.jmp(&sublen_scan);
                    self.assembler.label(&sublen_done);
                }
                // An empty sub answers 0 before any scanning.
                self.assembler.test("rdx");
                self.assembler.jcc("z", &zero);
                // First sub byte in rcx, broadcast across xmm0; xmm2 zeroed.
                self.assembler.movzx_load8("rcx", "r8");
                self.assembler.movq_from_reg("xmm0", "rcx");
                self.assembler.punpcklbw("xmm0", "xmm0");
                self.assembler.punpcklwd("xmm0", "xmm0");
                self.assembler.punpckldq("xmm0", "xmm0");
                self.assembler.punpcklqdq("xmm0", "xmm0");
                self.assembler.pxor("xmm2", "xmm2");
                // A NUL-free literal needle of at most 8 bytes verifies by
                // masked qword compare: the padded needle and its mask live
                // in r8 and rdx (both free after the broadcast), and each
                // candidate is one load, one and and one cmp instead of a
                // repz cmpsb walk.
                let needle_verify: Option<(i64, i64)> = match
                    crate::optimize::peel_parens(Some(&arguments[1])).unwrap()
                {
                    Expr::StrLiteral { text, .. }
                        if !text.is_empty() && text.len() <= 8
                            && !text.as_bytes().contains(&0) => {
                        let mut value = 0i64;
                        for (index, byte) in text.as_bytes().iter().enumerate() {
                            value |= ((*byte as i64) << (8 * index));
                        }
                        let mask: i64 = if text.len() == 8 {
                            -1
                        } else {
                            (1i64 << (8 * text.len() as u32)) - 1
                        };
                        Some((value, mask))
                    }
                    _ => None,
                };
                if let Some((needle, mask)) = needle_verify {
                    if mask != -1 {
                        if (-0x80000000..=0x7FFFFFFF).contains(&mask) {
                            self.assembler.mov_imm32("rdx", mask);
                        } else {
                            self.assembler.mov_imm64("rdx", mask);
                        }
                    }
                    if (-0x80000000..=0x7FFFFFFF).contains(&needle) {
                        self.assembler.mov_imm32("r8", needle);
                    } else {
                        self.assembler.mov_imm64("r8", needle);
                    }
                }
                // No alignment prologue: movdqu is architecturally
                // unaligned-safe and the clip logic below is
                // position-based, so the walk to a 16-byte boundary was
                // pure per-call overhead; the block loop covers offset 0.
                // The candidate mask goes to rsi, the terminator mask to
                // rdi.
                self.assembler.label(&block);
                self.assembler.movdqu_load_base("xmm1", "rax");
                self.assembler.pcmpeqb("xmm1", "xmm0");
                self.assembler.movmskb("rsi", "xmm1");
                self.assembler.movdqu_load_base("xmm1", "rax");
                self.assembler.pcmpeqb("xmm1", "xmm2");
                self.assembler.movmskb("rdi", "xmm1");
                // Clip: keep only candidate bits strictly below the first
                // terminator byte, or a byte past the text that coincides
                // with the first sub byte could verify against garbage.
                self.assembler.test("rdi");
                self.assembler.jcc("z", &bit_iter);
                self.assembler.tzcnt("rcx", "rdi");
                self.assembler.mov_imm32("rdi", 1);
                self.assembler.shift_cl_reg("rdi", 4);
                self.assembler.step("rdi", true);
                self.assembler.binary(0x21, "rsi", "rdi");
                // Bit iteration: verify each candidate at p = rax + bit.
                self.assembler.label(&bit_iter);
                self.assembler.test("rsi");
                self.assembler.jcc("z", &exhausted);
                self.assembler.tzcnt("rcx", "rsi");
                self.assembler.push("rsi");
                self.assembler.lea_scale("rsi", "rax", "rcx", 0, 0);
                if let Some((_, mask)) = needle_verify {
                    self.assembler.mov_load("rdi", "rsi");
                    if mask != -1 {
                        self.assembler.binary(0x21, "rdi", "rdx");
                    }
                    self.assembler.cmp_reg_reg("rdi", "r8");
                } else {
                    self.assembler.mov_reg_reg("rdi", "r8");
                    self.assembler.mov_reg_reg("rcx", "rdx");
                    self.assembler.repz_cmpsb();
                }
                self.assembler.pop("rsi");
                self.assembler.jcc("e", &block_found);
                self.assembler.lea_imm("rcx", "rsi", -1);
                self.assembler.binary(0x21, "rsi", "rcx");
                self.assembler.jmp(&bit_iter);
                self.assembler.label(&exhausted);
                // rdi was a verify scratch: re-derive the terminator mask.
                self.assembler.movdqu_load_base("xmm1", "rax");
                self.assembler.pcmpeqb("xmm1", "xmm2");
                self.assembler.movmskb("rdi", "xmm1");
                self.assembler.test("rdi");
                self.assembler.jcc("nz", &absent);
                self.assembler.add_imm("rax", 16);
                self.assembler.jmp(&block);
                self.assembler.label(&block_found);
                self.assembler.tzcnt("rcx", "rsi");
                self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
                self.assembler.label(&found);
                self.assembler.binary(0x29, "rax", "r9");
                self.assembler.jmp(&end);
                self.assembler.label(&absent);
                self.assembler.mov_imm64("rax", -1);
                self.assembler.jmp(&end);
                self.assembler.label(&zero);
                self.assembler.xor_zero("rax");
                self.assembler.label(&end);
                self.assembler.pop("rsi");
                self.assembler.pop("rdi");
                self.depth -= 16;
                return;
            }
            "rotr" => {
                self.emit_rotate_into(&arguments[0], &arguments[1], "rax", homes, 1);
                return;
            }
            "exit" => {
                // `exit(code)` stops the program: the value goes straight to the
                // platform exit path. Without this arm the call fell through to a
                // user function named exit, which never exists, so the artifact
                // carried a fixup to "fn.exit".
                self.emit_expression(&arguments[0], homes);
                // Buffered output must reach the stream before the process stops:
                // the code is parked while flush runs, and call_site keeps the
                // stack aligned around it.
                self.assembler.push("rax");
                self.depth += 8;
                self.call_site(crate::runtime::OUT_FLUSH_LABEL);
                self.assembler.pop("rax");
                self.depth -= 8;
                if self.target == crate::target::Target::Linux {
                    self.assembler.mov_reg_reg("rdi", "rax");
                    self.assembler.mov_imm32("rax", 60);
                    self.assembler.syscall();
                    self.assembler.hlt();
                } else {
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.direct_indirect_call("ExitProcess");
                    self.assembler.hlt();
                }
                return;
            }
            "print" | "print_char" | "print_hex" | "print_str" => {
                self.emit_expression(&arguments[0], homes);
                self.assembler.push("rax");
                self.depth += 8;
                let label = match name {
                    "print" => PRINT_LABEL,
                    "print_char" => PRINT_CHAR_LABEL,
                    "print_hex" => PRINT_HEX_LABEL,
                    _ => crate::runtime::PRINT_STR_LABEL,
                };
                self.call_site(label);
                self.depth -= 8;
                self.assembler.pop("rax");
            }
            "str_rchr" => {
                // The SIMD forward scan remembers the last match: each
                // chunk's match mask updates a candidate held at [rsp], and
                // the scan runs to the terminator. The zero byte matches the
                // terminator itself, so it answers the length exactly as
                // str_chr does; bytes past the terminator can never win
                // because the terminator chunk's mask clips to the
                // terminator bit inclusive.
                if !self.uses_rcx(&arguments[0], homes) {
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.mov_reg_reg("r9", "rax");
                self.assembler.arith_imm(4, "rcx", 255);
                self.assembler.movq_from_reg("xmm0", "rcx");
                self.assembler.punpcklbw("xmm0", "xmm0");
                self.assembler.punpcklwd("xmm0", "xmm0");
                self.assembler.punpckldq("xmm0", "xmm0");
                self.assembler.punpcklqdq("xmm0", "xmm0");
                self.assembler.pxor("xmm2", "xmm2");
                let simd = self.fresh("str_rchr.simd");
                let advance = self.fresh("str_rchr.advance");
                let no_terminator = self.fresh("str_rchr.no_term");
                let end = self.fresh("str_rchr.end");
                // The candidate starts absent and lives at [rsp].
                self.assembler.mov_imm64("rax", -1);
                self.assembler.push("rax");
                self.depth += 8;
                self.assembler.mov_reg_reg("rax", "r9");
                self.assembler.label(&simd);
                self.assembler.movdqu_load_base("xmm1", "rax");
                self.assembler.pcmpeqb("xmm1", "xmm0");
                self.assembler.movmskb("rdx", "xmm1");
                self.assembler.movdqu_load_base("xmm1", "rax");
                self.assembler.pcmpeqb("xmm1", "xmm2");
                self.assembler.movmskb("r8", "xmm1");
                self.assembler.test("rdx");
                self.assembler.jcc("z", &advance);
                self.assembler.test("r8");
                self.assembler.jcc("z", &no_terminator);
                // The terminator is in this chunk: keep the match bits at or
                // below it (at = the zero search byte's own match) and drop
                // the past-the-terminator bytes the 16-byte load read.
                self.assembler.tzcnt("rcx", "r8");
                self.assembler.mov_imm32("r8", 2);
                self.assembler.shift_cl_reg("r8", 4);
                self.assembler.sub_imm("r8", 1);
                self.assembler.binary(0x21, "rdx", "r8");
                self.assembler.test("rdx");
                self.assembler.jcc("z", &end);
                self.assembler.bsr("rcx", "rdx");
                self.assembler.lea_scale("rcx", "rcx", "rax", 0, 0);
                self.assembler.binary(0x29, "rcx", "r9");
                self.assembler.mov_store_rsp("rcx");
                self.assembler.jmp(&end);
                self.assembler.label(&no_terminator);
                self.assembler.bsr("rcx", "rdx");
                self.assembler.lea_scale("rcx", "rcx", "rax", 0, 0);
                self.assembler.binary(0x29, "rcx", "r9");
                self.assembler.mov_store_rsp("rcx");
                self.assembler.label(&advance);
                self.assembler.test("r8");
                self.assembler.jcc("nz", &end);
                self.assembler.add_imm("rax", 16);
                self.assembler.jmp(&simd);
                self.assembler.label(&end);
                self.assembler.pop("rax");
                self.depth -= 8;
                return;
            }
            "str_starts_with" => {
                // Byte loop: the prefix answers 1 at its own terminator, so
                // an exhausted prefix wins before any compare; a text that
                // ends first fails the compare (its zero byte differs from
                // the prefix's nonzero byte).
                if !self.uses_rcx(&arguments[0], homes) {
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                let scan = self.fresh("str_starts.scan");
                let matched = self.fresh("str_starts.matched");
                let failed = self.fresh("str_starts.failed");
                let end = self.fresh("str_starts.end");
                self.assembler.label(&scan);
                self.assembler.movzx_load8("rdx", "rax");
                self.assembler.movzx_load8("r8", "rcx");
                self.assembler.test("r8");
                self.assembler.jcc("z", &matched);
                self.assembler.cmp_reg_reg("rdx", "r8");
                self.assembler.jcc("ne", &failed);
                self.assembler.step("rax", false);
                self.assembler.step("rcx", false);
                self.assembler.jmp(&scan);
                self.assembler.label(&matched);
                self.assembler.mov_imm32("rax", 1);
                self.assembler.jmp(&end);
                self.assembler.label(&failed);
                self.assembler.xor_zero("rax");
                self.assembler.label(&end);
                return;
            }
            "str_ends_with" => {
                // Two repne scasb walks measure the suffix and the text; the
                // tail then compares with one repz cmpsb. rsi and rdi are
                // variable homes, saved and restored on the single exit
                // path; an empty suffix answers 1 before the compare because
                // a zero-count cmpsb leaves the flags untouched.
                if !self.uses_rcx(&arguments[0], homes) {
                    if !self.bind_second_into_rcx(&arguments[1], homes) {
                        self.emit_value_into(&arguments[1], "rcx", homes);
                    }
                    self.emit_expression(&arguments[0], homes);
                } else {
                    self.emit_expression(&arguments[0], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                    self.emit_expression(&arguments[1], homes);
                    self.assembler.mov_reg_reg("rcx", "rax");
                    self.assembler.pop("rax");
                    self.depth -= 8;
                }
                self.assembler.mov_reg_reg("r9", "rax");
                self.assembler.mov_reg_reg("r8", "rcx");
                self.assembler.push("rdi");
                self.depth += 8;
                self.assembler.mov_reg_reg("rdi", "r8");
                self.assembler.xor_zero("rax");
                self.assembler.mov_imm64("rcx", -1);
                self.assembler.repne_scasb();
                self.assembler.unary(2, "rcx");
                self.assembler.lea_imm("rcx", "rcx", -1);
                self.assembler.mov_reg_reg("rdx", "rcx");
                self.assembler.mov_reg_reg("rdi", "r9");
                self.assembler.xor_zero("rax");
                self.assembler.mov_imm64("rcx", -1);
                self.assembler.repne_scasb();
                self.assembler.unary(2, "rcx");
                self.assembler.lea_imm("rcx", "rcx", -1);
                self.assembler.pop("rdi");
                self.depth -= 8;
                let longer = self.fresh("str_ends.longer");
                let one = self.fresh("str_ends.one");
                let end = self.fresh("str_ends.end");
                self.assembler.cmp_reg_reg("rdx", "rcx");
                self.assembler.jcc("g", &longer);
                self.assembler.test("rdx");
                self.assembler.jcc("z", &one);
                // The tail: rsi = text start + len - suffix length.
                self.assembler.push("rsi");
                self.assembler.push("rdi");
                self.depth += 16;
                self.assembler.lea_scale("rsi", "r9", "rcx", 0, 0);
                self.assembler.binary(0x29, "rsi", "rdx");
                self.assembler.mov_reg_reg("rdi", "r8");
                self.assembler.mov_reg_reg("rcx", "rdx");
                // Zero the answer register before the compare: the xor sets
                // the zero flag, so it must precede the repz cmpsb whose ZF
                // the setcc reads (the str_eq lowering notes the same).
                self.assembler.xor_zero("rax");
                self.assembler.repz_cmpsb();
                self.assembler.pop("rdi");
                self.assembler.pop("rsi");
                self.depth -= 16;
                self.assembler.setcc("z");
                self.assembler.jmp(&end);
                self.assembler.label(&one);
                self.assembler.mov_imm32("rax", 1);
                self.assembler.jmp(&end);
                self.assembler.label(&longer);
                self.assembler.xor_zero("rax");
                self.assembler.label(&end);
                return;
            }
            _ => {
                if name == &self.current_name
                    && self.delta_slot >= 0
                    && self.inline_depth < 7
                    && arguments.len() == 1
                {
                    if let Some(delta) = delta_argument(&arguments[0], self.delta_slot) {
                        self.emit_delta_self_call(delta, homes);
                        return;
                    }
                }
                if name == &self.current_name
                    && self.value_slot >= 0
                    && self.inline_depth < 6
                    && arguments.len() == 2 {
                    let second = crate::optimize::peel_parens(Some(&arguments[1])).unwrap();
                    if !matches!(second, Expr::IntLiteral { .. } | Expr::Call { .. }) {
                        if let Some(delta) = delta_argument(&arguments[0], self.delta_slot) {
                            self.emit_pair_self_call(delta, second, homes);
                            return;
                        }
                    }
                }
                // Two observable arguments (a call, or a division that may trap) must run
                // left to right (SPEC Â§6.1), and more than four arguments need the stack
                // contract; both take the ordered path (ADR-223).
                // A float parameter also rides the ordered path: its
                // positional xmm register is set after the general-purpose
                // pops, so the fast binding path cannot serve it.
                let callee_index = self.function_index.get(name).copied();
                if self.call_has_table_argument(arguments) || self.call_takes_multiword(callee_index) {
                    self.emit_ordered_call(name, arguments, homes, callee_index);
                    return;
                }
                if self.call_takes_float(callee_index, arguments) {
                    self.emit_ordered_call(name, arguments, homes, callee_index);
                    return;
                }
                let observable = arguments.iter()
                    .filter(|argument| argument_observable(argument, &self.pure_functions))
                    .count();
                if arguments.len() > 4 || observable >= 2 {
                    self.emit_ordered_call(name, arguments, homes, callee_index);
                    return;
                }
                // A skipped argument relies on the inline reading the caller's
                // home (an alias) or fusing its shift; when the inline is
                // refused the real call would read an unloaded register, so
                // nothing is skipped unless inlining is guaranteed.
                let skips = if self.foreign_inline_possible(name, arguments, homes) {
                    self.shift_through_skips(name, arguments, homes)
                } else {
                    0u8
                };
                // Arguments bind in reverse order so a later evaluation cannot disturb an
                // earlier binding. An argument whose lowering writes rcx/rdx/r8/r9 (a call, a
                // division or a variable shift) clobbers registers that may already hold a
                // higher-index argument, so it is evaluated first and parked on the stack, then
                // popped once every direct binding is in place. Everything else binds straight
                // into its own register, exactly as before.
                let registers = ["rcx", "rdx", "r8", "r9"];
                let mut parkable = [0usize; 4];
                let mut parkable_len = 0usize;
                for index in 0..arguments.len() {
                    if (skips & (1u8 << index)) != 0
                        || delta_argument(&arguments[index], self.delta_slot).is_some()
                        || matches!(crate::optimize::peel_parens(Some(&arguments[index])).unwrap(),
                            Expr::IntLiteral { .. } | Expr::Name { .. })
                        || !self.uses_rcx(&arguments[index], homes)
                    {
                        continue;
                    }
                    parkable[parkable_len] = index;
                    parkable_len += 1;
                }
                for position in (0..parkable_len).rev() {
                    self.emit_call_argument(&arguments[parkable[position]], homes);
                    self.assembler.push("rax");
                    self.depth += 8;
                }
                if arguments.len() <= 4 {
                    for index in (0..arguments.len()).rev() {
                        if (skips & (1u8 << index)) != 0 || parkable[..parkable_len].contains(&index) {
                            continue;
                        }
                        let argument = &arguments[index];
                        let register = registers[index];
                        if let Expr::IntLiteral { value, .. } = argument {
                            self.assembler.mov_imm64(register, *value as i64);
                        } else if let Expr::Name { slot, .. } = argument {
                            if let Some((base, size)) =
                                self.arrays.iter().find(|(b, _)| *b == *slot)
                            {
                                // An array argument lowers to its element-0
                                // address: the reference the callee receives.
                                self.assembler.lea_rbp(register, self.array_base_disp(*base, *size));
                            } else if let Some(home) = home_for(*slot, homes) {
                                if *slot == self.delta_slot && self.delta_value != 0 {
                                    self.assembler.lea_imm(register, home, -self.delta_value);
                                } else {
                                    self.assembler.mov_reg_reg(register, home);
                                }
                            } else {
                                self.load_slot(*slot, "rax", homes);
                                self.assembler.mov_reg_reg(register, "rax");
                            }
                        } else if let Some(offset) = delta_argument(argument, self.delta_slot) {
                            if self.delta_slot >= 0 {
                                if let Some(home) = home_for(self.delta_slot, homes) {
                                    let effective = -(self.delta_value - offset);
                                    self.assembler.lea_imm(register, home, effective);
                                }
                            }
                        } else {
                            self.emit_into(argument, register, homes);
                        }
                    }
                }
                for position in 0..parkable_len {
                    self.assembler.pop(registers[parkable[position]]);
                    self.depth -= 8;
                }
                if arguments.len() <= 4 {
                    if self.try_emit_foreign_inline(name, arguments, homes) {
                        return;
                    }
                    let label = self.call_target(name, callee_index);
                    self.call_site(&label);
                }
            }
        }
    }

    /// A user call whose arguments are evaluated strictly left to right. Register
    /// A Win32 import call: arguments in rcx/rdx/r8/r9, thirty-two bytes of
    /// shadow space, rsp 16-byte aligned at the call (ADR-403).
    fn emit_extern_call(&mut self, name: &str, arguments: &[Expr], homes: &[(i64, &str)]) {
        // Extra homes ride caller-saved registers, so a Win32 call would destroy
        // them unless they are saved here, exactly as call_site does.
        for home in &self.extra_homes {
            self.assembler.push(home);
            self.depth += 8;
        }
        let count = arguments.len() as i64;
        // Left-to-right evaluation, each word parked; the parking slot is read
        // back relative to rsp after the outgoing area is reserved.
        for argument in arguments {
            self.emit_expression(argument, homes);
            self.assembler.push("rax");
            self.depth += 8;
        }
        let stack_words = (count - 4).max(0);
        let base = 32 + 8 * stack_words;
        let pad = if (self.depth + base) % 16 != 0 { 8 } else { 0 };
        let area = base + pad;
        self.assembler.sub_rsp(area);
        self.depth += area;
        // The parked words sit above the outgoing area: argument i (0-based) is
        // at [rsp + area + 8*(count-1-i)].
        for index in 0..count {
            let offset = area + 8 * (count - 1 - index);
            if index < 4 {
                self.assembler.mov_load_rsp_disp(offset, crate::codegen::ARGUMENT_REGISTERS[index as usize]);
            } else {
                // Windows passes argument five and later above the shadow space.
                self.assembler.mov_load_rsp_disp(offset, "rax");
                self.assembler.mov_store_rsp_disp(32 + 8 * (index - 4), "rax");
            }
        }
        let import_name = name.rsplit("::").next().unwrap_or("");
        let dll = self.extern_dlls.get(name).map(|dll| dll.as_str()).unwrap_or(crate::image::IMPORT_DLL);
        self.assembler.call_indirect_iat_for(dll, import_name);
        // Release the outgoing area and the parked arguments together; leaving
        // the parked words behind corrupts the epilogue's stack.
        self.assembler.add_rsp(area + 8 * count);
        self.depth -= area + 8 * count;
        for home in self.extra_homes.iter().rev() {
            self.assembler.pop(home);
            self.depth -= 8;
        }
    }
    /// Trap with exit code 3: the arena or a buffer ran out.
    /// The library reader: eight little-endian bytes at `view[at]`. The
    /// bounds check is the slice rule (at in 0..len-7), then one unaligned
    /// 64-bit load; an out-of-range read traps with the same exit 3 as an
    /// indexed slice read.
    fn emit_read_i64_le(&mut self, parameters: &[crate::syntax::Parameter],
                        homes: &[(i64, &str)]) {
        let view = parameters[0].slot;
        let at = parameters[1].slot;
        self.load_slot(at, "rax", homes);
        self.load_slot(view + 1, "rdx", homes);
        let trap = self.fresh("read_i64.trap");
        let ok = self.fresh("read_i64.ok");
        self.assembler.test("rax");
        self.assembler.jcc("s", &trap);
        self.assembler.lea_imm("rcx", "rax", 8);
        self.assembler.cmp_reg_reg("rcx", "rdx");
        self.assembler.jcc("a", &trap);
        self.load_slot(view, "rdx", homes);
        self.assembler.mov_load_indexed("rax", "rdx", "rax", 0, 0);
        self.assembler.jmp(&ok);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&ok);
    }

    /// The packed token readers (ADR-623, four-byte records): each has the
    /// library's one guard - a negative index, or the wrapped `(index + 2) * 4`
    /// past the buffer length, compared signed - and then, for `token_kind` and
    /// `token_a`, the record read inline behind the same checked one-load
    /// `read_i64_le` emits (the slice trap, exit 3). The low three bits are the
    /// kind; a zero kind with a nonzero payload is a side entry eight bytes from
    /// the buffer's end; word/bytes/float payloads rebuild their 64-bit pack.
    /// `token_b` never touches memory: it answers `index + 1`.
    fn emit_token_reader(&mut self, name: &str, parameters: &[crate::syntax::Parameter],
                         homes: &[(i64, &str)]) {
        let tokens = parameters[0].slot;
        let index = parameters[1].slot;
        let bad = self.fresh("token.bad");
        let done = self.fresh("token.done");
        self.load_slot(index, "rax", homes);
        self.assembler.test("rax");
        self.assembler.jcc("s", &bad);
        self.assembler.lea_index("rcx", "rax", 2, 8);
        self.load_slot(tokens + 1, "r10", homes);
        self.assembler.cmp_reg_reg("rcx", "r10");
        self.assembler.jcc("g", &bad);
        if name == "token_b" {
            self.assembler.add_imm("rax", 1);
            self.assembler.jmp(&done);
        } else {
            self.assembler.shift_imm(4, "rax", 2);
            let trap = self.fresh("token.trap");
            let ok = self.fresh("token.ok");
            self.assembler.cmp_imm("rcx", 8);
            self.assembler.jcc("l", &trap);
            self.load_slot(tokens, "r8", homes);
            self.assembler.mov_load_indexed("rax", "r8", "rax", 0, 0);
            self.assembler.jmp(&ok);
            self.assembler.label(&trap);
            self.emit_arena_trap();
            self.assembler.label(&ok);
            if name == "token_kind" {
                let side = self.fresh("tk.side");
                let ret_five = self.fresh("tk.five");
                self.assembler.test_imm("rax", 7);
                self.assembler.jcc("e", &side);
                self.assembler.arith_imm(4, "rax", 7);
                self.assembler.jmp(&done);
                self.assembler.label(&side);
                self.assembler.shift_imm(4, "rax", 32);
                self.assembler.shift_imm(5, "rax", 35);
                self.assembler.test("rax");
                self.assembler.jcc("e", &ret_five);
                self.assembler.mov_reg_reg("rcx", "r10");
                self.assembler.binary(0x29, "rcx", "rax");
                self.assembler.test("rcx");
                self.assembler.jcc("s", &ret_five);
                self.assembler.lea_imm("rdx", "rcx", 8);
                self.assembler.cmp_reg_reg("rdx", "r10");
                self.assembler.jcc("g", &ret_five);
                self.assembler.mov_load_indexed("rax", "r8", "rcx", 0, 0);
                self.assembler.shift_imm(5, "rax", 60);
                self.assembler.jmp(&done);
                self.assembler.label(&ret_five);
                self.assembler.mov_imm32("rax", 5);
            } else {
                let side = self.fresh("ta.side");
                let packed = self.fresh("ta.packed");
                let ret_zero = self.fresh("ta.zero");
                self.assembler.test_imm("rax", 7);
                self.assembler.jcc("e", &side);
                self.assembler.mov_reg_reg("rcx", "rax");
                self.assembler.arith_imm(4, "rcx", 7);
                self.assembler.shift_imm(4, "rax", 32);
                self.assembler.shift_imm(5, "rax", 35);
                self.assembler.cmp_imm("rcx", 2);
                self.assembler.jcc("e", &packed);
                self.assembler.cmp_imm("rcx", 6);
                self.assembler.jcc("ge", &packed);
                self.assembler.jmp(&done);
                self.assembler.label(&packed);
                self.assembler.mov_reg_reg("rdx", "rax");
                self.assembler.shift_imm(5, "rdx", 9);
                self.assembler.shift_imm(4, "rdx", 32);
                self.assembler.shift_imm(4, "rax", 55);
                self.assembler.shift_imm(5, "rax", 55);
                self.assembler.binary(0x01, "rax", "rdx");
                self.assembler.jmp(&done);
                self.assembler.label(&side);
                self.assembler.shift_imm(4, "rax", 32);
                self.assembler.shift_imm(5, "rax", 35);
                self.assembler.test("rax");
                self.assembler.jcc("e", &ret_zero);
                self.assembler.mov_reg_reg("r9", "r10");
                self.assembler.binary(0x29, "r9", "rax");
                self.assembler.test("r9");
                self.assembler.jcc("s", &ret_zero);
                self.assembler.lea_imm("rdx", "r9", 8);
                self.assembler.cmp_reg_reg("rdx", "r10");
                self.assembler.jcc("g", &ret_zero);
                self.assembler.mov_load_indexed("rax", "r8", "r9", 0, 0);
                self.assembler.shift_imm(4, "rax", 4);
                self.assembler.shift_imm(5, "rax", 4);
                self.assembler.jmp(&done);
                self.assembler.label(&ret_zero);
                self.assembler.xor_zero("rax");
            }
        }
        self.assembler.label(&bad);
        if name == "token_kind" {
            self.assembler.mov_imm32("rax", 5);
        } else {
            self.assembler.xor_zero("rax");
        }
        self.assembler.label(&done);
    }

    fn emit_arena_trap(&mut self) {
        // The trap never returns, so aligning rsp here is free and keeps the
        // flush call ABI-correct regardless of what is parked on the stack.
        self.assembler.align_rsp();
        self.assembler.call(crate::runtime::OUT_FLUSH_LABEL);
        if self.target == crate::target::Target::Linux {
            self.assembler.mov_imm32("rdi", 3);
            self.assembler.mov_imm32("rax", 60);
            self.assembler.syscall();
        } else {
            self.assembler.mov_imm32("rcx", 3);
            self.assembler.call_indirect_iat("ExitProcess");
        }
        self.assembler.hlt();
    }

    /// Bump `rcx` bytes: address in rax, length in rdx; traps when exhausted.
    fn emit_arena_bump(&mut self) {
        let ok = self.fresh("arena.ok");
        self.assembler.mov_load_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
        self.assembler.lea_scale("rdx", "rax", "rcx", 0, 0);
        self.assembler.mov_imm32("rsi", crate::runtime::ARENA_SIZE);
        self.assembler.cmp_reg_reg("rdx", "rsi");
        self.assembler.jcc("be", &ok);
        self.emit_arena_trap();
        self.assembler.label(&ok);
        self.assembler.mov_store_rip("rdx", crate::runtime::ARENA_CURSOR_LABEL);
        self.assembler.lea_rip("rdx", crate::runtime::ARENA_LABEL);
        self.assembler.lea_scale("rax", "rdx", "rax", 0, 0);
    }

    fn emit_arena_alloc(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_expression(&arguments[0], homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.emit_arena_bump();
        self.assembler.mov_reg_reg("rdx", "rcx");
    }

    fn emit_arena_reset(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_expression(&arguments[0], homes);
        let ok = self.fresh("arena_reset.ok");
        self.assembler.mov_imm32("rcx", crate::runtime::ARENA_SIZE);
        self.assembler.cmp_reg_reg("rax", "rcx");
        self.assembler.jcc("be", &ok);
        self.emit_arena_trap();
        self.assembler.label(&ok);
        self.assembler.mov_store_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
    }

    fn emit_buf_clear(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.load_slot(slot, "rax", homes);
        self.assembler.xor_zero("rdx");
        self.load_slot(slot + 2, "r8", homes);
    }

    fn emit_map_del(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.load_slot(slot + 3, "r9", homes);
        self.assembler.push("r9");
        self.depth += 8;
        self.assembler.mov_load_rsp_disp(8, "r9");
        self.assembler.xor_zero("rsi");
        let scan = self.fresh("mapdel.scan");
        let hit = self.fresh("mapdel.hit");
        let done = self.fresh("mapdel.done");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "r8");
        self.assembler.jcc("ae", &done);
        self.assembler.mov_load_indexed("rax", "rcx", "rsi", 3, 0);
        self.assembler.cmp_reg_reg("rax", "r9");
        self.assembler.jcc("e", &hit);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&hit);
        self.assembler.sub_imm("r8", 1);
        self.assembler.cmp_reg_reg("rsi", "r8");
        self.assembler.jcc("e", &done);
        self.assembler.mov_load_indexed("rax", "rcx", "r8", 3, 0);
        self.assembler.mov_store_indexed("rcx", "rsi", 3, 0, "rax");
        self.assembler.mov_load_indexed("rax", "rdx", "r8", 3, 0);
        self.assembler.mov_store_indexed("rdx", "rsi", 3, 0, "rax");
        self.assembler.label(&done);
        self.assembler.pop("r9");
        self.depth -= 8;
        self.assembler.add_rsp(8);
        self.depth -= 8;
        self.assembler.mov_reg_reg("rax", "rcx");
    }

    fn emit_slice_into_rax_rdx(&mut self, argument: &Expr, homes: &[(i64, &str)]) {
        match crate::optimize::peel_parens(Some(argument)).unwrap() {
            Expr::Name { slot, .. } => {
                if let Some((base, size)) = self.arrays.iter().find(|(b, _)| b == slot).copied() {
                    self.assembler.lea_rbp("rax", self.array_base_disp(base, size));
                    self.assembler.mov_imm64("rdx", size as i64);
                } else {
                    self.load_slot(*slot, "rax", homes);
                    self.load_slot(*slot + 1, "rdx", homes);
                }
            }
            Expr::StrLiteral { text, bytes, .. } => {
                let label = if *bytes { self.bytes_label(text) } else { self.string_label(text) };
                self.assembler.lea_rip("rax", &label);
                self.assembler.mov_imm64("rdx", text.len() as i64);
            }
            _ => self.emit_expression(argument, homes),
        }
    }

    fn emit_mem_set(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_expression(&arguments[2], homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.mov_load_rsp_disp(8, "rdx");
        let ok = self.fresh("memset.ok");
        self.assembler.cmp_reg_reg("rcx", "rdx");
        self.assembler.jcc("be", &ok);
        self.emit_arena_trap();
        self.assembler.label(&ok);
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_load_rsp_disp(24, "rdi");
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.push("rcx");
        self.depth += 8;
        self.assembler.rep_stosb();
        self.assembler.pop("rax");
        self.depth -= 8;
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.add_rsp(24);
        self.depth -= 24;
    }

    fn emit_mem_copy(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_expression(&arguments[2], homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.mov_load_rsp_disp(16, "rdx");
        let ok1 = self.fresh("memcpy.ok1");
        self.assembler.cmp_reg_reg("rcx", "rdx");
        self.assembler.jcc("be", &ok1);
        self.emit_arena_trap();
        self.assembler.label(&ok1);
        self.assembler.mov_load_rsp("rdx");
        let ok2 = self.fresh("memcpy.ok2");
        self.assembler.cmp_reg_reg("rcx", "rdx");
        self.assembler.jcc("be", &ok2);
        self.emit_arena_trap();
        self.assembler.label(&ok2);
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_load_rsp_disp(32, "rdi");
        self.assembler.mov_load_rsp_disp(16, "rsi");
        self.assembler.push("rcx");
        self.depth += 8;
        self.assembler.rep_movsb();
        self.assembler.pop("rax");
        self.depth -= 8;
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.add_rsp(32);
        self.depth -= 32;
    }

    fn emit_mem_cmp(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_expression(&arguments[2], homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.mov_load_rsp_disp(16, "rdx");
        let ok1 = self.fresh("memcmp.ok1");
        self.assembler.cmp_reg_reg("rcx", "rdx");
        self.assembler.jcc("be", &ok1);
        self.emit_arena_trap();
        self.assembler.label(&ok1);
        self.assembler.mov_load_rsp("rdx");
        let ok2 = self.fresh("memcmp.ok2");
        self.assembler.cmp_reg_reg("rcx", "rdx");
        self.assembler.jcc("be", &ok2);
        self.emit_arena_trap();
        self.assembler.label(&ok2);
        self.assembler.mov_load_rsp_disp(24, "r8");
        self.assembler.mov_load_rsp_disp(8, "r9");
        self.assembler.xor_zero("rsi");
        let scan = self.fresh("memcmp.scan");
        let lt = self.fresh("memcmp.lt");
        let gt = self.fresh("memcmp.gt");
        let eq = self.fresh("memcmp.eq");
        let done = self.fresh("memcmp.done");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "rcx");
        self.assembler.jcc("ae", &eq);
        self.assembler.movzx_load8_sib("rax", "r8", "rsi");
        self.assembler.movzx_load8_sib("rdx", "r9", "rsi");
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("b", &lt);
        self.assembler.jcc("a", &gt);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&lt);
        self.assembler.mov_imm64("rax", -1);
        self.assembler.jmp(&done);
        self.assembler.label(&gt);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&eq);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
        self.assembler.add_rsp(32);
        self.depth -= 32;
    }

    fn emit_parse_i64(&mut self, arguments: &[Expr], homes: &[(i64, &str)], check_only: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        self.assembler.xor_zero("rcx");
        self.assembler.xor_zero("rax");
        let digits = self.fresh("parse.digits");
        let loop_lbl = self.fresh("parse.loop");
        let finish = self.fresh("parse.finish");
        let bad = self.fresh("parse.bad");
        let done = self.fresh("parse.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &bad);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.cmp_imm("rdx", 45); // '-'
        let check_plus = self.fresh("parse.plus");
        self.assembler.jcc("ne", &check_plus);
        self.assembler.mov_imm32("rcx", 1);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&digits);
        self.assembler.label(&check_plus);
        self.assembler.cmp_imm("rdx", 43); // '+'
        self.assembler.jcc("ne", &digits);
        self.assembler.add_imm("rsi", 1);
        self.assembler.label(&digits);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &bad);
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &finish);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.sub_imm("rdx", 48); // '0'
        self.assembler.cmp_imm("rdx", 9);
        self.assembler.jcc("a", &bad);
        if !check_only {
            self.assembler.imul_imm("rax", "rax", 10);
            self.assembler.binary(0x01, "rax", "rdx");
        }
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&finish);
        if check_only {
            self.assembler.mov_imm32("rax", 1);
        } else {
            self.assembler.test("rcx");
            self.assembler.jcc("z", &done);
            self.assembler.unary(3, "rax");
        }
        self.assembler.jmp(&done);
        self.assembler.label(&bad);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    fn emit_eprint_str(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.depth += 8;
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.mov_imm32("rdi", 2);
            self.assembler.mov_imm32("rax", 1);
            self.assembler.syscall();
            self.assembler.pop("rdi");
            self.depth -= 8;
        } else {
            self.assembler.push("rax");
            self.assembler.push("rdx");
            self.depth += 16;
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 48 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_imm32("rcx", -12);
            self.assembler.call_indirect_iat("GetStdHandle");
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.mov_load_rsp_disp(frame + 8, "rdx");
            self.assembler.mov_load_rsp_disp(frame, "r8");
            self.assembler.mov_reg_reg("r9", "rsp");
            self.assembler.add_imm("r9", 40);
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.call_indirect_iat("WriteFile");
            self.assembler.mov_load_rsp_disp(frame, "rax");
            self.assembler.add_rsp(frame + 16);
            self.depth -= 16;
        }
    }

    fn push_extra_homes(&mut self) {
        for home in &self.extra_homes {
            self.assembler.push(home);
            self.depth += 8;
        }
    }

    fn pop_extra_homes(&mut self) {
        for home in self.extra_homes.iter().rev() {
            self.assembler.pop(home);
            self.depth -= 8;
        }
    }

    fn need_import(&mut self, dll: &'static str, name: &'static str) {
        if !self.builtin_imports.contains(&(dll, name)) {
            self.builtin_imports.push((dll, name));
        }
    }

    fn need_kernel32(&mut self, name: &'static str) {
        self.need_import(crate::image::IMPORT_DLL, name);
    }

    fn emit_time_ms(&mut self) {
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.assembler.sub_rsp(16);
            self.depth += 24;
            self.assembler.mov_imm32("rdi", 1); // CLOCK_MONOTONIC
            self.assembler.mov_reg_reg("rsi", "rsp");
            self.assembler.mov_imm32("rax", 228); // SYS_clock_gettime
            self.assembler.syscall();
            self.assembler.mov_load_rsp("rax");
            self.assembler.imul_imm("rax", "rax", 1000);
            self.assembler.push("rax");
            self.assembler.mov_load_rsp_disp(16, "rax");
            self.assembler.xor_zero("rdx");
            self.assembler.mov_imm64("rcx", 1_000_000);
            self.assembler.divide("rcx", false);
            self.assembler.pop("rcx");
            self.assembler.binary(0x01, "rax", "rcx");
            self.assembler.add_rsp(16);
            self.assembler.pop("rdi");
            self.depth -= 24;
        } else {
            self.need_kernel32("GetTickCount64");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.call_indirect_iat("GetTickCount64");
            self.assembler.add_rsp(frame);
        }
    }

    fn emit_sleep_ms(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_expression(&arguments[0], homes);
        let done = self.fresh("sleep.done");
        self.assembler.test("rax");
        self.assembler.jcc("le", &done);
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rax");
            self.assembler.push("rdi");
            self.assembler.sub_rsp(16);
            self.depth += 32;
            self.assembler.xor_zero("rdx");
            self.assembler.mov_imm64("rcx", 1000);
            self.assembler.divide("rcx", false);
            self.assembler.mov_store_rsp_disp(0, "rax");
            self.assembler.imul_imm("rdx", "rdx", 1_000_000);
            self.assembler.mov_store_rsp_disp(8, "rdx");
            self.assembler.mov_reg_reg("rdi", "rsp");
            self.assembler.xor_zero("rsi");
            self.assembler.mov_imm32("rax", 35); // SYS_nanosleep
            self.assembler.syscall();
            self.assembler.add_rsp(16);
            self.assembler.pop("rdi");
            self.assembler.pop("rax");
            self.depth -= 32;
        } else {
            self.need_kernel32("Sleep");
            self.assembler.push("rax");
            self.depth += 8;
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.call_indirect_iat("Sleep");
            self.assembler.add_rsp(frame);
            self.assembler.pop("rax");
            self.depth -= 8;
        }
        self.assembler.label(&done);
    }

    fn emit_fs_exists(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.depth += 8;
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.xor_zero("rsi");
            self.assembler.mov_imm32("rax", 21); // SYS_access
            self.assembler.syscall();
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.test("rax");
            self.assembler.setcc("z");
        } else {
            self.need_kernel32("GetFileAttributesA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.call_indirect_iat("GetFileAttributesA");
            self.assembler.add_rsp(frame);
            self.assembler.mov_imm64("rcx", 0xFFFF_FFFF);
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.setcc("ne");
        }
    }

    fn emit_fs_remove(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.depth += 8;
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.mov_imm32("rax", 87); // SYS_unlink
            self.assembler.syscall();
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.test("rax");
            self.assembler.setcc("z");
        } else {
            self.need_kernel32("DeleteFileA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.call_indirect_iat("DeleteFileA");
            self.assembler.add_rsp(frame);
            self.assembler.test("rax");
            self.assembler.setcc("ne");
        }
    }

    fn emit_fs_write(&mut self, arguments: &[Expr], homes: &[(i64, &str)], append: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        // Stack: [rsp]=data.len, [rsp+8]=data.ptr, [rsp+16]=path.ptr
        if self.target == crate::target::Target::Linux {
            let fail = self.fresh("fswrite.fail");
            let done = self.fresh("fswrite.done");
            self.assembler.push("rdi");
            self.assembler.push("r10");
            self.depth += 16;
            self.assembler.mov_imm64("rdi", -100); // AT_FDCWD
            self.assembler.mov_load_rsp_disp(32, "rsi");
            self.assembler.mov_imm32("rdx", if append { 0x441 } else { 0x241 });
            self.assembler.mov_imm32("r10", 0o644);
            self.assembler.mov_imm32("rax", 257); // SYS_openat
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("s", &fail);
            self.assembler.push("rax"); // fd
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.mov_load_rsp_disp(32, "rsi");
            self.assembler.mov_load_rsp_disp(24, "rdx");
            self.assembler.mov_imm32("rax", 1); // SYS_write
            self.assembler.syscall();
            self.assembler.pop("rdi"); // fd
            self.assembler.push("rax"); // wrote
            self.assembler.mov_imm32("rax", 3); // SYS_close
            self.assembler.syscall();
            self.assembler.pop("rax");
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.mov_imm64("rax", -1);
            self.assembler.label(&done);
            self.assembler.pop("r10");
            self.assembler.pop("rdi");
            self.assembler.add_rsp(24);
            self.depth -= 40;
        } else {
            self.need_kernel32("CreateFileA");
            self.need_kernel32("CloseHandle");
            let fail = self.fresh("fswrite.fail");
            let done = self.fresh("fswrite.done");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 80 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_load_rsp_disp(frame + 16, "rcx");
            self.assembler.mov_imm64("rdx", if append { 4 } else { 0x4000_0000 });
            self.assembler.xor_zero("r8");
            self.assembler.xor_zero("r9");
            self.assembler.mov_imm32("rax", if append { 4 } else { 2 });
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_imm32("rax", 0x80); // FILE_ATTRIBUTE_NORMAL
            self.assembler.mov_store_rsp_disp(40, "rax");
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(48, "rax");
            self.assembler.call_indirect_iat("CreateFileA");
            self.assembler.mov_imm64("rcx", -1);
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.jcc("e", &fail);
            self.assembler.mov_store_rsp_disp(56, "rax");
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.mov_load_rsp_disp(frame + 8, "rdx");
            self.assembler.mov_load_rsp_disp(frame, "r8");
            self.assembler.mov_reg_reg("r9", "rsp");
            self.assembler.add_imm("r9", 64);
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_store_rsp_disp(64, "rax");
            self.assembler.call_indirect_iat("WriteFile");
            self.assembler.mov_store_rsp_disp(72, "rax");
            self.assembler.mov_load_rsp_disp(56, "rcx");
            self.assembler.call_indirect_iat("CloseHandle");
            self.assembler.mov_load_rsp_disp(72, "rax");
            self.assembler.test("rax");
            self.assembler.jcc("z", &fail);
            self.assembler.mov_load_rsp_disp(64, "rax");
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.mov_imm64("rax", -1);
            self.assembler.label(&done);
            self.assembler.add_rsp(frame + 24);
            self.depth -= 24;
        }
    }

    fn emit_fs_read(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.depth += 8;
        if self.target == crate::target::Target::Linux {
            let close_fail = self.fresh("fsread.closefail");
            let fail = self.fresh("fsread.fail");
            let done = self.fresh("fsread.done");
            self.assembler.push("rdi");
            self.assembler.push("r10");
            self.depth += 16;
            self.assembler.mov_imm64("rdi", -100); // AT_FDCWD
            self.assembler.mov_load_rsp_disp(16, "rsi");
            self.assembler.xor_zero("rdx"); // O_RDONLY
            self.assembler.xor_zero("r10");
            self.assembler.mov_imm32("rax", 257); // SYS_openat
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("s", &fail);
            self.assembler.push("rax"); // [rsp+0]=fd
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.xor_zero("rsi");
            self.assembler.mov_imm32("rdx", 2); // SEEK_END
            self.assembler.mov_imm32("rax", 8); // SYS_lseek
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("s", &close_fail);
            self.assembler.push("rax"); // [rsp+0]=size, [rsp+8]=fd
            self.assembler.mov_load_rsp_disp(8, "rdi");
            self.assembler.xor_zero("rsi");
            self.assembler.xor_zero("rdx"); // SEEK_SET
            self.assembler.mov_imm32("rax", 8);
            self.assembler.syscall();
            self.assembler.mov_load_rsp("rcx"); // size
            self.emit_arena_bump(); // rax = buf
            self.assembler.push("rax"); // [rsp+0]=buf, [rsp+8]=size, [rsp+16]=fd
            self.assembler.mov_load_rsp_disp(16, "rdi");
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.mov_load_rsp_disp(8, "rdx");
            self.assembler.xor_zero("rax"); // SYS_read
            self.assembler.syscall();
            self.assembler.mov_store_rsp_disp(8, "rax"); // bytes_read
            self.assembler.mov_load_rsp_disp(16, "rdi");
            self.assembler.mov_imm32("rax", 3); // SYS_close
            self.assembler.syscall();
            self.assembler.pop("rax"); // buf
            self.assembler.pop("rdx"); // bytes_read
            self.assembler.add_rsp(8); // fd
            self.assembler.test("rdx");
            self.assembler.jcc("s", &fail);
            self.assembler.jmp(&done);
            self.assembler.label(&close_fail);
            self.assembler.pop("rdi");
            self.assembler.mov_imm32("rax", 3);
            self.assembler.syscall();
            self.assembler.label(&fail);
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
            self.assembler.label(&done);
            self.assembler.pop("r10");
            self.assembler.pop("rdi");
            self.assembler.add_rsp(8);
            self.depth -= 24;
        } else {
            self.need_kernel32("CreateFileA");
            self.need_kernel32("GetFileSizeEx");
            self.need_kernel32("CloseHandle");
            let close_fail = self.fresh("fsread.closefail");
            let fail = self.fresh("fsread.fail");
            let done = self.fresh("fsread.done");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 96 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_load_rsp_disp(frame, "rcx");
            self.assembler.mov_imm64("rdx", 0x8000_0000); // GENERIC_READ
            self.assembler.mov_imm32("r8", 1); // FILE_SHARE_READ
            self.assembler.xor_zero("r9");
            self.assembler.mov_imm32("rax", 3); // OPEN_EXISTING
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_imm32("rax", 0x80); // FILE_ATTRIBUTE_NORMAL
            self.assembler.mov_store_rsp_disp(40, "rax");
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(48, "rax");
            self.assembler.call_indirect_iat("CreateFileA");
            self.assembler.mov_imm64("rcx", -1);
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.jcc("e", &fail);
            self.assembler.mov_store_rsp_disp(56, "rax");
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.mov_reg_reg("rdx", "rsp");
            self.assembler.add_imm("rdx", 64);
            self.assembler.call_indirect_iat("GetFileSizeEx");
            self.assembler.test("rax");
            self.assembler.jcc("z", &close_fail);
            self.assembler.mov_load_rsp_disp(64, "rcx");
            self.emit_arena_bump();
            self.assembler.mov_store_rsp_disp(72, "rax");
            self.assembler.mov_load_rsp_disp(56, "rcx");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.mov_load_rsp_disp(64, "r8");
            self.assembler.mov_reg_reg("r9", "rsp");
            self.assembler.add_imm("r9", 80);
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_store_rsp_disp(80, "rax");
            self.assembler.call_indirect_iat("ReadFile");
            self.assembler.mov_store_rsp_disp(88, "rax");
            self.assembler.mov_load_rsp_disp(56, "rcx");
            self.assembler.call_indirect_iat("CloseHandle");
            self.assembler.mov_load_rsp_disp(88, "rax");
            self.assembler.test("rax");
            self.assembler.jcc("z", &fail);
            self.assembler.mov_load_rsp_disp(72, "rax");
            self.assembler.mov_load_rsp_disp(80, "rdx");
            self.assembler.jmp(&done);
            self.assembler.label(&close_fail);
            self.assembler.mov_load_rsp_disp(56, "rcx");
            self.assembler.call_indirect_iat("CloseHandle");
            self.assembler.label(&fail);
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
            self.assembler.label(&done);
            self.assembler.add_rsp(frame + 8);
            self.depth -= 8;
        }
    }

    fn emit_fs_mkdir(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.depth += 8;
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.mov_imm32("rsi", 0o755);
            self.assembler.mov_imm32("rax", 83); // SYS_mkdir
            self.assembler.syscall();
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.test("rax");
            self.assembler.setcc("z");
        } else {
            self.need_kernel32("CreateDirectoryA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.xor_zero("rdx");
            self.assembler.call_indirect_iat("CreateDirectoryA");
            self.assembler.add_rsp(frame);
            self.assembler.test("rax");
            self.assembler.setcc("ne");
        }
    }

    fn emit_fs_rmdir(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.depth += 8;
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.mov_imm32("rax", 84); // SYS_rmdir
            self.assembler.syscall();
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.test("rax");
            self.assembler.setcc("z");
        } else {
            self.need_kernel32("RemoveDirectoryA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.call_indirect_iat("RemoveDirectoryA");
            self.assembler.add_rsp(frame);
            self.assembler.test("rax");
            self.assembler.setcc("ne");
        }
    }

    fn emit_fs_rename(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax");
        self.depth += 8;
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.depth += 8;
            self.assembler.mov_load_rsp_disp(16, "rdi");
            self.assembler.mov_load_rsp_disp(8, "rsi");
            self.assembler.mov_imm32("rax", 82); // SYS_rename
            self.assembler.syscall();
            self.assembler.pop("rdi");
            self.assembler.add_rsp(16);
            self.depth -= 24;
            self.assembler.test("rax");
            self.assembler.setcc("z");
        } else {
            self.need_kernel32("MoveFileExA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_load_rsp_disp(frame + 8, "rcx");
            self.assembler.mov_load_rsp_disp(frame, "rdx");
            self.assembler.mov_imm32("r8", 1); // MOVEFILE_REPLACE_EXISTING
            self.assembler.call_indirect_iat("MoveFileExA");
            self.assembler.add_rsp(frame + 16);
            self.depth -= 16;
            self.assembler.test("rax");
            self.assembler.setcc("ne");
        }
    }

    fn emit_rand_u64(&mut self) {
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.assembler.sub_rsp(16);
            self.depth += 24;
            self.assembler.mov_reg_reg("rdi", "rsp");
            self.assembler.mov_imm32("rsi", 8);
            self.assembler.xor_zero("rdx");
            self.assembler.mov_imm32("rax", 318); // SYS_getrandom
            self.assembler.syscall();
            self.assembler.mov_load_rsp("rax");
            self.assembler.add_rsp(16);
            self.assembler.pop("rdi");
            self.depth -= 24;
        } else {
            self.need_import("advapi32.dll", "SystemFunction036");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 48 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rsp");
            self.assembler.add_imm("rcx", 32);
            self.assembler.mov_imm32("rdx", 8);
            self.assembler.call_indirect_iat_for("advapi32.dll", "SystemFunction036");
            self.assembler.mov_load_rsp_disp(32, "rax");
            self.assembler.add_rsp(frame);
        }
    }

    fn emit_env_get(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            // Walk Linux envp at INITIAL_STACK_LABEL + 16 + argc*8.
            let next_env = self.fresh("env.next");
            let cmp_loop = self.fresh("env.cmp");
            let len_loop = self.fresh("env.len");
            let miss = self.fresh("env.miss");
            let done = self.fresh("env.done");
            self.assembler.mov_reg_reg("r8", "rax"); // name.ptr
            self.assembler.mov_reg_reg("r9", "rdx"); // name.len
            self.assembler.lea_rip("rcx", crate::runtime::INITIAL_STACK_LABEL);
            self.assembler.mov_load("rcx", "rcx");
            self.assembler.mov_load("rax", "rcx"); // argc
            self.assembler.lea_scale("rcx", "rcx", "rax", 3, 16); // envp
            self.assembler.label(&next_env);
            self.assembler.mov_load("rdx", "rcx");
            self.assembler.test("rdx");
            self.assembler.jcc("z", &miss);
            self.assembler.xor_zero("rsi");
            self.assembler.label(&cmp_loop);
            self.assembler.cmp_reg_reg("rsi", "r9");
            let check_eq = self.fresh("env.eq");
            self.assembler.jcc("ae", &check_eq);
            self.assembler.movzx_load8_sib("rax", "rdx", "rsi");
            self.assembler.push("rcx");
            self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.pop("rcx");
            let adv = self.fresh("env.adv");
            self.assembler.jcc("ne", &adv);
            self.assembler.add_imm("rsi", 1);
            self.assembler.jmp(&cmp_loop);
            self.assembler.label(&check_eq);
            self.assembler.movzx_load8_sib("rax", "rdx", "rsi");
            self.assembler.cmp_imm("rax", 61); // '='
            self.assembler.jcc("ne", &adv);
            self.assembler.add_imm("rsi", 1);
            self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0); // val_ptr
            self.assembler.xor_zero("rdx"); // val_len
            self.assembler.label(&len_loop);
            self.assembler.movzx_load8_sib("rcx", "rax", "rdx");
            self.assembler.test("rcx");
            self.assembler.jcc("z", &done);
            self.assembler.add_imm("rdx", 1);
            self.assembler.jmp(&len_loop);
            self.assembler.label(&adv);
            self.assembler.add_imm("rcx", 8);
            self.assembler.jmp(&next_env);
            self.assembler.label(&miss);
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
            self.assembler.label(&done);
        } else {
            self.need_kernel32("GetEnvironmentVariableA");
            let miss = self.fresh("env.miss");
            let done = self.fresh("env.done");
            self.assembler.push("rax");
            self.depth += 8;
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 64 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_load_rsp_disp(frame, "rcx");
            self.assembler.xor_zero("rdx");
            self.assembler.xor_zero("r8");
            self.assembler.call_indirect_iat("GetEnvironmentVariableA");
            self.assembler.test("rax");
            self.assembler.jcc("z", &miss);
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_reg_reg("rcx", "rax");
            self.emit_arena_bump();
            self.assembler.mov_store_rsp_disp(40, "rax");
            self.assembler.mov_load_rsp_disp(frame, "rcx");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.mov_load_rsp_disp(32, "r8");
            self.assembler.call_indirect_iat("GetEnvironmentVariableA");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.mov_load_rsp_disp(40, "rax");
            self.assembler.jmp(&done);
            self.assembler.label(&miss);
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
            self.assembler.label(&done);
            self.assembler.add_rsp(frame + 8);
            self.depth -= 8;
        }
    }

    fn emit_slice_eq(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.pop("rcx"); // a.len
        self.assembler.pop("rdx"); // a.ptr
        self.depth -= 16;
        let scan = self.fresh("sliceeq.scan");
        let neq = self.fresh("sliceeq.neq");
        let eq = self.fresh("sliceeq.eq");
        let done = self.fresh("sliceeq.done");
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ne", &neq);
        self.assembler.xor_zero("rsi");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "rcx");
        self.assembler.jcc("ae", &eq);
        self.assembler.movzx_load8_sib("rax", "rdx", "rsi");
        self.assembler.movzx_load8_sib("r9", "r8", "rsi");
        self.assembler.cmp_reg_reg("rax", "r9");
        self.assembler.jcc("ne", &neq);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&eq);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&neq);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    fn emit_fs_cwd(&mut self) {
        if self.target == crate::target::Target::Linux {
            let fail = self.fresh("cwd.fail");
            let done = self.fresh("cwd.done");
            self.assembler.mov_imm32("rcx", 4096);
            self.emit_arena_bump();
            self.assembler.push("rax");
            self.assembler.push("rdi");
            self.depth += 16;
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.mov_imm32("rsi", 4096);
            self.assembler.mov_imm32("rax", 79); // SYS_getcwd
            self.assembler.syscall();
            self.assembler.pop("rdi");
            self.assembler.pop("rcx");
            self.depth -= 16;
            self.assembler.test("rax");
            self.assembler.jcc("le", &fail);
            self.assembler.sub_imm("rax", 1);
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.mov_reg_reg("rax", "rcx");
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
            self.assembler.label(&done);
        } else {
            self.need_kernel32("GetCurrentDirectoryA");
            let fail = self.fresh("cwd.fail");
            let done = self.fresh("cwd.done");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 64 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.xor_zero("rcx");
            self.assembler.xor_zero("rdx");
            self.assembler.call_indirect_iat("GetCurrentDirectoryA");
            self.assembler.test("rax");
            self.assembler.jcc("z", &fail);
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_reg_reg("rcx", "rax");
            self.emit_arena_bump();
            self.assembler.mov_store_rsp_disp(40, "rax");
            self.assembler.mov_load_rsp_disp(32, "rcx");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.call_indirect_iat("GetCurrentDirectoryA");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.mov_load_rsp_disp(40, "rax");
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
            self.assembler.label(&done);
            self.assembler.add_rsp(frame);
        }
    }

    fn emit_fs_chdir(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.depth += 8;
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.mov_imm32("rax", 80); // SYS_chdir
            self.assembler.syscall();
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.test("rax");
            self.assembler.setcc("z");
        } else {
            self.need_kernel32("SetCurrentDirectoryA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.call_indirect_iat("SetCurrentDirectoryA");
            self.assembler.add_rsp(frame);
            self.assembler.test("rax");
            self.assembler.setcc("ne");
        }
    }

    fn emit_env_set(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax");
        self.depth += 8;
        if self.target == crate::target::Target::Linux {
            self.assembler.add_rsp(16);
            self.depth -= 16;
            self.assembler.xor_zero("rax");
        } else {
            self.need_kernel32("SetEnvironmentVariableA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_load_rsp_disp(frame + 8, "rcx");
            self.assembler.mov_load_rsp_disp(frame, "rdx");
            self.assembler.call_indirect_iat("SetEnvironmentVariableA");
            self.assembler.add_rsp(frame + 16);
            self.depth -= 16;
            self.assembler.test("rax");
            self.assembler.setcc("ne");
        }
    }

    fn emit_buf_push_str(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.mov_load_rsp("r9");
        self.assembler.binary(0x01, "r9", "rdx"); // required = len + s.len
        let enough = self.fresh("bufstr.enough");
        self.assembler.cmp_reg_reg("r8", "r9");
        self.assembler.jcc("ae", &enough);
        let pad = if self.depth % 16 != 0 { 8 } else { 0 };
        if pad > 0 {
            self.assembler.sub_rsp(pad);
        }
        self.assembler.call(crate::runtime::BUF_ENSURE_LABEL);
        if pad > 0 {
            self.assembler.add_rsp(pad);
        }
        self.assembler.label(&enough);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.lea_scale("rdi", "rax", "rdx", 0, 0);
        self.assembler.mov_load_rsp_disp(16, "rsi"); // s.ptr
        self.assembler.mov_load_rsp_disp(8, "rcx");  // s.len
        self.assembler.rep_movsb();
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.mov_load_rsp("rcx");
        self.assembler.binary(0x01, "rdx", "rcx");
        self.assembler.add_rsp(16);
        self.depth -= 16;
    }

    fn emit_bytes_trim(&mut self, arguments: &[Expr], homes: &[(i64, &str)], left: bool, right: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let lead = self.fresh("trim.lead");
        let lead_ws = self.fresh("trim.lws");
        let trail = self.fresh("trim.trail");
        let trail_ws = self.fresh("trim.tws");
        let done = self.fresh("trim.done");
        if left {
            self.assembler.label(&lead);
            self.assembler.test("rdx");
            self.assembler.jcc("z", &done);
            self.assembler.movzx_load8("rcx", "rax");
            self.assembler.cmp_imm("rcx", 32);
            self.assembler.jcc("e", &lead_ws);
            self.assembler.cmp_imm("rcx", 9);
            self.assembler.jcc("e", &lead_ws);
            self.assembler.cmp_imm("rcx", 10);
            self.assembler.jcc("e", &lead_ws);
            self.assembler.cmp_imm("rcx", 13);
            self.assembler.jcc("ne", if right { &trail } else { &done });
            self.assembler.label(&lead_ws);
            self.assembler.add_imm("rax", 1);
            self.assembler.sub_imm("rdx", 1);
            self.assembler.jmp(&lead);
        }
        if right {
            self.assembler.label(&trail);
            self.assembler.test("rdx");
            self.assembler.jcc("z", &done);
            self.assembler.lea_imm("rsi", "rdx", -1);
            self.assembler.movzx_load8_sib("rcx", "rax", "rsi");
            self.assembler.cmp_imm("rcx", 32);
            self.assembler.jcc("e", &trail_ws);
            self.assembler.cmp_imm("rcx", 9);
            self.assembler.jcc("e", &trail_ws);
            self.assembler.cmp_imm("rcx", 10);
            self.assembler.jcc("e", &trail_ws);
            self.assembler.cmp_imm("rcx", 13);
            self.assembler.jcc("ne", &done);
            self.assembler.label(&trail_ws);
            self.assembler.sub_imm("rdx", 1);
            self.assembler.jmp(&trail);
        }
        self.assembler.label(&done);
    }

    /// `bytes_hexdump(s) -> []u8`: lowercase hex pairs separated by single
    /// spaces, with a newline after every 16th byte except the last (ADR-712).
    fn emit_bytes_hexdump(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let loop_lbl = self.fresh("hd.loop");
        let fin = self.fresh("hd.fin");
        let newline = self.fresh("hd.nl");
        let sep_done = self.fresh("hd.sep");
        let empty = self.fresh("hd.empty");
        let done = self.fresh("hd.done");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &empty);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.imul_imm("rcx", "rcx", 3);
        self.emit_arena_bump(); // rax = out
        self.assembler.pop("r9"); // s.len
        self.assembler.pop("r8"); // s.ptr
        self.depth -= 16;
        self.assembler.push("rdi");
        self.assembler.push("rax"); // out base
        self.depth += 16;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rsi");
        let table = self.bytes_label("0123456789abcdef");
        self.assembler.label(&loop_lbl);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.lea_rip("rax", &table);
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.shift_imm(5, "rdx", 4);
        self.assembler.movzx_load8_sib("rdx", "rax", "rdx");
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.mov_imm32("rdx", 15);
        self.assembler.binary(0x21, "rcx", "rdx");
        self.assembler.movzx_load8_sib("rcx", "rax", "rcx");
        self.assembler.mov_store8("rdi", 1, "rcx");
        self.assembler.add_imm("rdi", 2);
        self.assembler.add_imm("rsi", 1);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &fin);
        self.assembler.mov_reg_reg("rdx", "rsi");
        self.assembler.mov_imm32("rcx", 15);
        self.assembler.binary(0x21, "rdx", "rcx");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &newline);
        self.assembler.mov_imm32("rcx", 32); // ' '
        self.assembler.jmp(&sep_done);
        self.assembler.label(&newline);
        self.assembler.mov_imm32("rcx", 10); // '\n'
        self.assembler.label(&sep_done);
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&fin);
        self.assembler.mov_load_rsp_disp(0, "rax"); // out base
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.add_rsp(8);
        self.assembler.pop("rdi");
        self.depth -= 16;
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// `bytes_line_count(s) -> i64`: newline count plus one when the slice is
    /// non-empty and does not end with a newline (ADR-712).
    fn emit_bytes_line_count(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let loop_lbl = self.fresh("lc.loop");
        let scan_done = self.fresh("lc.end");
        let no_nl = self.fresh("lc.nonl");
        let done = self.fresh("lc.done");
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        self.assembler.xor_zero("rax");
        self.assembler.test("r9");
        self.assembler.jcc("z", &done);
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &scan_done);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.cmp_imm("rcx", 10);
        self.assembler.jcc("ne", &no_nl);
        self.assembler.add_imm("rax", 1);
        self.assembler.label(&no_nl);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&scan_done);
        self.assembler.lea_imm("rcx", "r9", -1);
        self.assembler.movzx_load8_sib("rcx", "r8", "rcx");
        self.assembler.cmp_imm("rcx", 10);
        self.assembler.jcc("e", &done);
        self.assembler.add_imm("rax", 1);
        self.assembler.label(&done);
    }

    /// `bytes_line(s, index) -> []u8`: zero-allocation slice of the 0-based
    /// line, with one trailing '\r' stripped; empty slice when out of range
    /// or negative (ADR-712).
    fn emit_bytes_line(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rsi", "rax"); // target index
        self.assembler.pop("r9"); // s.len
        self.assembler.pop("r8"); // s.ptr
        self.depth -= 16;
        let empty = self.fresh("ln.empty");
        let empty_pop = self.fresh("ln.ep");
        let loop_lbl = self.fresh("ln.loop");
        let newline = self.fresh("ln.nl");
        let matched = self.fresh("ln.hit");
        let at_end = self.fresh("ln.end");
        let emit = self.fresh("ln.emit");
        let done = self.fresh("ln.done");
        self.assembler.test("rsi");
        self.assembler.jcc("s", &empty);
        self.assembler.test("r9");
        self.assembler.jcc("z", &empty);
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.xor_zero("rdx"); // line_no
        self.assembler.xor_zero("rcx"); // pos
        self.assembler.xor_zero("rax"); // line_start
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ae", &at_end);
        self.assembler.movzx_load8_sib("rdi", "r8", "rcx");
        self.assembler.cmp_imm("rdi", 10);
        self.assembler.jcc("e", &newline);
        self.assembler.add_imm("rcx", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&newline);
        self.assembler.cmp_reg_reg("rdx", "rsi");
        self.assembler.jcc("e", &matched);
        self.assembler.add_imm("rdx", 1);
        self.assembler.add_imm("rcx", 1);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&at_end);
        self.assembler.cmp_reg_reg("rdx", "rsi");
        self.assembler.jcc("ne", &empty_pop);
        self.assembler.label(&matched);
        self.assembler.cmp_reg_reg("rcx", "rax");
        self.assembler.jcc("be", &emit);
        self.assembler.mov_reg_reg("rdi", "rcx");
        self.assembler.sub_imm("rdi", 1);
        self.assembler.movzx_load8_sib("rdi", "r8", "rdi");
        self.assembler.cmp_imm("rdi", 13);
        self.assembler.jcc("ne", &emit);
        self.assembler.sub_imm("rcx", 1);
        self.assembler.label(&emit);
        self.assembler.mov_reg_reg("rdi", "rcx");
        self.assembler.binary(0x29, "rdi", "rax"); // len = end - line_start
        self.assembler.lea_scale("rax", "r8", "rax", 0, 0);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.jmp(&done);
        self.assembler.label(&empty_pop);
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// `bytes_trim_chars(s, chars) -> []u8`: zero-allocation trim of any byte
    /// found in `chars` from both ends; builds a 256-slot (8 bytes each)
    /// membership table in the arena (ADR-712).
    fn emit_bytes_trim_chars(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax"); // chars.ptr
        self.assembler.push("rdx"); // chars.len
        self.depth += 16;
        self.assembler.mov_imm32("rcx", 2048);
        self.emit_arena_bump(); // rax = table
        self.assembler.push("rdi");
        self.depth += 8;
        // Stack: [rsp+0]=saved rdi, [rsp+8]=chars.len, [rsp+16]=chars.ptr,
        //        [rsp+24]=s.len, [rsp+32]=s.ptr
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rax");
        self.assembler.mov_imm32("rcx", 2048);
        self.assembler.rep_stosb();
        self.assembler.sub_imm("rdi", 2048);
        self.assembler.mov_load_rsp_disp(16, "r8"); // chars.ptr
        self.assembler.mov_load_rsp_disp(8, "r9");  // chars.len
        self.assembler.xor_zero("rsi");
        self.assembler.mov_imm32("rdx", 1);
        let fill = self.fresh("tc.fill");
        let fill_done = self.fresh("tc.fd");
        self.assembler.label(&fill);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &fill_done);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.mov_store_indexed("rdi", "rcx", 3, 0, "rdx");
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&fill);
        self.assembler.label(&fill_done);
        self.assembler.mov_load_rsp_disp(32, "r8"); // s.ptr
        self.assembler.mov_load_rsp_disp(24, "r9"); // s.len
        self.assembler.xor_zero("rsi"); // start
        let left = self.fresh("tc.left");
        let left_done = self.fresh("tc.ld");
        let right = self.fresh("tc.right");
        let right_done = self.fresh("tc.rd");
        self.assembler.label(&left);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &left_done);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.mov_load_indexed("rax", "rdi", "rcx", 3, 0);
        self.assembler.test("rax");
        self.assembler.jcc("z", &left_done);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&left);
        self.assembler.label(&left_done);
        self.assembler.mov_reg_reg("rdx", "r9"); // end
        self.assembler.label(&right);
        self.assembler.cmp_reg_reg("rdx", "rsi");
        self.assembler.jcc("be", &right_done);
        self.assembler.sub_imm("rdx", 1);
        self.assembler.movzx_load8_sib("rcx", "r8", "rdx");
        self.assembler.mov_load_indexed("rax", "rdi", "rcx", 3, 0);
        self.assembler.test("rax");
        self.assembler.jcc("nz", &right);
        self.assembler.add_imm("rdx", 1);
        self.assembler.label(&right_done);
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.binary(0x29, "rax", "rsi");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.lea_scale("rax", "r8", "rsi", 0, 0);
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.add_rsp(32);
        self.depth -= 32;
    }

    /// `bytes_index_of_from(s, needle, from) -> i64`: first byte index of
    /// `needle` in `s` at or after `from`; negative `from` clamps to 0, an
    /// empty needle returns the clamped offset, and -1 is returned when
    /// absent (ADR-712).
    fn emit_bytes_index_of_from(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // hay.ptr
        self.assembler.push("rdx"); // hay.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax"); // needle.ptr
        self.assembler.push("rdx"); // needle.len
        self.depth += 16;
        self.emit_expression(&arguments[2], homes);
        self.assembler.mov_reg_reg("rcx", "rax"); // from
        self.assembler.pop("rdx"); // needle.len
        self.assembler.pop("rsi"); // needle.ptr
        self.assembler.pop("r9");  // hay.len
        self.assembler.pop("r8");  // hay.ptr
        self.depth -= 40;
        let early_found = self.fresh("iof.ef");
        let notfound = self.fresh("iof.nf");
        let notfound_pop = self.fresh("iof.nfp");
        let from_ok = self.fresh("iof.fo");
        let outer = self.fresh("iof.outer");
        let inner = self.fresh("iof.inner");
        let mismatch = self.fresh("iof.mis");
        let hit = self.fresh("iof.hit");
        let done = self.fresh("iof.done");
        self.assembler.test("rcx");
        self.assembler.jcc("ns", &from_ok);
        self.assembler.xor_zero("rcx");
        self.assembler.label(&from_ok);
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("a", &notfound);
        self.assembler.test("rdx");
        self.assembler.jcc("z", &early_found);
        self.assembler.cmp_reg_reg("rdx", "r9");
        self.assembler.jcc("a", &notfound);
        self.assembler.binary(0x29, "r9", "rdx"); // max_pos = hay.len - needle.len
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("a", &notfound);
        self.assembler.push("rdi");
        self.assembler.push("r9"); // [rsp+0] = max_pos, [rsp+8] = saved rdi
        self.depth += 16;
        self.assembler.label(&outer);
        self.assembler.xor_zero("rax"); // j
        self.assembler.label(&inner);
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("ae", &hit);
        self.assembler.mov_reg_reg("rdi", "rcx");
        self.assembler.binary(0x01, "rdi", "rax");
        self.assembler.movzx_load8_sib("rdi", "r8", "rdi");
        self.assembler.movzx_load8_sib("r9", "rsi", "rax");
        self.assembler.cmp_reg_reg("rdi", "r9");
        self.assembler.jcc("ne", &mismatch);
        self.assembler.add_imm("rax", 1);
        self.assembler.jmp(&inner);
        self.assembler.label(&mismatch);
        self.assembler.add_imm("rcx", 1);
        self.assembler.mov_load_rsp_disp(0, "r9");
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("be", &outer);
        self.assembler.jmp(&notfound_pop);
        self.assembler.label(&hit);
        self.assembler.add_rsp(8);
        self.assembler.pop("rdi");
        self.depth -= 16;
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.jmp(&done);
        self.assembler.label(&early_found);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.jmp(&done);
        self.assembler.label(&notfound_pop);
        self.assembler.add_rsp(8);
        self.assembler.pop("rdi");
        self.depth -= 16;
        self.assembler.label(&notfound);
        self.assembler.mov_imm64("rax", -1);
        self.assembler.label(&done);
    }

    /// `bytes_chomp(s) -> []u8`: zero-allocation removal of a single trailing
    /// "\n" and, when immediately before it, a "\r" (ADR-713).
    fn emit_bytes_chomp(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let done = self.fresh("chomp.done");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &done);
        self.assembler.lea_imm("rcx", "rdx", -1);
        self.assembler.movzx_load8_sib("rcx", "rax", "rcx");
        self.assembler.cmp_imm("rcx", 10);
        self.assembler.jcc("ne", &done);
        self.assembler.sub_imm("rdx", 1);
        self.assembler.test("rdx");
        self.assembler.jcc("z", &done);
        self.assembler.lea_imm("rcx", "rdx", -1);
        self.assembler.movzx_load8_sib("rcx", "rax", "rcx");
        self.assembler.cmp_imm("rcx", 13);
        self.assembler.jcc("ne", &done);
        self.assembler.sub_imm("rdx", 1);
        self.assembler.label(&done);
    }

    /// `bytes_split_whitespace(s, index) -> []u8`: zero-allocation slice of the
    /// 0-based whitespace-separated token (space, tab, LF, CR); negative or
    /// out-of-range index yields an empty slice (ADR-713).
    fn emit_bytes_split_whitespace(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 16;
        let empty = self.fresh("sw.empty");
        let skip = self.fresh("sw.skip");
        let ws_next = self.fresh("sw.wsn");
        let not_ws = self.fresh("sw.nws");
        let scan = self.fresh("sw.scan");
        let tok_end = self.fresh("sw.tend");
        let found = self.fresh("sw.found");
        let done = self.fresh("sw.done");
        self.assembler.test("rdx");
        self.assembler.jcc("s", &empty);
        self.assembler.xor_zero("rsi");
        self.assembler.label(&skip);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &empty);
        self.assembler.movzx_load8_sib("rax", "r8", "rsi");
        self.assembler.cmp_imm("rax", 32);
        self.assembler.jcc("e", &ws_next);
        self.assembler.cmp_imm("rax", 9);
        self.assembler.jcc("e", &ws_next);
        self.assembler.cmp_imm("rax", 10);
        self.assembler.jcc("e", &ws_next);
        self.assembler.cmp_imm("rax", 13);
        self.assembler.jcc("ne", &not_ws);
        self.assembler.label(&ws_next);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&skip);
        self.assembler.label(&not_ws);
        self.assembler.mov_reg_reg("rcx", "rsi");
        self.assembler.label(&scan);
        self.assembler.add_imm("rsi", 1);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &tok_end);
        self.assembler.movzx_load8_sib("rax", "r8", "rsi");
        self.assembler.cmp_imm("rax", 32);
        self.assembler.jcc("e", &tok_end);
        self.assembler.cmp_imm("rax", 9);
        self.assembler.jcc("e", &tok_end);
        self.assembler.cmp_imm("rax", 10);
        self.assembler.jcc("e", &tok_end);
        self.assembler.cmp_imm("rax", 13);
        self.assembler.jcc("e", &tok_end);
        self.assembler.jmp(&scan);
        self.assembler.label(&tok_end);
        self.assembler.test("rdx");
        self.assembler.jcc("z", &found);
        self.assembler.sub_imm("rdx", 1);
        self.assembler.jmp(&skip);
        self.assembler.label(&found);
        self.assembler.lea_scale("rax", "r8", "rcx", 0, 0);
        self.assembler.mov_reg_reg("rdx", "rsi");
        self.assembler.binary(0x29, "rdx", "rcx");
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// Fold an ASCII uppercase letter in `reg` to lowercase in place, leaving
    /// every other byte value untouched (ADR-714).
    fn emit_ascii_fold(&mut self, reg: &str) {
        let skip = self.fresh("fold.skip");
        self.assembler.cmp_imm(reg, 65); // 'A'
        self.assembler.jcc("b", &skip);
        self.assembler.cmp_imm(reg, 90); // 'Z'
        self.assembler.jcc("a", &skip);
        self.assembler.add_imm(reg, 32);
        self.assembler.label(&skip);
    }

    /// `bytes_count_byte(s, byte) -> i64`: count occurrences of the low byte of
    /// `byte` in `s` (ADR-714).
    fn emit_bytes_count_byte(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.mov_imm32("rdx", 255);
        self.assembler.binary(0x21, "rcx", "rdx"); // target byte
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 16;
        let loop_lbl = self.fresh("cb.loop");
        let next = self.fresh("cb.next");
        let done = self.fresh("cb.done");
        self.assembler.xor_zero("rsi");
        self.assembler.xor_zero("rax");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.cmp_reg_reg("rdx", "rcx");
        self.assembler.jcc("ne", &next);
        self.assembler.add_imm("rax", 1);
        self.assembler.label(&next);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&done);
    }

    /// `bytes_word_count(s) -> i64`: count whitespace-separated tokens where
    /// whitespace is space, tab, LF, or CR — matching `bytes_split_whitespace`
    /// (ADR-714).
    fn emit_bytes_word_count(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        let loop_lbl = self.fresh("wc.loop");
        let ws = self.fresh("wc.ws");
        let next = self.fresh("wc.next");
        let done = self.fresh("wc.done");
        self.assembler.xor_zero("rsi");
        self.assembler.xor_zero("rax"); // count
        self.assembler.xor_zero("rdx"); // in_word
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.cmp_imm("rcx", 32);
        self.assembler.jcc("e", &ws);
        self.assembler.cmp_imm("rcx", 9);
        self.assembler.jcc("e", &ws);
        self.assembler.cmp_imm("rcx", 10);
        self.assembler.jcc("e", &ws);
        self.assembler.cmp_imm("rcx", 13);
        self.assembler.jcc("e", &ws);
        self.assembler.test("rdx");
        self.assembler.jcc("nz", &next);
        self.assembler.add_imm("rax", 1);
        self.assembler.mov_imm32("rdx", 1);
        self.assembler.jmp(&next);
        self.assembler.label(&ws);
        self.assembler.xor_zero("rdx");
        self.assembler.label(&next);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&done);
    }

    fn emit_bytes_find(&mut self, arguments: &[Expr], homes: &[(i64, &str)], contains_only: bool, nocase: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // hay.ptr
        self.assembler.push("rdx"); // hay.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // needle.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // needle.len
        self.assembler.pop("rcx"); // hay.len
        self.assembler.pop("rdx"); // hay.ptr
        self.depth -= 16;
        let empty = self.fresh("bfind.empty");
        let miss = self.fresh("bfind.miss");
        let outer = self.fresh("bfind.outer");
        let check_rest = self.fresh("bfind.rest");
        let inner = self.fresh("bfind.inner");
        let next_reload = self.fresh("bfind.nrel");
        let found = self.fresh("bfind.found");
        let not_found = self.fresh("bfind.nf");
        let done = self.fresh("bfind.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &empty);
        self.assembler.cmp_reg_reg("r9", "rcx");
        self.assembler.jcc("a", &miss);
        self.assembler.binary(0x29, "rcx", "r9"); // max_pos = hay.len - needle.len
        self.assembler.push("rdi");
        self.assembler.push("rcx"); // [rsp+8] = max_pos
        self.assembler.push("r9");  // [rsp+0] = needle.len
        self.depth += 24;
        self.assembler.mov_reg_reg("rax", "rcx"); // rax = max_pos during outer scan
        self.assembler.movzx_load8("r9", "r8");   // r9 = needle[0] during outer scan
        if nocase {
            self.emit_ascii_fold("r9");
        }
        self.assembler.xor_zero("rsi");           // pos = 0
        self.assembler.label(&outer);
        self.assembler.cmp_reg_reg("rsi", "rax");
        self.assembler.jcc("a", &not_found);
        self.assembler.movzx_load8_sib("rcx", "rdx", "rsi");
        if nocase {
            self.emit_ascii_fold("rcx");
        }
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("e", &check_rest);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&check_rest);
        self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0); // hay.ptr + pos
        self.assembler.mov_imm32("rdi", 1);
        self.assembler.label(&inner);
        self.assembler.mov_load_rsp("r9");
        self.assembler.cmp_reg_reg("rdi", "r9");
        self.assembler.jcc("ae", &found);
        self.assembler.movzx_load8_sib("rcx", "rax", "rdi");
        self.assembler.movzx_load8_sib("r9", "r8", "rdi");
        if nocase {
            self.emit_ascii_fold("rcx");
            self.emit_ascii_fold("r9");
        }
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ne", &next_reload);
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&inner);
        self.assembler.label(&next_reload);
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.movzx_load8("r9", "r8");
        if nocase {
            self.emit_ascii_fold("r9");
        }
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&found);
        if contains_only {
            self.assembler.mov_imm32("rax", 1);
        } else {
            self.assembler.mov_reg_reg("rax", "rsi");
        }
        self.assembler.add_rsp(16);
        self.assembler.pop("rdi");
        self.depth -= 24;
        self.assembler.jmp(&done);
        self.assembler.label(&not_found);
        self.assembler.add_rsp(16);
        self.assembler.pop("rdi");
        self.assembler.label(&miss);
        if contains_only {
            self.assembler.xor_zero("rax");
        } else {
            self.assembler.mov_imm64("rax", -1);
        }
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        if contains_only {
            self.assembler.mov_imm32("rax", 1);
        } else {
            self.assembler.xor_zero("rax");
        }
        self.assembler.label(&done);
    }

    fn emit_bytes_rfind(&mut self, arguments: &[Expr], homes: &[(i64, &str)], nocase: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // hay.ptr
        self.assembler.push("rdx"); // hay.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // needle.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // needle.len
        self.assembler.pop("rcx"); // hay.len
        self.assembler.pop("rdx"); // hay.ptr
        self.depth -= 16;
        let empty = self.fresh("brfind.empty");
        let miss = self.fresh("brfind.miss");
        let outer = self.fresh("brfind.outer");
        let check_rest = self.fresh("brfind.rest");
        let inner = self.fresh("brfind.inner");
        let next_reload = self.fresh("brfind.nrel");
        let found = self.fresh("brfind.found");
        let not_found = self.fresh("brfind.nf");
        let done = self.fresh("brfind.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &empty);
        self.assembler.cmp_reg_reg("r9", "rcx");
        self.assembler.jcc("a", &miss);
        self.assembler.binary(0x29, "rcx", "r9"); // pos = hay.len - needle.len
        self.assembler.push("rdi");
        self.assembler.push("r9"); // [rsp+0] = needle.len
        self.depth += 16;
        self.assembler.mov_reg_reg("rsi", "rcx"); // pos starts at max_pos
        self.assembler.movzx_load8("r9", "r8");   // needle[0]
        if nocase {
            self.emit_ascii_fold("r9");
        }
        self.assembler.label(&outer);
        self.assembler.test("rsi");
        self.assembler.jcc("s", &not_found);
        self.assembler.movzx_load8_sib("rcx", "rdx", "rsi");
        if nocase {
            self.emit_ascii_fold("rcx");
        }
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("e", &check_rest);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&check_rest);
        self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0);
        self.assembler.mov_imm32("rdi", 1);
        self.assembler.label(&inner);
        self.assembler.mov_load_rsp("r9");
        self.assembler.cmp_reg_reg("rdi", "r9");
        self.assembler.jcc("ae", &found);
        self.assembler.movzx_load8_sib("rcx", "rax", "rdi");
        self.assembler.movzx_load8_sib("r9", "r8", "rdi");
        if nocase {
            self.emit_ascii_fold("rcx");
            self.emit_ascii_fold("r9");
        }
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ne", &next_reload);
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&inner);
        self.assembler.label(&next_reload);
        self.assembler.movzx_load8("r9", "r8");
        if nocase {
            self.emit_ascii_fold("r9");
        }
        self.assembler.sub_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&found);
        self.assembler.mov_reg_reg("rax", "rsi");
        self.assembler.add_rsp(8);
        self.assembler.pop("rdi");
        self.depth -= 16;
        self.assembler.jmp(&done);
        self.assembler.label(&not_found);
        self.assembler.add_rsp(8);
        self.assembler.pop("rdi");
        self.assembler.label(&miss);
        self.assembler.mov_imm64("rax", -1);
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.mov_reg_reg("rax", "rcx"); // empty needle matches at hay.len
        self.assembler.label(&done);
    }

    fn emit_fs_size(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            let fail = self.fresh("fssize.fail");
            let done = self.fresh("fssize.done");
            self.assembler.push("rdi");
            self.assembler.push("r10");
            self.depth += 16;
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.mov_imm64("rdi", -100);
            self.assembler.xor_zero("rdx");
            self.assembler.xor_zero("r10");
            self.assembler.mov_imm32("rax", 257); // SYS_openat
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("s", &fail);
            self.assembler.push("rax"); // fd
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.xor_zero("rsi");
            self.assembler.mov_imm32("rdx", 2); // SEEK_END
            self.assembler.mov_imm32("rax", 8); // SYS_lseek
            self.assembler.syscall();
            self.assembler.pop("rdi");
            self.assembler.push("rax");
            self.assembler.mov_imm32("rax", 3); // SYS_close
            self.assembler.syscall();
            self.assembler.pop("rax");
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.mov_imm64("rax", -1);
            self.assembler.label(&done);
            self.assembler.pop("r10");
            self.assembler.pop("rdi");
            self.depth -= 16;
        } else {
            self.need_kernel32("CreateFileA");
            self.need_kernel32("GetFileSizeEx");
            self.need_kernel32("CloseHandle");
            let fail = self.fresh("fssize.fail");
            let done = self.fresh("fssize.done");
            self.assembler.push("rax");
            self.depth += 8;
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 80 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_load_rsp_disp(frame, "rcx");
            self.assembler.xor_zero("rdx"); // 0 = metadata query only
            self.assembler.mov_imm32("r8", 3); // FILE_SHARE_READ | FILE_SHARE_WRITE
            self.assembler.xor_zero("r9");
            self.assembler.mov_imm32("rax", 3); // OPEN_EXISTING
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_imm32("rax", 0x80);
            self.assembler.mov_store_rsp_disp(40, "rax");
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(48, "rax");
            self.assembler.call_indirect_iat("CreateFileA");
            self.assembler.mov_imm64("rcx", -1);
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.jcc("e", &fail);
            self.assembler.mov_store_rsp_disp(56, "rax");
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.mov_reg_reg("rdx", "rsp");
            self.assembler.add_imm("rdx", 64);
            self.assembler.call_indirect_iat("GetFileSizeEx");
            self.assembler.mov_store_rsp_disp(72, "rax");
            self.assembler.mov_load_rsp_disp(56, "rcx");
            self.assembler.call_indirect_iat("CloseHandle");
            self.assembler.mov_load_rsp_disp(72, "rax");
            self.assembler.test("rax");
            self.assembler.jcc("z", &fail);
            self.assembler.mov_load_rsp_disp(64, "rax");
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.mov_imm64("rax", -1);
            self.assembler.label(&done);
            self.assembler.add_rsp(frame + 8);
            self.depth -= 8;
        }
    }

    fn emit_proc_run(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            let child = self.fresh("proc.child");
            let fail = self.fresh("proc.fail");
            let done = self.fresh("proc.done");
            let sh_lbl = self.string_label("/bin/sh");
            let c_lbl = self.string_label("-c");
            self.assembler.push("rax"); // cmd.ptr
            self.assembler.push("rdi");
            self.assembler.push("r10");
            self.depth += 24;
            self.assembler.mov_imm32("rax", 57); // SYS_fork
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("z", &child);
            self.assembler.jcc("s", &fail);
            // Parent: wait4(pid, &status, 0, NULL)
            self.assembler.sub_rsp(16);
            self.assembler.mov_reg_reg("rdi", "rax");
            self.assembler.mov_reg_reg("rsi", "rsp");
            self.assembler.xor_zero("rdx");
            self.assembler.xor_zero("r10");
            self.assembler.mov_imm32("rax", 61); // SYS_wait4
            self.assembler.syscall();
            self.assembler.mov_load_rsp("rax");
            self.assembler.add_rsp(16);
            self.assembler.mov_imm32("rcx", 8);
            self.assembler.shift_cl(5); // status >> 8
            self.assembler.mov_imm32("rcx", 0xFF);
            self.assembler.binary(0x21, "rax", "rcx");
            self.assembler.jmp(&done);
            self.assembler.label(&child);
            self.assembler.sub_rsp(32);
            self.assembler.lea_rip("rdi", &sh_lbl);
            self.assembler.mov_store_rsp_disp(0, "rdi");
            self.assembler.lea_rip("rax", &c_lbl);
            self.assembler.mov_store_rsp_disp(8, "rax");
            self.assembler.mov_load_rsp_disp(48, "rax");
            self.assembler.mov_store_rsp_disp(16, "rax");
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(24, "rax");
            self.assembler.mov_reg_reg("rsi", "rsp");
            self.assembler.xor_zero("rdx");
            self.assembler.mov_imm32("rax", 59); // SYS_execve
            self.assembler.syscall();
            self.assembler.mov_imm32("rdi", 127);
            self.assembler.mov_imm32("rax", 60); // SYS_exit
            self.assembler.syscall();
            self.assembler.label(&fail);
            self.assembler.mov_imm64("rax", -1);
            self.assembler.label(&done);
            self.assembler.pop("r10");
            self.assembler.pop("rdi");
            self.assembler.add_rsp(8);
            self.depth -= 24;
        } else {
            self.need_kernel32("CreateProcessA");
            self.need_kernel32("WaitForSingleObject");
            self.need_kernel32("GetExitCodeProcess");
            self.need_kernel32("CloseHandle");
            let fail = self.fresh("proc.fail");
            let done = self.fresh("proc.done");
            self.assembler.push("rax");
            self.depth += 8;
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 224 + pad;
            self.assembler.sub_rsp(frame);
            // Zero STARTUPINFOA (80..184), PROCESS_INFORMATION (184..208), exit_code (208..216).
            self.assembler.push("rdi");
            self.assembler.mov_reg_reg("rdi", "rsp");
            self.assembler.add_imm("rdi", 88); // 80 + 8 for pushed rdi
            self.assembler.xor_zero("rax");
            self.assembler.mov_imm32("rcx", 136);
            self.assembler.rep_stosb();
            self.assembler.pop("rdi");
            self.assembler.mov_imm32("rax", 104); // sizeof(STARTUPINFOA)
            self.assembler.mov_store_rsp_disp(80, "rax");
            self.assembler.xor_zero("rcx");
            self.assembler.mov_load_rsp_disp(frame, "rdx");
            self.assembler.xor_zero("r8");
            self.assembler.xor_zero("r9");
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_store_rsp_disp(40, "rax");
            self.assembler.mov_store_rsp_disp(48, "rax");
            self.assembler.mov_store_rsp_disp(56, "rax");
            self.assembler.mov_reg_reg("rax", "rsp");
            self.assembler.add_imm("rax", 80);
            self.assembler.mov_store_rsp_disp(64, "rax");
            self.assembler.mov_reg_reg("rax", "rsp");
            self.assembler.add_imm("rax", 184);
            self.assembler.mov_store_rsp_disp(72, "rax");
            self.assembler.call_indirect_iat("CreateProcessA");
            self.assembler.test("rax");
            self.assembler.jcc("z", &fail);
            self.assembler.mov_load_rsp_disp(184, "rcx");
            self.assembler.mov_imm64("rdx", 0xFFFF_FFFF); // INFINITE
            self.assembler.call_indirect_iat("WaitForSingleObject");
            self.assembler.mov_load_rsp_disp(184, "rcx");
            self.assembler.mov_reg_reg("rdx", "rsp");
            self.assembler.add_imm("rdx", 208);
            self.assembler.call_indirect_iat("GetExitCodeProcess");
            self.assembler.mov_load_rsp_disp(184, "rcx");
            self.assembler.call_indirect_iat("CloseHandle");
            self.assembler.mov_load_rsp_disp(192, "rcx");
            self.assembler.call_indirect_iat("CloseHandle");
            self.assembler.mov_load_rsp_disp(208, "rax");
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.mov_imm64("rax", -1);
            self.assembler.label(&done);
            self.assembler.add_rsp(frame + 8);
            self.depth -= 8;
        }
    }

    fn emit_buf_push_i64(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.sub_rsp(32);
        self.depth += 32;
        self.assembler.mov_reg_reg("rsi", "rsp");
        self.assembler.add_imm("rsi", 24);
        self.assembler.xor_zero("r9");
        let pos = self.fresh("bi64.pos");
        let digit = self.fresh("bi64.digit");
        let no_sign = self.fresh("bi64.nosign");
        self.assembler.test("rax");
        self.assembler.jcc("ns", &pos);
        self.assembler.mov_imm32("r9", 1);
        self.assembler.unary(3, "rax"); // neg rax (handles i64::MIN via unsigned div)
        self.assembler.label(&pos);
        self.assembler.mov_imm32("rcx", 10);
        self.assembler.label(&digit);
        self.assembler.xor_zero("rdx");
        self.assembler.divide("rcx", false);
        self.assembler.add_imm("rdx", 48); // '0'
        self.assembler.sub_imm("rsi", 1);
        self.assembler.mov_store8("rsi", 0, "rdx");
        self.assembler.test("rax");
        self.assembler.jcc("nz", &digit);
        self.assembler.test("r9");
        self.assembler.jcc("z", &no_sign);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.mov_imm32("rax", 45); // '-'
        self.assembler.mov_store8("rsi", 0, "rax");
        self.assembler.label(&no_sign);
        self.assembler.mov_reg_reg("rcx", "rsp");
        self.assembler.add_imm("rcx", 24);
        self.assembler.binary(0x29, "rcx", "rsi"); // len = (rsp+24) - rsi
        self.assembler.push("rsi"); // [rsp+8] = ptr
        self.assembler.push("rcx"); // [rsp+0] = len
        self.depth += 16;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.mov_load_rsp("r9");
        self.assembler.binary(0x01, "r9", "rdx");
        let enough = self.fresh("bi64.enough");
        self.assembler.cmp_reg_reg("r8", "r9");
        self.assembler.jcc("ae", &enough);
        let pad = if self.depth % 16 != 0 { 8 } else { 0 };
        if pad > 0 {
            self.assembler.sub_rsp(pad);
        }
        self.assembler.call(crate::runtime::BUF_ENSURE_LABEL);
        if pad > 0 {
            self.assembler.add_rsp(pad);
        }
        self.assembler.label(&enough);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.lea_scale("rdi", "rax", "rdx", 0, 0);
        self.assembler.mov_load_rsp_disp(16, "rsi");
        self.assembler.mov_load_rsp_disp(8, "rcx");
        self.assembler.rep_movsb();
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.mov_load_rsp("rcx");
        self.assembler.binary(0x01, "rdx", "rcx");
        self.assembler.add_rsp(48);
        self.depth -= 48;
    }

    fn emit_bytes_affix(&mut self, arguments: &[Expr], homes: &[(i64, &str)], is_suffix: bool, nocase: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // sub.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // sub.len
        self.assembler.pop("rcx"); // s.len
        self.assembler.pop("rdx"); // s.ptr
        self.depth -= 16;
        let scan = self.fresh("affix.scan");
        let no = self.fresh("affix.no");
        let yes = self.fresh("affix.yes");
        let done = self.fresh("affix.done");
        self.assembler.cmp_reg_reg("r9", "rcx");
        self.assembler.jcc("a", &no);
        if is_suffix {
            self.assembler.binary(0x29, "rcx", "r9"); // offset = s.len - sub.len
            self.assembler.lea_scale("rdx", "rdx", "rcx", 0, 0);
        }
        self.assembler.xor_zero("rsi");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &yes);
        self.assembler.movzx_load8_sib("rax", "rdx", "rsi");
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        if nocase {
            self.emit_ascii_fold("rax");
            self.emit_ascii_fold("rcx");
        }
        self.assembler.cmp_reg_reg("rax", "rcx");
        self.assembler.jcc("ne", &no);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&yes);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&no);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    fn emit_epoch_ms(&mut self) {
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.assembler.sub_rsp(16);
            self.depth += 24;
            self.assembler.xor_zero("rdi"); // CLOCK_REALTIME = 0
            self.assembler.mov_reg_reg("rsi", "rsp");
            self.assembler.mov_imm32("rax", 228); // SYS_clock_gettime
            self.assembler.syscall();
            self.assembler.mov_load_rsp("rax");
            self.assembler.imul_imm("rax", "rax", 1000);
            self.assembler.push("rax");
            self.assembler.mov_load_rsp_disp(16, "rax");
            self.assembler.xor_zero("rdx");
            self.assembler.mov_imm64("rcx", 1_000_000);
            self.assembler.divide("rcx", false);
            self.assembler.pop("rcx");
            self.assembler.binary(0x01, "rax", "rcx");
            self.assembler.add_rsp(16);
            self.assembler.pop("rdi");
            self.depth -= 24;
        } else {
            self.need_kernel32("GetSystemTimeAsFileTime");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 48 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rsp");
            self.assembler.add_imm("rcx", 32);
            self.assembler.call_indirect_iat("GetSystemTimeAsFileTime");
            self.assembler.mov_load_rsp_disp(32, "rax");
            self.assembler.mov_imm64("rcx", 116_444_736_000_000_000i64);
            self.assembler.binary(0x29, "rax", "rcx");
            self.assembler.xor_zero("rdx");
            self.assembler.mov_imm64("rcx", 10_000);
            self.assembler.divide("rcx", false);
            self.assembler.add_rsp(frame);
        }
    }

    fn emit_buf_push_hex(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.sub_rsp(32);
        self.depth += 32;
        self.assembler.mov_reg_reg("rsi", "rsp");
        self.assembler.add_imm("rsi", 24);
        let digit = self.fresh("bhex.digit");
        let letter = self.fresh("bhex.letter");
        let store = self.fresh("bhex.store");
        self.assembler.label(&digit);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.mov_imm32("rcx", 15);
        self.assembler.binary(0x21, "rdx", "rcx");
        self.assembler.cmp_imm("rdx", 10);
        self.assembler.jcc("ae", &letter);
        self.assembler.add_imm("rdx", 48); // '0'
        self.assembler.jmp(&store);
        self.assembler.label(&letter);
        self.assembler.add_imm("rdx", 87); // 'a' - 10
        self.assembler.label(&store);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.mov_store8("rsi", 0, "rdx");
        self.assembler.mov_imm32("rcx", 4);
        self.assembler.shift_cl(5); // shr rax, 4
        self.assembler.test("rax");
        self.assembler.jcc("nz", &digit);
        self.assembler.mov_reg_reg("rcx", "rsp");
        self.assembler.add_imm("rcx", 24);
        self.assembler.binary(0x29, "rcx", "rsi");
        self.assembler.push("rsi");
        self.assembler.push("rcx");
        self.depth += 16;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.mov_load_rsp("r9");
        self.assembler.binary(0x01, "r9", "rdx");
        let enough = self.fresh("bhex.enough");
        self.assembler.cmp_reg_reg("r8", "r9");
        self.assembler.jcc("ae", &enough);
        let pad = if self.depth % 16 != 0 { 8 } else { 0 };
        if pad > 0 {
            self.assembler.sub_rsp(pad);
        }
        self.assembler.call(crate::runtime::BUF_ENSURE_LABEL);
        if pad > 0 {
            self.assembler.add_rsp(pad);
        }
        self.assembler.label(&enough);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.lea_scale("rdi", "rax", "rdx", 0, 0);
        self.assembler.mov_load_rsp_disp(16, "rsi");
        self.assembler.mov_load_rsp_disp(8, "rcx");
        self.assembler.rep_movsb();
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.mov_load_rsp("rcx");
        self.assembler.binary(0x01, "rdx", "rcx");
        self.assembler.add_rsp(48);
        self.depth -= 48;
    }

    fn emit_bytes_case(&mut self, arguments: &[Expr], homes: &[(i64, &str)], to_upper: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // src
        self.assembler.push("rdx"); // len
        self.depth += 16;
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("rdx"); // len
        self.assembler.pop("r8");  // src
        self.depth -= 16;
        let scan = self.fresh("bcase.scan");
        let keep = self.fresh("bcase.keep");
        let done = self.fresh("bcase.done");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "rdx");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("r9", "r8", "rsi");
        let (lo, hi, delta) = if to_upper { (97, 122, -32) } else { (65, 90, 32) };
        self.assembler.cmp_imm("r9", lo);
        self.assembler.jcc("b", &keep);
        self.assembler.cmp_imm("r9", hi);
        self.assembler.jcc("a", &keep);
        self.assembler.add_imm("r9", delta);
        self.assembler.label(&keep);
        self.assembler.lea_scale("rcx", "rax", "rsi", 0, 0);
        self.assembler.mov_store8("rcx", 0, "r9");
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&done);
    }

    /// `bytes_swap_case(s) -> []u8`: arena copy with ASCII uppercase and
    /// lowercase letters swapped; every other byte is copied unchanged (ADR-715).
    fn emit_bytes_swap_case(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // src
        self.assembler.push("rdx"); // len
        self.depth += 16;
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("rdx"); // len
        self.assembler.pop("r8");  // src
        self.depth -= 16;
        let scan = self.fresh("bswap.scan");
        let low = self.fresh("bswap.low");
        let store = self.fresh("bswap.store");
        let done = self.fresh("bswap.done");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "rdx");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("r9", "r8", "rsi");
        self.assembler.cmp_imm("r9", 65); // 'A'
        self.assembler.jcc("b", &low);
        self.assembler.cmp_imm("r9", 90); // 'Z'
        self.assembler.jcc("a", &low);
        self.assembler.add_imm("r9", 32);
        self.assembler.jmp(&store);
        self.assembler.label(&low);
        self.assembler.cmp_imm("r9", 97); // 'a'
        self.assembler.jcc("b", &store);
        self.assembler.cmp_imm("r9", 122); // 'z'
        self.assembler.jcc("a", &store);
        self.assembler.add_imm("r9", -32);
        self.assembler.label(&store);
        self.assembler.lea_scale("rcx", "rax", "rsi", 0, 0);
        self.assembler.mov_store8("rcx", 0, "r9");
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&done);
    }

    fn emit_bytes_chr(&mut self, arguments: &[Expr], homes: &[(i64, &str)], reverse: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // ptr
        self.assembler.push("rdx"); // len
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_imm32("r9", 0xFF);
        self.assembler.binary(0x21, "rax", "r9");
        self.assembler.mov_reg_reg("r9", "rax");
        self.assembler.pop("rcx"); // len
        self.assembler.pop("rdx"); // ptr
        self.depth -= 16;
        let scan = self.fresh("bchr.scan");
        let hit = self.fresh("bchr.hit");
        let miss = self.fresh("bchr.miss");
        let done = self.fresh("bchr.done");
        if reverse {
            self.assembler.mov_reg_reg("rsi", "rcx");
            self.assembler.label(&scan);
            self.assembler.test("rsi");
            self.assembler.jcc("z", &miss);
            self.assembler.sub_imm("rsi", 1);
            self.assembler.movzx_load8_sib("rax", "rdx", "rsi");
            self.assembler.cmp_reg_reg("rax", "r9");
            self.assembler.jcc("e", &hit);
            self.assembler.jmp(&scan);
        } else {
            self.assembler.xor_zero("rsi");
            self.assembler.label(&scan);
            self.assembler.cmp_reg_reg("rsi", "rcx");
            self.assembler.jcc("ae", &miss);
            self.assembler.movzx_load8_sib("rax", "rdx", "rsi");
            self.assembler.cmp_reg_reg("rax", "r9");
            self.assembler.jcc("e", &hit);
            self.assembler.add_imm("rsi", 1);
            self.assembler.jmp(&scan);
        }
        self.assembler.label(&hit);
        self.assembler.mov_reg_reg("rax", "rsi");
        self.assembler.jmp(&done);
        self.assembler.label(&miss);
        self.assembler.mov_imm64("rax", -1);
        self.assembler.label(&done);
    }

    fn emit_hash_fnv64(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.mov_imm64("rax", -3_750_763_034_362_895_579i64); // 0xcbf29ce484222325
        self.assembler.mov_imm64("rcx", 0x100_0000_01b3i64);
        self.assembler.xor_zero("rsi");
        let scan = self.fresh("fnv.scan");
        let done = self.fresh("fnv.done");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.binary(0x31, "rax", "rdx"); // xor rax, rdx
        self.assembler.imul("rax", "rcx");
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&done);
    }

    fn emit_map_at(&mut self, arguments: &[Expr], homes: &[(i64, &str)], values: bool) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rsi", "rax");
        self.load_slot(if values { slot + 1 } else { slot }, "rcx", homes);
        self.load_slot(slot + 2, "rdx", homes);
        let ok = self.fresh("mapat.ok");
        self.assembler.cmp_reg_reg("rsi", "rdx");
        self.assembler.jcc("b", &ok);
        self.emit_arena_trap();
        self.assembler.label(&ok);
        self.assembler.mov_load_indexed("rax", "rcx", "rsi", 3, 0);
    }

    fn emit_bytes_sub(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax"); // start
        self.depth += 8;
        self.emit_expression(&arguments[2], homes);
        self.assembler.mov_reg_reg("rdx", "rax"); // len
        self.assembler.pop("rcx"); // start
        self.assembler.pop("r8");  // s.len
        self.assembler.pop("rax"); // s.ptr
        self.depth -= 24;
        let ok1 = self.fresh("bsub.ok1");
        let ok2 = self.fresh("bsub.ok2");
        self.assembler.cmp_reg_reg("rcx", "r8");
        self.assembler.jcc("be", &ok1);
        self.emit_arena_trap();
        self.assembler.label(&ok1);
        self.assembler.mov_reg_reg("r9", "r8");
        self.assembler.binary(0x29, "r9", "rcx"); // remaining = s.len - start
        self.assembler.cmp_reg_reg("rdx", "r9");
        self.assembler.jcc("be", &ok2);
        self.emit_arena_trap();
        self.assembler.label(&ok2);
        self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
    }

    fn emit_bytes_concat(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // [rsp+24] a.ptr
        self.assembler.push("rdx"); // [rsp+16] a.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax"); // [rsp+8]  b.ptr
        self.assembler.push("rdx"); // [rsp+0]  b.len
        self.depth += 16;
        self.assembler.mov_load_rsp_disp(16, "rcx");
        self.assembler.binary(0x01, "rcx", "rdx"); // total = a.len + b.len
        self.emit_arena_bump(); // rax = dst
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.mov_load_rsp_disp(32, "rsi"); // a.ptr
        self.assembler.mov_load_rsp_disp(24, "rcx"); // a.len
        self.assembler.rep_movsb();
        self.assembler.mov_load_rsp_disp(16, "rsi"); // b.ptr
        self.assembler.mov_load_rsp_disp(8, "rcx");  // b.len
        self.assembler.rep_movsb();
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.mov_load_rsp_disp(16, "rdx");
        self.assembler.mov_load_rsp("rcx");
        self.assembler.binary(0x01, "rdx", "rcx");
        self.assembler.add_rsp(32);
        self.depth -= 32;
    }

    fn emit_print_bytes(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rdx");
        self.depth += 8;
        self.call_site(crate::runtime::OUT_APPEND_LABEL);
        self.assembler.pop("rax");
        self.depth -= 8;
    }

    fn emit_fs_is_dir(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let no = self.fresh("isdir.no");
        let done = self.fresh("isdir.done");
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.assembler.push("r10");
            self.assembler.sub_rsp(160);
            self.depth += 176;
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.mov_imm64("rdi", -100); // AT_FDCWD
            self.assembler.mov_reg_reg("rdx", "rsp");
            self.assembler.xor_zero("r10");
            self.assembler.mov_imm32("rax", 262); // SYS_newfstatat
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("nz", &no);
            self.assembler.mov_reg_reg("rcx", "rsp");
            self.assembler.mov_load32("rax", "rcx", 24); // st_mode
            self.assembler.mov_imm32("rcx", 0o170000);
            self.assembler.binary(0x21, "rax", "rcx");
            self.assembler.cmp_imm("rax", 0o040000);
            self.assembler.setcc("e");
            self.assembler.jmp(&done);
            self.assembler.label(&no);
            self.assembler.xor_zero("rax");
            self.assembler.label(&done);
            self.assembler.add_rsp(160);
            self.assembler.pop("r10");
            self.assembler.pop("rdi");
            self.depth -= 176;
        } else {
            self.need_kernel32("GetFileAttributesA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.call_indirect_iat("GetFileAttributesA");
            self.assembler.add_rsp(frame);
            self.assembler.mov_imm64("rcx", 0xFFFF_FFFF);
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.jcc("e", &no);
            self.assembler.test_imm("rax", 0x10); // FILE_ATTRIBUTE_DIRECTORY
            self.assembler.setcc("nz");
            self.assembler.jmp(&done);
            self.assembler.label(&no);
            self.assembler.xor_zero("rax");
            self.assembler.label(&done);
        }
    }

    fn emit_proc_pid(&mut self) {
        if self.target == crate::target::Target::Linux {
            self.assembler.mov_imm32("rax", 39); // SYS_getpid
            self.assembler.syscall();
        } else {
            self.need_kernel32("GetCurrentProcessId");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.call_indirect_iat("GetCurrentProcessId");
            self.assembler.add_rsp(frame);
        }
    }

    fn emit_parse_hex(&mut self, arguments: &[Expr], homes: &[(i64, &str)], check_only: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        self.assembler.xor_zero("rax");
        let skip_prefix = self.fresh("phex.prefix");
        let digits = self.fresh("phex.digits");
        let loop_lbl = self.fresh("phex.loop");
        let hex_letter = self.fresh("phex.letter");
        let digit = self.fresh("phex.digit");
        let finish = self.fresh("phex.finish");
        let bad = self.fresh("phex.bad");
        let done = self.fresh("phex.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &bad);
        self.assembler.cmp_imm("r9", 2);
        self.assembler.jcc("b", &digits);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.cmp_imm("rdx", 48); // '0'
        self.assembler.jcc("ne", &digits);
        self.assembler.mov_imm32("rcx", 1);
        self.assembler.movzx_load8_sib("rdx", "r8", "rcx");
        self.assembler.cmp_imm("rdx", 120); // 'x'
        self.assembler.jcc("e", &skip_prefix);
        self.assembler.cmp_imm("rdx", 88); // 'X'
        self.assembler.jcc("ne", &digits);
        self.assembler.label(&skip_prefix);
        self.assembler.mov_imm32("rsi", 2);
        self.assembler.label(&digits);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &bad);
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &finish);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.sub_imm("rcx", 48); // '0'
        self.assembler.cmp_imm("rcx", 9);
        self.assembler.jcc("be", &digit);
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.sub_imm("rcx", 97); // 'a'
        self.assembler.cmp_imm("rcx", 5);
        self.assembler.jcc("be", &hex_letter);
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.sub_imm("rcx", 65); // 'A'
        self.assembler.cmp_imm("rcx", 5);
        self.assembler.jcc("a", &bad);
        self.assembler.label(&hex_letter);
        self.assembler.add_imm("rcx", 10);
        self.assembler.label(&digit);
        if !check_only {
            self.assembler.shift_imm(4, "rax", 4); // shl rax, 4
            self.assembler.binary(0x09, "rax", "rcx"); // or rax, rcx
        }
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&finish);
        if check_only {
            self.assembler.mov_imm32("rax", 1);
        }
        self.assembler.jmp(&done);
        self.assembler.label(&bad);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    fn emit_bytes_count(&mut self, arguments: &[Expr], homes: &[(i64, &str)], nocase: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // hay.ptr
        self.assembler.push("rdx"); // hay.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // needle.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // needle.len
        self.assembler.pop("rcx"); // hay.len
        self.assembler.pop("rdx"); // hay.ptr
        self.depth -= 16;
        let zero = self.fresh("bcnt.zero");
        let outer = self.fresh("bcnt.outer");
        let check_rest = self.fresh("bcnt.rest");
        let inner = self.fresh("bcnt.inner");
        let next_reload = self.fresh("bcnt.nrel");
        let matched = self.fresh("bcnt.match");
        let finish = self.fresh("bcnt.finish");
        let done = self.fresh("bcnt.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &zero);
        self.assembler.cmp_reg_reg("r9", "rcx");
        self.assembler.jcc("a", &zero);
        self.assembler.binary(0x29, "rcx", "r9"); // max_pos = hay.len - needle.len
        self.assembler.push("rdi");
        self.assembler.push("rcx"); // [rsp+16] = max_pos
        self.assembler.push("r9");  // [rsp+8]  = needle.len
        self.assembler.xor_zero("rax");
        self.assembler.push("rax"); // [rsp+0]  = count
        self.depth += 32;
        self.assembler.mov_reg_reg("rax", "rcx"); // rax = max_pos during outer scan
        self.assembler.movzx_load8("r9", "r8");   // r9 = needle[0] during outer scan
        if nocase {
            self.emit_ascii_fold("r9");
        }
        self.assembler.xor_zero("rsi");           // pos = 0
        self.assembler.label(&outer);
        self.assembler.cmp_reg_reg("rsi", "rax");
        self.assembler.jcc("a", &finish);
        self.assembler.movzx_load8_sib("rcx", "rdx", "rsi");
        if nocase {
            self.emit_ascii_fold("rcx");
        }
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("e", &check_rest);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&check_rest);
        self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0);
        self.assembler.mov_imm32("rdi", 1);
        self.assembler.label(&inner);
        self.assembler.mov_load_rsp_disp(8, "r9");
        self.assembler.cmp_reg_reg("rdi", "r9");
        self.assembler.jcc("ae", &matched);
        self.assembler.movzx_load8_sib("rcx", "rax", "rdi");
        self.assembler.movzx_load8_sib("r9", "r8", "rdi");
        if nocase {
            self.emit_ascii_fold("rcx");
            self.emit_ascii_fold("r9");
        }
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ne", &next_reload);
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&inner);
        self.assembler.label(&next_reload);
        self.assembler.mov_load_rsp_disp(16, "rax");
        self.assembler.movzx_load8("r9", "r8");
        if nocase {
            self.emit_ascii_fold("r9");
        }
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&matched);
        self.assembler.mov_load_rsp("rax");
        self.assembler.add_imm("rax", 1);
        self.assembler.mov_store_rsp("rax");
        self.assembler.mov_load_rsp_disp(8, "r9");
        self.assembler.binary(0x01, "rsi", "r9");
        self.assembler.mov_load_rsp_disp(16, "rax");
        self.assembler.movzx_load8("r9", "r8");
        if nocase {
            self.emit_ascii_fold("r9");
        }
        self.assembler.jmp(&outer);
        self.assembler.label(&finish);
        self.assembler.pop("rax");
        self.assembler.add_rsp(16);
        self.assembler.pop("rdi");
        self.depth -= 32;
        self.assembler.jmp(&done);
        self.assembler.label(&zero);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    fn emit_bytes_replace(&mut self, arguments: &[Expr], homes: &[(i64, &str)], nocase: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // [rsp+72] s.ptr
        self.assembler.push("rdx"); // [rsp+64] s.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax"); // [rsp+56] from.ptr
        self.assembler.push("rdx"); // [rsp+48] from.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[2], homes);
        self.assembler.push("rax"); // [rsp+40] to.ptr
        self.assembler.push("rdx"); // [rsp+32] to.len
        self.assembler.push("rdi"); // [rsp+24] saved rdi
        self.assembler.sub_rsp(24); // [rsp+16] pos/max_pos, [rsp+8] dst, [rsp+0] count/new_len
        self.depth += 48;
        let passthrough = self.fresh("brep.pass");
        let p1_outer = self.fresh("brep.p1o");
        let p1_inner = self.fresh("brep.p1i");
        let p1_next = self.fresh("brep.p1n");
        let p1_match = self.fresh("brep.p1m");
        let p1_done = self.fresh("brep.p1d");
        let p2_outer = self.fresh("brep.p2o");
        let p2_cmp = self.fresh("brep.p2c");
        let p2_mismatch = self.fresh("brep.p2x");
        let p2_match = self.fresh("brep.p2m");
        let p2_copy1 = self.fresh("brep.p2b");
        let p2_done = self.fresh("brep.p2d");
        let done = self.fresh("brep.done");
        self.assembler.mov_load_rsp_disp(48, "r9"); // from.len
        self.assembler.test("r9");
        self.assembler.jcc("z", &passthrough);
        self.assembler.mov_load_rsp_disp(64, "rcx"); // s.len
        self.assembler.cmp_reg_reg("r9", "rcx");
        self.assembler.jcc("a", &passthrough);
        // Pass 1: count non-overlapping occurrences
        self.assembler.xor_zero("rax");
        self.assembler.mov_store_rsp("rax"); // count = 0
        self.assembler.mov_load_rsp_disp(72, "rdx"); // s.ptr
        self.assembler.mov_load_rsp_disp(56, "r8");  // from.ptr
        self.assembler.binary(0x29, "rcx", "r9");    // max_pos = s.len - from.len
        self.assembler.mov_store_rsp_disp(16, "rcx");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&p1_outer);
        self.assembler.mov_load_rsp_disp(16, "rcx");
        self.assembler.cmp_reg_reg("rsi", "rcx");
        self.assembler.jcc("a", &p1_done);
        self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0);
        self.assembler.xor_zero("rdi");
        self.assembler.label(&p1_inner);
        self.assembler.mov_load_rsp_disp(48, "r9");
        self.assembler.cmp_reg_reg("rdi", "r9");
        self.assembler.jcc("ae", &p1_match);
        self.assembler.movzx_load8_sib("rcx", "rax", "rdi");
        self.assembler.movzx_load8_sib("r9", "r8", "rdi");
        if nocase {
            self.emit_ascii_fold("rcx");
            self.emit_ascii_fold("r9");
        }
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ne", &p1_next);
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&p1_inner);
        self.assembler.label(&p1_next);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&p1_outer);
        self.assembler.label(&p1_match);
        self.assembler.mov_load_rsp("rax");
        self.assembler.add_imm("rax", 1);
        self.assembler.mov_store_rsp("rax");
        self.assembler.mov_load_rsp_disp(48, "r9");
        self.assembler.binary(0x01, "rsi", "r9");
        self.assembler.jmp(&p1_outer);
        self.assembler.label(&p1_done);
        self.assembler.mov_load_rsp("rax"); // count
        self.assembler.test("rax");
        self.assembler.jcc("z", &passthrough);
        // new_len = s.len + count * (to.len - from.len)
        self.assembler.mov_load_rsp_disp(32, "rcx"); // to.len
        self.assembler.mov_load_rsp_disp(48, "r9");  // from.len
        self.assembler.binary(0x29, "rcx", "r9");    // to.len - from.len
        self.assembler.imul("rax", "rcx");
        self.assembler.mov_load_rsp_disp(64, "rcx"); // s.len
        self.assembler.binary(0x01, "rcx", "rax");   // new_len
        self.assembler.mov_store_rsp("rcx");         // [rsp+0] = new_len
        self.emit_arena_bump();                      // rax = dst
        self.assembler.mov_store_rsp_disp(8, "rax"); // [rsp+8] = dst
        // Pass 2: build replaced slice into rdi
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rsi"); // pos = 0
        self.assembler.label(&p2_outer);
        self.assembler.mov_load_rsp_disp(64, "rcx"); // s.len
        self.assembler.cmp_reg_reg("rsi", "rcx");
        self.assembler.jcc("ae", &p2_done);
        self.assembler.mov_load_rsp_disp(48, "r9");  // from.len
        self.assembler.lea_scale("rax", "rsi", "r9", 0, 0);
        self.assembler.cmp_reg_reg("rax", "rcx");
        self.assembler.jcc("a", &p2_copy1);
        self.assembler.mov_store_rsp_disp(16, "rsi"); // save pos
        self.assembler.mov_load_rsp_disp(72, "rdx");  // s.ptr
        self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0);
        self.assembler.mov_load_rsp_disp(56, "r8");   // from.ptr
        self.assembler.xor_zero("rcx");
        self.assembler.label(&p2_cmp);
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ae", &p2_match);
        self.assembler.movzx_load8_sib("rdx", "rax", "rcx");
        self.assembler.movzx_load8_sib("rsi", "r8", "rcx");
        if nocase {
            self.emit_ascii_fold("rdx");
            self.emit_ascii_fold("rsi");
        }
        self.assembler.cmp_reg_reg("rdx", "rsi");
        self.assembler.jcc("ne", &p2_mismatch);
        self.assembler.add_imm("rcx", 1);
        self.assembler.jmp(&p2_cmp);
        self.assembler.label(&p2_mismatch);
        self.assembler.mov_load_rsp_disp(16, "rsi");
        self.assembler.jmp(&p2_copy1);
        self.assembler.label(&p2_match);
        self.assembler.mov_load_rsp_disp(40, "rsi"); // to.ptr
        self.assembler.mov_load_rsp_disp(32, "rcx"); // to.len
        self.assembler.rep_movsb();
        self.assembler.mov_load_rsp_disp(16, "rsi"); // restore pos
        self.assembler.mov_load_rsp_disp(48, "r9");  // from.len
        self.assembler.binary(0x01, "rsi", "r9");
        self.assembler.jmp(&p2_outer);
        self.assembler.label(&p2_copy1);
        self.assembler.mov_load_rsp_disp(72, "rdx");
        self.assembler.movzx_load8_sib("rax", "rdx", "rsi");
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.add_imm("rdi", 1);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&p2_outer);
        self.assembler.label(&p2_done);
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.mov_load_rsp("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&passthrough);
        self.assembler.mov_load_rsp_disp(72, "rax");
        self.assembler.mov_load_rsp_disp(64, "rdx");
        self.assembler.label(&done);
        self.assembler.mov_load_rsp_disp(24, "rdi");
        self.assembler.add_rsp(80);
        self.depth -= 80;
    }

    fn emit_bytes_repeat(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_expression(&arguments[1], homes); // count
        let empty = self.fresh("brep.empty");
        let loop_lbl = self.fresh("brep.loop");
        let copy_done = self.fresh("brep.cdone");
        let done = self.fresh("brep.done");
        self.assembler.test("rax");
        self.assembler.jcc("le", &empty);
        self.assembler.mov_load_rsp("rdx"); // s.len
        self.assembler.test("rdx");
        self.assembler.jcc("z", &empty);
        self.assembler.push("rax"); // count
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.imul("rcx", "rdx"); // total = count * s.len
        self.assembler.push("rcx"); // total
        self.depth += 16;
        self.emit_arena_bump(); // rax = dst
        self.assembler.push("rdi");
        self.depth += 8;
        // Stack: [rsp+0]=rdi, [rsp+8]=total, [rsp+16]=count, [rsp+24]=s.len, [rsp+32]=s.ptr
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.mov_load_rsp_disp(16, "r8"); // rem = count
        self.assembler.label(&loop_lbl);
        self.assembler.test("r8");
        self.assembler.jcc("z", &copy_done);
        self.assembler.mov_load_rsp_disp(32, "rsi");
        self.assembler.mov_load_rsp_disp(24, "rcx");
        self.assembler.rep_movsb();
        self.assembler.sub_imm("r8", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&copy_done);
        self.assembler.pop("rdi");
        self.assembler.pop("rdx"); // total
        self.assembler.add_rsp(24);
        self.depth -= 40;
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.add_rsp(16);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    fn emit_bytes_reverse(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let loop_lbl = self.fresh("brev.loop");
        let done = self.fresh("brev.done");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &done);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("rdx"); // s.len
        self.assembler.pop("r8");  // s.ptr
        self.depth -= 16;
        self.assembler.mov_reg_reg("r9", "rax"); // write_ptr
        self.assembler.mov_reg_reg("rcx", "rdx"); // rem
        self.assembler.label(&loop_lbl);
        self.assembler.test("rcx");
        self.assembler.jcc("z", &done);
        self.assembler.sub_imm("rcx", 1);
        self.assembler.movzx_load8_sib("rsi", "r8", "rcx");
        self.assembler.mov_store8("r9", 0, "rsi");
        self.assembler.add_imm("r9", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&done);
    }

    fn emit_bytes_cmp(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // a.ptr
        self.assembler.push("rdx"); // a.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // b.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // b.len
        self.assembler.pop("rdx"); // a.len
        self.assembler.pop("rax"); // a.ptr
        self.depth -= 16;
        let have_min = self.fresh("bcmp.min");
        let loop_lbl = self.fresh("bcmp.loop");
        let cmp_lens = self.fresh("bcmp.lens");
        let less = self.fresh("bcmp.lt");
        let greater = self.fresh("bcmp.gt");
        let done = self.fresh("bcmp.done");
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("be", &have_min);
        self.assembler.mov_reg_reg("rcx", "r9");
        self.assembler.label(&have_min);
        self.assembler.push("rdi");
        self.assembler.push("rcx"); // [rsp+0] = min_len
        self.depth += 16;
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.mov_load_rsp("rcx");
        self.assembler.cmp_reg_reg("rsi", "rcx");
        self.assembler.jcc("ae", &cmp_lens);
        self.assembler.movzx_load8_sib("rcx", "rax", "rsi");
        self.assembler.movzx_load8_sib("rdi", "r8", "rsi");
        self.assembler.cmp_reg_reg("rcx", "rdi");
        self.assembler.jcc("b", &less);
        self.assembler.jcc("a", &greater);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&cmp_lens);
        self.assembler.cmp_reg_reg("rdx", "r9");
        self.assembler.jcc("b", &less);
        self.assembler.jcc("a", &greater);
        self.assembler.xor_zero("rax");
        self.assembler.jmp(&done);
        self.assembler.label(&less);
        self.assembler.mov_imm64("rax", -1);
        self.assembler.jmp(&done);
        self.assembler.label(&greater);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.label(&done);
        self.assembler.add_rsp(8);
        self.assembler.pop("rdi");
        self.depth -= 16;
    }

    fn emit_fs_is_file(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let no = self.fresh("isfile.no");
        let done = self.fresh("isfile.done");
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.assembler.push("r10");
            self.assembler.sub_rsp(160);
            self.depth += 176;
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.mov_imm64("rdi", -100); // AT_FDCWD
            self.assembler.mov_reg_reg("rdx", "rsp");
            self.assembler.xor_zero("r10");
            self.assembler.mov_imm32("rax", 262); // SYS_newfstatat
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("nz", &no);
            self.assembler.mov_reg_reg("rcx", "rsp");
            self.assembler.mov_load32("rax", "rcx", 24); // st_mode
            self.assembler.mov_imm32("rcx", 0o170000);
            self.assembler.binary(0x21, "rax", "rcx");
            self.assembler.cmp_imm("rax", 0o100000); // S_IFREG
            self.assembler.setcc("e");
            self.assembler.jmp(&done);
            self.assembler.label(&no);
            self.assembler.xor_zero("rax");
            self.assembler.label(&done);
            self.assembler.add_rsp(160);
            self.assembler.pop("r10");
            self.assembler.pop("rdi");
            self.depth -= 176;
        } else {
            self.need_kernel32("GetFileAttributesA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.call_indirect_iat("GetFileAttributesA");
            self.assembler.add_rsp(frame);
            self.assembler.mov_imm64("rcx", 0xFFFF_FFFF);
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.jcc("e", &no);
            self.assembler.test_imm("rax", 0x10); // not FILE_ATTRIBUTE_DIRECTORY
            self.assembler.setcc("z");
            self.assembler.jmp(&done);
            self.assembler.label(&no);
            self.assembler.xor_zero("rax");
            self.assembler.label(&done);
        }
    }

    fn emit_fs_copy(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // src.ptr
        self.depth += 8;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax"); // dst.ptr
        self.depth += 8;
        if self.target == crate::target::Target::Linux {
            let loop_lbl = self.fresh("fscpy.loop");
            let ok = self.fresh("fscpy.ok");
            let close_both_fail = self.fresh("fscpy.cbfail");
            let close_src_fail = self.fresh("fscpy.csfail");
            let fail = self.fresh("fscpy.fail");
            let done = self.fresh("fscpy.done");
            self.assembler.push("rdi");
            self.assembler.push("r10");
            self.assembler.sub_rsp(4112); // [0..4096]=buf, [4096]=src_fd, [4104]=dst_fd
            self.depth += 4128;
            // dst.ptr at [rsp+4128], src.ptr at [rsp+4136]
            self.assembler.mov_imm64("rdi", -100);
            self.assembler.mov_load_rsp_disp(4136, "rsi");
            self.assembler.xor_zero("rdx"); // O_RDONLY
            self.assembler.xor_zero("r10");
            self.assembler.mov_imm32("rax", 257); // SYS_openat
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("s", &fail);
            self.assembler.mov_store_rsp_disp(4096, "rax");
            self.assembler.mov_imm64("rdi", -100);
            self.assembler.mov_load_rsp_disp(4128, "rsi");
            self.assembler.mov_imm32("rdx", 0x241); // O_WRONLY|O_CREAT|O_TRUNC
            self.assembler.mov_imm32("r10", 0o644);
            self.assembler.mov_imm32("rax", 257);
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("s", &close_src_fail);
            self.assembler.mov_store_rsp_disp(4104, "rax");
            self.assembler.label(&loop_lbl);
            self.assembler.mov_load_rsp_disp(4096, "rdi");
            self.assembler.mov_reg_reg("rsi", "rsp");
            self.assembler.mov_imm32("rdx", 4096);
            self.assembler.xor_zero("rax"); // SYS_read
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("z", &ok);
            self.assembler.jcc("s", &close_both_fail);
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.mov_load_rsp_disp(4104, "rdi");
            self.assembler.mov_reg_reg("rsi", "rsp");
            self.assembler.mov_imm32("rax", 1); // SYS_write
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("s", &close_both_fail);
            self.assembler.jmp(&loop_lbl);
            self.assembler.label(&ok);
            self.assembler.mov_load_rsp_disp(4104, "rdi");
            self.assembler.mov_imm32("rax", 3);
            self.assembler.syscall();
            self.assembler.mov_load_rsp_disp(4096, "rdi");
            self.assembler.mov_imm32("rax", 3);
            self.assembler.syscall();
            self.assembler.mov_imm32("rax", 1);
            self.assembler.jmp(&done);
            self.assembler.label(&close_both_fail);
            self.assembler.mov_load_rsp_disp(4104, "rdi");
            self.assembler.mov_imm32("rax", 3);
            self.assembler.syscall();
            self.assembler.label(&close_src_fail);
            self.assembler.mov_load_rsp_disp(4096, "rdi");
            self.assembler.mov_imm32("rax", 3);
            self.assembler.syscall();
            self.assembler.label(&fail);
            self.assembler.xor_zero("rax");
            self.assembler.label(&done);
            self.assembler.add_rsp(4112);
            self.assembler.pop("r10");
            self.assembler.pop("rdi");
            self.assembler.add_rsp(16);
            self.depth -= 4144;
        } else {
            self.need_kernel32("CopyFileA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_load_rsp_disp(frame + 8, "rcx"); // src
            self.assembler.mov_load_rsp_disp(frame, "rdx");     // dst
            self.assembler.xor_zero("r8");                      // bFailIfExists = FALSE
            self.assembler.call_indirect_iat("CopyFileA");
            self.assembler.add_rsp(frame + 16);
            self.depth -= 16;
            self.assembler.test("rax");
            self.assembler.setcc("nz");
        }
    }

    fn emit_stdin_read_all(&mut self) {
        let loop_lbl = self.fresh("stdin.loop");
        let done = self.fresh("stdin.done");
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.assembler.sub_rsp(16); // [rsp+0]=start, [rsp+8]=total
            self.depth += 24;
            self.assembler.mov_load_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.mov_store_rsp("rax");
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(8, "rax");
            self.assembler.label(&loop_lbl);
            self.assembler.mov_load_rsp("rax");
            self.assembler.mov_load_rsp_disp(8, "rcx");
            self.assembler.binary(0x01, "rax", "rcx"); // cur = start + total
            self.assembler.mov_imm32("rdx", crate::runtime::ARENA_SIZE);
            self.assembler.binary(0x29, "rdx", "rax"); // avail = ARENA_SIZE - cur
            self.assembler.test("rdx");
            self.assembler.jcc("le", &done);
            self.assembler.lea_rip("rsi", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rsi", "rsi", "rax", 0, 0);
            self.assembler.xor_zero("rdi"); // STDIN_FILENO
            self.assembler.xor_zero("rax"); // SYS_read
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("le", &done);
            self.assembler.mov_load_rsp_disp(8, "rcx");
            self.assembler.binary(0x01, "rcx", "rax");
            self.assembler.mov_store_rsp_disp(8, "rcx");
            self.assembler.jmp(&loop_lbl);
            self.assembler.label(&done);
            self.assembler.mov_load_rsp("rcx");        // start
            self.assembler.mov_load_rsp_disp(8, "rdx"); // total
            self.assembler.lea_scale("rax", "rcx", "rdx", 0, 0);
            self.assembler.mov_store_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.lea_rip("rax", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
            self.assembler.add_rsp(16);
            self.assembler.pop("rdi");
            self.depth -= 24;
        } else {
            self.need_kernel32("GetStdHandle");
            self.need_kernel32("ReadFile");
            let have_chunk = self.fresh("stdin.chunk");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 80 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_imm64("rcx", -10); // STD_INPUT_HANDLE
            self.assembler.call_indirect_iat("GetStdHandle");
            self.assembler.mov_store_rsp_disp(48, "rax"); // hStdin
            self.assembler.mov_load_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.mov_store_rsp_disp(56, "rax"); // start
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(64, "rax"); // total
            self.assembler.label(&loop_lbl);
            self.assembler.mov_load_rsp_disp(56, "rax");
            self.assembler.mov_load_rsp_disp(64, "rcx");
            self.assembler.binary(0x01, "rax", "rcx"); // cur = start + total
            self.assembler.mov_imm32("r8", crate::runtime::ARENA_SIZE);
            self.assembler.binary(0x29, "r8", "rax"); // avail = ARENA_SIZE - cur
            self.assembler.test("r8");
            self.assembler.jcc("le", &done);
            self.assembler.cmp_imm("r8", 65536);
            self.assembler.jcc("be", &have_chunk);
            self.assembler.mov_imm32("r8", 65536);
            self.assembler.label(&have_chunk);
            self.assembler.lea_rip("rdx", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rdx", "rdx", "rax", 0, 0);
            self.assembler.mov_load_rsp_disp(48, "rcx"); // hStdin
            self.assembler.mov_reg_reg("r9", "rsp");
            self.assembler.add_imm("r9", 40); // &bytes_read
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(32, "rax"); // lpOverlapped = NULL
            self.assembler.mov_store_rsp_disp(40, "rax"); // zero bytes_read
            self.assembler.call_indirect_iat("ReadFile");
            self.assembler.test("rax");
            self.assembler.jcc("z", &done);
            self.assembler.mov_load_rsp_disp(40, "rax");
            self.assembler.test("rax");
            self.assembler.jcc("z", &done);
            self.assembler.mov_load_rsp_disp(64, "rcx");
            self.assembler.binary(0x01, "rcx", "rax");
            self.assembler.mov_store_rsp_disp(64, "rcx");
            self.assembler.jmp(&loop_lbl);
            self.assembler.label(&done);
            self.assembler.mov_load_rsp_disp(56, "rcx"); // start
            self.assembler.mov_load_rsp_disp(64, "rdx"); // total
            self.assembler.lea_scale("rax", "rcx", "rdx", 0, 0);
            self.assembler.mov_store_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.lea_rip("rax", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
            self.assembler.add_rsp(frame);
        }
    }

    fn emit_stdin_read_line(&mut self) {
        let loop_lbl = self.fresh("rdln.loop");
        let check_cr = self.fresh("rdln.cr");
        let done = self.fresh("rdln.done");
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.assembler.sub_rsp(16); // [rsp+0]=start, [rsp+8]=total
            self.depth += 24;
            self.assembler.mov_load_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.mov_store_rsp("rax");
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(8, "rax");
            self.assembler.label(&loop_lbl);
            self.assembler.mov_load_rsp("rax");
            self.assembler.mov_load_rsp_disp(8, "rcx");
            self.assembler.binary(0x01, "rax", "rcx"); // cur = start + total
            self.assembler.mov_imm32("rdx", crate::runtime::ARENA_SIZE - 1);
            self.assembler.cmp_reg_reg("rax", "rdx");
            self.assembler.jcc("ae", &done);
            self.assembler.lea_rip("rsi", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rsi", "rsi", "rax", 0, 0);
            self.assembler.xor_zero("rdi");
            self.assembler.mov_imm32("rdx", 1);
            self.assembler.xor_zero("rax"); // SYS_read
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("le", &done);
            self.assembler.mov_load_rsp("rax");
            self.assembler.mov_load_rsp_disp(8, "rcx");
            self.assembler.binary(0x01, "rax", "rcx");
            self.assembler.lea_rip("rsi", crate::runtime::ARENA_LABEL);
            self.assembler.movzx_load8_sib("rdx", "rsi", "rax");
            self.assembler.cmp_imm("rdx", 10); // '\n'
            self.assembler.jcc("e", &check_cr);
            self.assembler.add_imm("rcx", 1);
            self.assembler.mov_store_rsp_disp(8, "rcx");
            self.assembler.jmp(&loop_lbl);
            self.assembler.label(&check_cr);
            self.assembler.mov_load_rsp_disp(8, "rcx");
            self.assembler.test("rcx");
            self.assembler.jcc("z", &done);
            self.assembler.mov_load_rsp("rax");
            self.assembler.binary(0x01, "rax", "rcx");
            self.assembler.sub_imm("rax", 1);
            self.assembler.lea_rip("rsi", crate::runtime::ARENA_LABEL);
            self.assembler.movzx_load8_sib("rdx", "rsi", "rax");
            self.assembler.cmp_imm("rdx", 13); // '\r'
            self.assembler.jcc("ne", &done);
            self.assembler.sub_imm("rcx", 1);
            self.assembler.mov_store_rsp_disp(8, "rcx");
            self.assembler.label(&done);
            self.assembler.mov_load_rsp("rcx");
            self.assembler.mov_load_rsp_disp(8, "rdx");
            self.assembler.lea_scale("rax", "rcx", "rdx", 0, 0);
            self.assembler.lea_rip("rsi", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rsi", "rsi", "rax", 0, 0);
            self.assembler.xor_zero("rdi");
            self.assembler.mov_store8("rsi", 0, "rdi");
            self.assembler.add_imm("rax", 1);
            self.assembler.mov_store_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.lea_rip("rax", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
            self.assembler.add_rsp(16);
            self.assembler.pop("rdi");
            self.depth -= 24;
        } else {
            self.need_kernel32("GetStdHandle");
            self.need_kernel32("ReadFile");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 80 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_imm64("rcx", -10); // STD_INPUT_HANDLE
            self.assembler.call_indirect_iat("GetStdHandle");
            self.assembler.mov_store_rsp_disp(48, "rax"); // hStdin
            self.assembler.mov_load_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.mov_store_rsp_disp(56, "rax"); // start
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(64, "rax"); // total
            self.assembler.label(&loop_lbl);
            self.assembler.mov_load_rsp_disp(56, "rax");
            self.assembler.mov_load_rsp_disp(64, "rcx");
            self.assembler.binary(0x01, "rax", "rcx"); // cur = start + total
            self.assembler.mov_imm32("r8", crate::runtime::ARENA_SIZE - 1);
            self.assembler.cmp_reg_reg("rax", "r8");
            self.assembler.jcc("ae", &done);
            self.assembler.lea_rip("rdx", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rdx", "rdx", "rax", 0, 0);
            self.assembler.mov_load_rsp_disp(48, "rcx");
            self.assembler.mov_imm32("r8", 1);
            self.assembler.mov_reg_reg("r9", "rsp");
            self.assembler.add_imm("r9", 40);
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_store_rsp_disp(40, "rax");
            self.assembler.call_indirect_iat("ReadFile");
            self.assembler.test("rax");
            self.assembler.jcc("z", &done);
            self.assembler.mov_load_rsp_disp(40, "rax");
            self.assembler.test("rax");
            self.assembler.jcc("z", &done);
            self.assembler.mov_load_rsp_disp(56, "rax");
            self.assembler.mov_load_rsp_disp(64, "rcx");
            self.assembler.binary(0x01, "rax", "rcx");
            self.assembler.lea_rip("rsi", crate::runtime::ARENA_LABEL);
            self.assembler.movzx_load8_sib("rdx", "rsi", "rax");
            self.assembler.cmp_imm("rdx", 10); // '\n'
            self.assembler.jcc("e", &check_cr);
            self.assembler.add_imm("rcx", 1);
            self.assembler.mov_store_rsp_disp(64, "rcx");
            self.assembler.jmp(&loop_lbl);
            self.assembler.label(&check_cr);
            self.assembler.mov_load_rsp_disp(64, "rcx");
            self.assembler.test("rcx");
            self.assembler.jcc("z", &done);
            self.assembler.mov_load_rsp_disp(56, "rax");
            self.assembler.binary(0x01, "rax", "rcx");
            self.assembler.sub_imm("rax", 1);
            self.assembler.lea_rip("rsi", crate::runtime::ARENA_LABEL);
            self.assembler.movzx_load8_sib("rdx", "rsi", "rax");
            self.assembler.cmp_imm("rdx", 13); // '\r'
            self.assembler.jcc("ne", &done);
            self.assembler.sub_imm("rcx", 1);
            self.assembler.mov_store_rsp_disp(64, "rcx");
            self.assembler.label(&done);
            self.assembler.mov_load_rsp_disp(56, "rcx"); // start
            self.assembler.mov_load_rsp_disp(64, "rdx"); // total
            self.assembler.lea_scale("rax", "rcx", "rdx", 0, 0);
            self.assembler.lea_rip("rsi", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rsi", "rsi", "rax", 0, 0);
            self.assembler.xor_zero("r8");
            self.assembler.mov_store8("rsi", 0, "r8");
            self.assembler.add_imm("rax", 1);
            self.assembler.mov_store_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.lea_rip("rax", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
            self.assembler.add_rsp(frame);
        }
    }

    fn emit_fs_temp_dir(&mut self) {
        if self.target == crate::target::Target::Linux {
            self.assembler.mov_imm32("rcx", 5);
            self.emit_arena_bump();
            self.assembler.mov_imm32("rcx", 0x706D742F); // "/tmp"
            self.assembler.mov_store32("rax", 0, "rcx");
            self.assembler.xor_zero("rcx");
            self.assembler.mov_store8("rax", 4, "rcx");
            self.assembler.mov_imm32("rdx", 4);
        } else {
            self.need_kernel32("GetTempPathA");
            let ok = self.fresh("tmpdir.ok");
            let fail = self.fresh("tmpdir.fail");
            let done = self.fresh("tmpdir.done");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 48 + pad;
            self.assembler.mov_load_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.add_imm("rdx", 512);
            self.assembler.mov_imm32("rcx", crate::runtime::ARENA_SIZE);
            self.assembler.cmp_reg_reg("rdx", "rcx");
            self.assembler.jcc("be", &ok);
            self.emit_arena_trap();
            self.assembler.label(&ok);
            self.assembler.sub_rsp(frame);
            self.assembler.mov_store_rsp_disp(32, "rax"); // start cursor
            self.assembler.lea_rip("rdx", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rdx", "rdx", "rax", 0, 0);
            self.assembler.mov_imm32("rcx", 512);
            self.assembler.call_indirect_iat("GetTempPathA");
            self.assembler.test("rax");
            self.assembler.jcc("z", &fail);
            self.assembler.mov_reg_reg("rdx", "rax"); // len
            self.assembler.mov_load_rsp_disp(32, "rcx"); // start
            self.assembler.lea_scale("rax", "rcx", "rdx", 0, 1); // start + len + 1 (keep NUL)
            self.assembler.mov_store_rip("rax", crate::runtime::ARENA_CURSOR_LABEL);
            self.assembler.lea_rip("rax", crate::runtime::ARENA_LABEL);
            self.assembler.lea_scale("rax", "rax", "rcx", 0, 0);
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
            self.assembler.label(&done);
            self.assembler.add_rsp(frame);
        }
    }

    fn emit_env_unset(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        if self.target == crate::target::Target::Linux {
            self.assembler.xor_zero("rax");
        } else {
            self.need_kernel32("SetEnvironmentVariableA");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 32 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.xor_zero("rdx"); // NULL removes variable
            self.assembler.call_indirect_iat("SetEnvironmentVariableA");
            self.assembler.add_rsp(frame);
            self.assembler.test("rax");
            self.assembler.setcc("nz");
        }
    }

    fn emit_bytes_eq_ignore_case(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // a.ptr
        self.assembler.push("rdx"); // a.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // b.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // b.len
        self.assembler.pop("rdx"); // a.len
        self.assembler.pop("rax"); // a.ptr
        self.depth -= 16;
        let loop_lbl = self.fresh("beqi.loop");
        let ca_ok = self.fresh("beqi.ca");
        let cb_ok = self.fresh("beqi.cb");
        let yes = self.fresh("beqi.yes");
        let no_pop = self.fresh("beqi.nop");
        let no = self.fresh("beqi.no");
        let done = self.fresh("beqi.done");
        self.assembler.cmp_reg_reg("rdx", "r9");
        self.assembler.jcc("ne", &no);
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "rdx");
        self.assembler.jcc("ae", &yes);
        self.assembler.movzx_load8_sib("rcx", "rax", "rsi");
        self.assembler.mov_reg_reg("rdi", "rcx");
        self.assembler.sub_imm("rdi", 65); // 'A'
        self.assembler.cmp_imm("rdi", 25);
        self.assembler.jcc("a", &ca_ok);
        self.assembler.add_imm("rcx", 32);
        self.assembler.label(&ca_ok);
        self.assembler.movzx_load8_sib("rdi", "r8", "rsi");
        self.assembler.mov_reg_reg("r9", "rdi");
        self.assembler.sub_imm("r9", 65);
        self.assembler.cmp_imm("r9", 25);
        self.assembler.jcc("a", &cb_ok);
        self.assembler.add_imm("rdi", 32);
        self.assembler.label(&cb_ok);
        self.assembler.cmp_reg_reg("rcx", "rdi");
        self.assembler.jcc("ne", &no_pop);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&yes);
        self.assembler.pop("rdi");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&no_pop);
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.label(&no);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    fn emit_parse_f64(&mut self, arguments: &[Expr], homes: &[(i64, &str)], check_only: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        self.assembler.xor_zero("rdi"); // bit 0 = neg, bit 1 = has_digit
        if !check_only {
            self.assembler.pxor("xmm0", "xmm0"); // acc = 0.0
            self.assembler.mov_imm32("rax", 1);
            self.assembler.cvtsi2sd("xmm1", "rax"); // scale = 1.0
            self.assembler.mov_imm32("rax", 10);
            self.assembler.cvtsi2sd("xmm2", "rax"); // ten = 10.0
        }
        let check_plus = self.fresh("pf64.plus");
        let int_loop = self.fresh("pf64.int");
        let frac_loop = self.fresh("pf64.frac");
        let finish = self.fresh("pf64.fin");
        let bad = self.fresh("pf64.bad");
        let done = self.fresh("pf64.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &bad);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.cmp_imm("rdx", 45); // '-'
        self.assembler.jcc("ne", &check_plus);
        self.assembler.add_imm("rdi", 1);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&int_loop);
        self.assembler.label(&check_plus);
        self.assembler.cmp_imm("rdx", 43); // '+'
        self.assembler.jcc("ne", &int_loop);
        self.assembler.add_imm("rsi", 1);
        self.assembler.label(&int_loop);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &finish);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.cmp_imm("rdx", 46); // '.'
        let not_dot = self.fresh("pf64.ndot");
        self.assembler.jcc("ne", &not_dot);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&frac_loop);
        self.assembler.label(&not_dot);
        self.assembler.sub_imm("rdx", 48);
        self.assembler.cmp_imm("rdx", 9);
        self.assembler.jcc("a", &bad);
        self.assembler.mov_imm32("rcx", 2);
        self.assembler.binary(0x09, "rdi", "rcx");
        if !check_only {
            self.assembler.arithsd(0x59, "xmm0", "xmm2"); // acc *= 10.0
            self.assembler.cvtsi2sd("xmm3", "rdx");
            self.assembler.arithsd(0x58, "xmm0", "xmm3"); // acc += d
        }
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&int_loop);
        self.assembler.label(&frac_loop);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &finish);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.sub_imm("rdx", 48);
        self.assembler.cmp_imm("rdx", 9);
        self.assembler.jcc("a", &bad);
        self.assembler.mov_imm32("rcx", 2);
        self.assembler.binary(0x09, "rdi", "rcx");
        if !check_only {
            self.assembler.arithsd(0x59, "xmm0", "xmm2");
            self.assembler.cvtsi2sd("xmm3", "rdx");
            self.assembler.arithsd(0x58, "xmm0", "xmm3");
            self.assembler.arithsd(0x59, "xmm1", "xmm2"); // scale *= 10.0
        }
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&frac_loop);
        self.assembler.label(&finish);
        self.assembler.test_imm("rdi", 2);
        self.assembler.jcc("z", &bad);
        if check_only {
            self.assembler.mov_imm32("rax", 1);
        } else {
            self.assembler.arithsd(0x5E, "xmm0", "xmm1"); // acc /= scale
            self.assembler.test_imm("rdi", 1);
            self.assembler.jcc("z", &done);
            self.assembler.mov_imm64("rcx", i64::MIN);
            self.assembler.movq_from_reg("xmm1", "rcx");
            self.assembler.pxor("xmm0", "xmm1");
        }
        self.assembler.jmp(&done);
        self.assembler.label(&bad);
        if check_only {
            self.assembler.xor_zero("rax");
        } else {
            self.assembler.pxor("xmm0", "xmm0");
        }
        self.assembler.label(&done);
        self.assembler.pop("rdi");
        self.depth -= 8;
    }

    fn emit_rand_range(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_expression(&arguments[0], homes);
        self.assembler.push("rax"); // lo
        self.depth += 8;
        self.emit_expression(&arguments[1], homes); // hi
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.pop("r8"); // lo
        self.depth -= 8;
        let ret_lo = self.fresh("rrange.lo");
        let done = self.fresh("rrange.done");
        self.assembler.cmp_reg_reg("rcx", "r8");
        self.assembler.jcc("le", &ret_lo);
        self.assembler.binary(0x29, "rcx", "r8"); // span = hi - lo
        self.assembler.push("r8");  // [rsp+8] = lo
        self.assembler.push("rcx"); // [rsp+0] = span
        self.depth += 16;
        self.emit_rand_u64(); // rax = random u64
        self.assembler.xor_zero("rdx");
        self.assembler.pop("rcx"); // span
        self.assembler.divide("rcx", false); // rdx = rand % span
        self.assembler.pop("r8");  // lo
        self.depth -= 16;
        self.assembler.lea_scale("rax", "r8", "rdx", 0, 0);
        self.assembler.jmp(&done);
        self.assembler.label(&ret_lo);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.label(&done);
    }

    fn emit_fs_mtime(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let fail = self.fresh("mtime.fail");
        let done = self.fresh("mtime.done");
        if self.target == crate::target::Target::Linux {
            self.assembler.push("rdi");
            self.assembler.push("r10");
            self.assembler.sub_rsp(160);
            self.depth += 176;
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.mov_imm64("rdi", -100); // AT_FDCWD
            self.assembler.mov_reg_reg("rdx", "rsp");
            self.assembler.xor_zero("r10");
            self.assembler.mov_imm32("rax", 262); // SYS_newfstatat
            self.assembler.syscall();
            self.assembler.test("rax");
            self.assembler.jcc("nz", &fail);
            self.assembler.mov_load_rsp_disp(88, "rax"); // st_mtime (seconds)
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.mov_imm64("rax", -1);
            self.assembler.label(&done);
            self.assembler.add_rsp(160);
            self.assembler.pop("r10");
            self.assembler.pop("rdi");
            self.depth -= 176;
        } else {
            self.need_kernel32("CreateFileA");
            self.need_kernel32("GetFileTime");
            self.need_kernel32("CloseHandle");
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            let frame = 80 + pad;
            self.assembler.sub_rsp(frame);
            self.assembler.mov_reg_reg("rcx", "rax"); // lpFileName
            self.assembler.xor_zero("rdx");           // dwDesiredAccess = 0 (metadata only)
            self.assembler.mov_imm32("r8", 7);        // FILE_SHARE_READ|WRITE|DELETE
            self.assembler.xor_zero("r9");            // lpSecurityAttributes = NULL
            self.assembler.mov_imm32("rax", 3);       // OPEN_EXISTING
            self.assembler.mov_store_rsp_disp(32, "rax");
            self.assembler.mov_imm32("rax", 0x80);    // FILE_ATTRIBUTE_NORMAL
            self.assembler.mov_store_rsp_disp(40, "rax");
            self.assembler.xor_zero("rax");
            self.assembler.mov_store_rsp_disp(48, "rax");
            self.assembler.call_indirect_iat("CreateFileA");
            self.assembler.mov_imm64("rcx", -1);
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.jcc("e", &fail);
            self.assembler.mov_store_rsp_disp(56, "rax"); // hFile
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.xor_zero("rdx");
            self.assembler.xor_zero("r8");
            self.assembler.mov_reg_reg("r9", "rsp");
            self.assembler.add_imm("r9", 64); // &lastWriteTime
            self.assembler.call_indirect_iat("GetFileTime");
            self.assembler.mov_store_rsp_disp(72, "rax"); // ok flag
            self.assembler.mov_load_rsp_disp(56, "rcx");
            self.assembler.call_indirect_iat("CloseHandle");
            self.assembler.mov_load_rsp_disp(72, "rax");
            self.assembler.test("rax");
            self.assembler.jcc("z", &fail);
            self.assembler.mov_load_rsp_disp(64, "rax"); // FILETIME (100ns since 1601)
            self.assembler.mov_imm64("rcx", 116_444_736_000_000_000);
            self.assembler.binary(0x29, "rax", "rcx"); // 100ns since 1970
            self.assembler.xor_zero("rdx");
            self.assembler.mov_imm32("rcx", 10_000_000);
            self.assembler.divide("rcx", false); // Unix seconds
            self.assembler.jmp(&done);
            self.assembler.label(&fail);
            self.assembler.mov_imm64("rax", -1);
            self.assembler.label(&done);
            self.assembler.add_rsp(frame);
        }
    }

    fn emit_arg_slice(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_expression(&arguments[0], homes);
        let miss = self.fresh("argsl.miss");
        let done = self.fresh("argsl.done");
        self.assembler.test("rax");
        self.assembler.jcc("s", &miss);
        if self.target == crate::target::Target::Linux {
            let scan = self.fresh("argsl.scan");
            self.assembler.lea_rip("r8", crate::runtime::INITIAL_STACK_LABEL);
            self.assembler.mov_load("r8", "r8");
            self.assembler.mov_load("rcx", "r8");
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.jcc("ge", &miss);
            self.assembler.lea_scale("r9", "r8", "rax", 3, 8);
            self.assembler.mov_load("rax", "r9");
            self.assembler.xor_zero("rdx");
            self.assembler.label(&scan);
            self.assembler.movzx_load8_sib("rcx", "rax", "rdx");
            self.assembler.test("rcx");
            self.assembler.jcc("z", &done);
            self.assembler.add_imm("rdx", 1);
            self.assembler.jmp(&scan);
        } else {
            let ready = self.fresh("argsl.ready");
            self.assembler.cmp_imm("rax", 64);
            self.assembler.jcc("ge", &miss);
            self.assembler.lea_rip("r8", crate::runtime::ARGV_CACHE_LABEL);
            self.assembler.mov_load("rcx", "r8");
            self.assembler.test("rcx");
            self.assembler.jcc("nz", &ready);
            self.assembler.push("rax");
            self.depth += 8;
            let pad = if self.depth % 16 != 0 { 8 } else { 0 };
            if pad > 0 {
                self.assembler.sub_rsp(pad);
            }
            self.assembler.call(crate::runtime::ARG_FILL_LABEL);
            if pad > 0 {
                self.assembler.add_rsp(pad);
            }
            self.assembler.pop("rax");
            self.depth -= 8;
            self.assembler.lea_rip("r8", crate::runtime::ARGV_CACHE_LABEL);
            self.assembler.label(&ready);
            self.assembler.lea_imm("r9", "r8", 8);
            self.assembler.mov_load("rcx", "r9");
            self.assembler.cmp_reg_reg("rax", "rcx");
            self.assembler.jcc("ge", &miss);
            self.assembler.shift_imm(4, "rax", 4); // index * 16
            self.assembler.lea_scale("r9", "r8", "rax", 0, 16);
            self.assembler.mov_load("rax", "r9");
            self.assembler.lea_imm("r9", "r9", 8);
            self.assembler.mov_load("rdx", "r9");
            self.assembler.test("rax");
            self.assembler.jcc("z", &miss);
            self.assembler.jmp(&done);
        }
        self.assembler.label(&miss);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    fn emit_bytes_is_ascii(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        let loop_lbl = self.fresh("ascii.loop");
        let no = self.fresh("ascii.no");
        let done = self.fresh("ascii.done");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        let yes = self.fresh("ascii.yes");
        self.assembler.jcc("ae", &yes);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.cmp_imm("rcx", 127);
        self.assembler.jcc("a", &no);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&yes);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&no);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    fn emit_hash_crc32(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.mov_imm64("rax", 0xFFFF_FFFF);
        self.assembler.xor_zero("rsi");
        let outer = self.fresh("crc32.outer");
        let bit_loop = self.fresh("crc32.bit");
        let no_xor = self.fresh("crc32.nox");
        let finish = self.fresh("crc32.fin");
        self.assembler.label(&outer);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &finish);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.binary(0x31, "rax", "rdx");
        self.assembler.mov_imm32("rcx", 8);
        self.assembler.label(&bit_loop);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rax", 1); // shr rax, 1
        self.assembler.test_imm("rdx", 1);
        self.assembler.jcc("z", &no_xor);
        self.assembler.mov_imm64("rdx", 0xEDB8_8320);
        self.assembler.binary(0x31, "rax", "rdx");
        self.assembler.label(&no_xor);
        self.assembler.sub_imm("rcx", 1);
        self.assembler.jcc("nz", &bit_loop);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&finish);
        self.assembler.mov_imm64("rdx", 0xFFFF_FFFF);
        self.assembler.binary(0x31, "rax", "rdx");
    }

    fn emit_hash_crc32c(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.mov_imm64("rax", 0xFFFF_FFFF);
        self.assembler.xor_zero("rsi");
        let outer = self.fresh("crc32c.outer");
        let bit_loop = self.fresh("crc32c.bit");
        let no_xor = self.fresh("crc32c.nox");
        let finish = self.fresh("crc32c.fin");
        self.assembler.label(&outer);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &finish);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.binary(0x31, "rax", "rdx");
        self.assembler.mov_imm32("rcx", 8);
        self.assembler.label(&bit_loop);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rax", 1);
        self.assembler.test_imm("rdx", 1);
        self.assembler.jcc("z", &no_xor);
        self.assembler.mov_imm64("rdx", 0x82F6_3B78);
        self.assembler.binary(0x31, "rax", "rdx");
        self.assembler.label(&no_xor);
        self.assembler.sub_imm("rcx", 1);
        self.assembler.jcc("nz", &bit_loop);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&finish);
        self.assembler.mov_imm64("rdx", 0xFFFF_FFFF);
        self.assembler.binary(0x31, "rax", "rdx");
    }

    fn emit_hash_adler32(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.xor_zero("rcx");
        let scan = self.fresh("adl.scan");
        let skip_a = self.fresh("adl.ska");
        let skip_b = self.fresh("adl.skb");
        let done = self.fresh("adl.done");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.binary(0x01, "rax", "rdx");
        self.assembler.cmp_imm("rax", 65521);
        self.assembler.jcc("b", &skip_a);
        self.assembler.sub_imm("rax", 65521);
        self.assembler.label(&skip_a);
        self.assembler.binary(0x01, "rcx", "rax");
        self.assembler.cmp_imm("rcx", 65521);
        self.assembler.jcc("b", &skip_b);
        self.assembler.sub_imm("rcx", 65521);
        self.assembler.label(&skip_b);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&done);
        self.assembler.shift_imm(4, "rcx", 16);
        self.assembler.binary(0x09, "rcx", "rax");
        self.assembler.mov_reg_reg("rax", "rcx");
    }

    fn emit_hash_djb2(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        self.assembler.mov_imm32("rax", 5381);
        let scan = self.fresh("djb.scan");
        let done = self.fresh("djb.done");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(4, "rax", 5);
        self.assembler.binary(0x01, "rax", "rdx");
        self.assembler.binary(0x01, "rax", "rcx");
        self.assembler.mov_reg_reg32("rax", "rax");
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&done);
    }

    fn emit_hash_sdbm(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        self.assembler.xor_zero("rax");
        let scan = self.fresh("sdb.scan");
        let done = self.fresh("sdb.done");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.shift_imm(4, "rcx", 6);
        self.assembler.binary(0x01, "rdx", "rcx");
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.shift_imm(4, "rcx", 16);
        self.assembler.binary(0x01, "rdx", "rcx");
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.mov_reg_reg32("rax", "rax");
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&done);
    }

    /// Stack address `rsp + offset` into `dst` (the assembler's LEA forbids a
    /// direct rsp base), ADR-706.
    fn sha_stack_addr(&mut self, dst: &str, offset: i64) {
        self.assembler.mov_reg_reg(dst, "rsp");
        self.assembler.add_imm(dst, offset);
    }

    fn emit_hash_sha256(&mut self, arguments: &[Expr], homes: &[(i64, &str)], hex: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.emit_sha256_core(hex, false);
    }

    fn emit_hash_sha224(&mut self, arguments: &[Expr], homes: &[(i64, &str)], hex: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.emit_sha256_core(hex, true);
    }

    /// SHA-256 (or, with `sha224`, SHA-224) core over the byte slice in
    /// rax=ptr, rdx=len: writes the 32/28-byte big-endian digest or its 64/56
    /// lowercase hex characters into the arena, returns rax=ptr, rdx=len, and
    /// preserves the rdi home register (ADR-706, ADR-709, ADR-711).
    fn emit_sha256_core(&mut self, hex: bool, sha224: bool) {
        const FRAME: i64 = 752;
        const W: i64 = 0;
        const H: i64 = 512;
        const V: i64 = 576;
        const BLK: i64 = 640;
        const PTR: i64 = 704;
        const REM: i64 = 712;
        const BITS: i64 = 720;
        const DONE: i64 = 728;
        const PAD: i64 = 736;
        let iv: &[u32; 8] = if sha224 { &SHA224_IV } else { &SHA256_IV };
        let words: usize = if sha224 { 7 } else { 8 };
        let byte_len: i64 = 4 * words as i64;
        let hex_len: i64 = 2 * byte_len;
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.sub_rsp(FRAME);
        self.depth += FRAME;
        self.assembler.mov_store_rsp_disp(PTR, "rax");
        self.assembler.mov_store_rsp_disp(REM, "rdx");
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.shift_imm(4, "rax", 3);
        self.assembler.mov_store_rsp_disp(BITS, "rax");
        self.assembler.xor_zero("rax");
        self.assembler.mov_store_rsp_disp(PAD, "rax");
        for (i, word) in iv.iter().enumerate() {
            self.assembler.mov_imm32("rax", *word as i64);
            self.assembler.mov_store_rsp_disp(H + 8 * i as i64, "rax");
        }
        let block_loop = self.fresh("sha.blk");
        let block_end = self.fresh("sha.end");
        let min_ok = self.fresh("sha.min");
        let no_copy = self.fresh("sha.nocp");
        let long_pad = self.fresh("sha.lpad");
        let no_pad = self.fresh("sha.nopad");
        let skip_80 = self.fresh("sha.s80");
        self.assembler.label(&block_loop);
        self.assembler.xor_zero("rax");
        self.sha_stack_addr("rdi", BLK);
        self.assembler.mov_imm32("rcx", 64);
        self.assembler.rep_stosb();
        self.assembler.mov_load_rsp_disp(REM, "r9");
        self.assembler.cmp_imm("r9", 64);
        self.assembler.jcc("be", &min_ok);
        self.assembler.mov_imm32("r9", 64);
        self.assembler.label(&min_ok);
        self.assembler.test("r9");
        self.assembler.jcc("z", &no_copy);
        self.assembler.mov_load_rsp_disp(PTR, "rsi");
        self.sha_stack_addr("rdi", BLK);
        self.assembler.mov_reg_reg("rcx", "r9");
        self.assembler.rep_movsb();
        self.assembler.mov_store_rsp_disp(PTR, "rsi");
        self.assembler.label(&no_copy);
        self.assembler.mov_load_rsp_disp(REM, "rax");
        self.assembler.binary(0x29, "rax", "r9");
        self.assembler.mov_store_rsp_disp(REM, "rax");
        self.assembler.xor_zero("rax");
        self.assembler.mov_store_rsp_disp(DONE, "rax");
        self.assembler.cmp_imm("r9", 56);
        self.assembler.jcc("ae", &long_pad);
        self.assembler.mov_load_rsp_disp(PAD, "rax");
        self.assembler.test("rax");
        self.assembler.jcc("nz", &skip_80);
        self.sha_stack_addr("rdi", BLK);
        self.assembler.binary(0x01, "rdi", "r9");
        self.assembler.mov_imm32("rax", 0x80);
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.label(&skip_80);
        self.assembler.mov_load_rsp_disp(BITS, "rax");
        self.assembler.bswap("rax");
        self.assembler.mov_store_rsp_disp(BLK + 56, "rax");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.mov_store_rsp_disp(DONE, "rax");
        self.assembler.jmp(&no_pad);
        self.assembler.label(&long_pad);
        self.assembler.cmp_imm("r9", 64);
        self.assembler.jcc("ae", &no_pad);
        self.sha_stack_addr("rdi", BLK);
        self.assembler.binary(0x01, "rdi", "r9");
        self.assembler.mov_imm32("rax", 0x80);
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.mov_store_rsp_disp(PAD, "rax");
        self.assembler.label(&no_pad);
        self.sha_stack_addr("rsi", BLK);
        for i in 0..16i64 {
            self.assembler.mov_load32("rax", "rsi", 4 * i);
            self.assembler.bswap32("rax");
            self.assembler.mov_store_rsp_disp(W + 8 * i, "rax");
        }
        for t in 16..64i64 {
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 15), "rax");
            self.assembler.mov_reg_reg32("rcx", "rax");
            self.assembler.ror32_imm("rcx", 7);
            self.assembler.mov_reg_reg32("rdx", "rax");
            self.assembler.ror32_imm("rdx", 18);
            self.assembler.binary32(0x31, "rcx", "rdx");
            self.assembler.shr32_imm("rax", 3);
            self.assembler.binary32(0x31, "rcx", "rax");
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 2), "rax");
            self.assembler.mov_reg_reg32("rdx", "rax");
            self.assembler.ror32_imm("rdx", 17);
            self.assembler.mov_reg_reg32("rsi", "rax");
            self.assembler.ror32_imm("rsi", 19);
            self.assembler.binary32(0x31, "rdx", "rsi");
            self.assembler.shr32_imm("rax", 10);
            self.assembler.binary32(0x31, "rdx", "rax");
            self.assembler.binary32(0x01, "rcx", "rdx");
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 16), "rax");
            self.assembler.binary32(0x01, "rax", "rcx");
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 7), "rdx");
            self.assembler.binary32(0x01, "rax", "rdx");
            self.assembler.mov_store_rsp_disp(W + 8 * t, "rax");
        }
        for i in 0..8i64 {
            self.assembler.mov_load_rsp_disp(H + 8 * i, "rax");
            self.assembler.mov_store_rsp_disp(V + 8 * i, "rax");
        }
        for t in 0..64usize {
            self.assembler.mov_load_rsp_disp(V + 32, "rax");
            self.assembler.mov_reg_reg32("rcx", "rax");
            self.assembler.ror32_imm("rcx", 6);
            self.assembler.mov_reg_reg32("rdx", "rax");
            self.assembler.ror32_imm("rdx", 11);
            self.assembler.binary32(0x31, "rcx", "rdx");
            self.assembler.mov_reg_reg32("rdx", "rax");
            self.assembler.ror32_imm("rdx", 25);
            self.assembler.binary32(0x31, "rcx", "rdx");
            self.assembler.mov_load_rsp_disp(V + 56, "rax");
            self.assembler.binary32(0x01, "rcx", "rax");
            self.assembler.mov_load_rsp_disp(V + 40, "rax");
            self.assembler.mov_load_rsp_disp(V + 48, "rdx");
            self.assembler.binary32(0x31, "rax", "rdx");
            self.assembler.mov_load_rsp_disp(V + 32, "rdx");
            self.assembler.binary32(0x21, "rax", "rdx");
            self.assembler.mov_load_rsp_disp(V + 48, "rdx");
            self.assembler.binary32(0x31, "rax", "rdx");
            self.assembler.binary32(0x01, "rcx", "rax");
            self.assembler.mov_imm32("rdx", SHA256_K[t] as i64);
            self.assembler.binary32(0x01, "rcx", "rdx");
            self.assembler.mov_load_rsp_disp(W + 8 * t as i64, "rax");
            self.assembler.binary32(0x01, "rcx", "rax");
            self.assembler.mov_load_rsp_disp(V, "rax");
            self.assembler.mov_reg_reg32("rdx", "rax");
            self.assembler.ror32_imm("rdx", 2);
            self.assembler.mov_reg_reg32("rsi", "rax");
            self.assembler.ror32_imm("rsi", 13);
            self.assembler.binary32(0x31, "rdx", "rsi");
            self.assembler.mov_reg_reg32("rsi", "rax");
            self.assembler.ror32_imm("rsi", 22);
            self.assembler.binary32(0x31, "rdx", "rsi");
            self.assembler.mov_load_rsp_disp(V + 8, "rsi");
            self.assembler.mov_reg_reg32("r8", "rax");
            self.assembler.binary32(0x21, "r8", "rsi");
            self.assembler.binary32(0x31, "rax", "rsi");
            self.assembler.mov_load_rsp_disp(V + 16, "rsi");
            self.assembler.binary32(0x21, "rax", "rsi");
            self.assembler.binary32(0x31, "r8", "rax");
            self.assembler.binary32(0x01, "rdx", "r8");
            self.assembler.mov_load_rsp_disp(V + 48, "rax");
            self.assembler.mov_store_rsp_disp(V + 56, "rax");
            self.assembler.mov_load_rsp_disp(V + 40, "rax");
            self.assembler.mov_store_rsp_disp(V + 48, "rax");
            self.assembler.mov_load_rsp_disp(V + 32, "rax");
            self.assembler.mov_store_rsp_disp(V + 40, "rax");
            self.assembler.mov_load_rsp_disp(V + 24, "rax");
            self.assembler.binary32(0x01, "rax", "rcx");
            self.assembler.mov_store_rsp_disp(V + 32, "rax");
            self.assembler.mov_load_rsp_disp(V + 16, "rax");
            self.assembler.mov_store_rsp_disp(V + 24, "rax");
            self.assembler.mov_load_rsp_disp(V + 8, "rax");
            self.assembler.mov_store_rsp_disp(V + 16, "rax");
            self.assembler.mov_load_rsp_disp(V, "rax");
            self.assembler.mov_store_rsp_disp(V + 8, "rax");
            self.assembler.binary32(0x01, "rdx", "rcx");
            self.assembler.mov_store_rsp_disp(V, "rdx");
        }
        for i in 0..8i64 {
            self.assembler.mov_load_rsp_disp(V + 8 * i, "rax");
            self.assembler.mov_load_rsp_disp(H + 8 * i, "rdx");
            self.assembler.binary32(0x01, "rdx", "rax");
            self.assembler.mov_store_rsp_disp(H + 8 * i, "rdx");
        }
        self.assembler.mov_load_rsp_disp(DONE, "rax");
        self.assembler.test("rax");
        self.assembler.jcc("nz", &block_end);
        self.assembler.jmp(&block_loop);
        self.assembler.label(&block_end);
        if hex {
            self.assembler.mov_imm32("rcx", hex_len);
            self.emit_arena_bump();
            let table = self.bytes_label("0123456789abcdef");
            self.assembler.mov_reg_reg("rsi", "rax"); // save buffer start
            self.assembler.mov_reg_reg("r9", "rax");
            self.assembler.lea_rip("r8", &table);
            for i in 0..words as i64 {
                self.assembler.mov_load_rsp_disp(H + 8 * i, "rax");
                for n in 0..8u8 {
                    let shift = 28 - 4 * n;
                    self.assembler.mov_reg_reg32("rcx", "rax");
                    if shift > 0 {
                        self.assembler.shr32_imm("rcx", shift);
                    }
                    self.assembler.mov_imm32("rdx", 0xF);
                    self.assembler.binary32(0x21, "rcx", "rdx");
                    self.assembler.movzx_load8_sib("rdx", "r8", "rcx");
                    self.assembler.mov_store8("r9", 0, "rdx");
                    self.assembler.add_imm("r9", 1);
                }
            }
            self.assembler.add_rsp(FRAME);
            self.depth -= FRAME;
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.mov_reg_reg("rax", "rsi");
            self.assembler.mov_imm32("rdx", hex_len);
        } else {
            self.assembler.mov_imm32("rcx", byte_len);
            self.emit_arena_bump();
            self.assembler.mov_reg_reg("r8", "rax");
            for i in 0..words as i64 {
                self.assembler.mov_load_rsp_disp(H + 8 * i, "rax");
                self.assembler.bswap32("rax");
                self.assembler.mov_store32("r8", 4 * i, "rax");
            }
            self.assembler.add_rsp(FRAME);
            self.depth -= FRAME;
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.mov_reg_reg("rax", "r8");
            self.assembler.mov_imm32("rdx", byte_len);
        }
    }

    fn emit_hash_sha1(&mut self, arguments: &[Expr], homes: &[(i64, &str)], hex: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.emit_sha1_core(hex);
    }

    /// SHA-1 core over the byte slice in rax=ptr, rdx=len: writes the 20-byte
    /// big-endian digest or its 40 lowercase hex characters into the arena,
    /// returns rax=ptr, rdx=len, and preserves the rdi home register (ADR-709).
    fn emit_sha1_core(&mut self, hex: bool) {
        const FRAME: i64 = 832;
        const W: i64 = 0;
        const H: i64 = 640;
        const V: i64 = 680;
        const BLK: i64 = 720;
        const PTR: i64 = 784;
        const REM: i64 = 792;
        const BITS: i64 = 800;
        const DONE: i64 = 808;
        const PAD: i64 = 816;
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.sub_rsp(FRAME);
        self.depth += FRAME;
        self.assembler.mov_store_rsp_disp(PTR, "rax");
        self.assembler.mov_store_rsp_disp(REM, "rdx");
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.shift_imm(4, "rax", 3);
        self.assembler.mov_store_rsp_disp(BITS, "rax");
        self.assembler.xor_zero("rax");
        self.assembler.mov_store_rsp_disp(PAD, "rax");
        for (i, word) in SHA1_IV.iter().enumerate() {
            self.assembler.mov_imm32("rax", *word as i64);
            self.assembler.mov_store_rsp_disp(H + 8 * i as i64, "rax");
        }
        let block_loop = self.fresh("sha1.blk");
        let block_end = self.fresh("sha1.end");
        let min_ok = self.fresh("sha1.min");
        let no_copy = self.fresh("sha1.nocp");
        let long_pad = self.fresh("sha1.lpad");
        let no_pad = self.fresh("sha1.nopad");
        let skip_80 = self.fresh("sha1.s80");
        self.assembler.label(&block_loop);
        self.assembler.xor_zero("rax");
        self.sha_stack_addr("rdi", BLK);
        self.assembler.mov_imm32("rcx", 64);
        self.assembler.rep_stosb();
        self.assembler.mov_load_rsp_disp(REM, "r9");
        self.assembler.cmp_imm("r9", 64);
        self.assembler.jcc("be", &min_ok);
        self.assembler.mov_imm32("r9", 64);
        self.assembler.label(&min_ok);
        self.assembler.test("r9");
        self.assembler.jcc("z", &no_copy);
        self.assembler.mov_load_rsp_disp(PTR, "rsi");
        self.sha_stack_addr("rdi", BLK);
        self.assembler.mov_reg_reg("rcx", "r9");
        self.assembler.rep_movsb();
        self.assembler.mov_store_rsp_disp(PTR, "rsi");
        self.assembler.label(&no_copy);
        self.assembler.mov_load_rsp_disp(REM, "rax");
        self.assembler.binary(0x29, "rax", "r9");
        self.assembler.mov_store_rsp_disp(REM, "rax");
        self.assembler.xor_zero("rax");
        self.assembler.mov_store_rsp_disp(DONE, "rax");
        self.assembler.cmp_imm("r9", 56);
        self.assembler.jcc("ae", &long_pad);
        self.assembler.mov_load_rsp_disp(PAD, "rax");
        self.assembler.test("rax");
        self.assembler.jcc("nz", &skip_80);
        self.sha_stack_addr("rdi", BLK);
        self.assembler.binary(0x01, "rdi", "r9");
        self.assembler.mov_imm32("rax", 0x80);
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.label(&skip_80);
        self.assembler.mov_load_rsp_disp(BITS, "rax");
        self.assembler.bswap("rax");
        self.assembler.mov_store_rsp_disp(BLK + 56, "rax");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.mov_store_rsp_disp(DONE, "rax");
        self.assembler.jmp(&no_pad);
        self.assembler.label(&long_pad);
        self.assembler.cmp_imm("r9", 64);
        self.assembler.jcc("ae", &no_pad);
        self.sha_stack_addr("rdi", BLK);
        self.assembler.binary(0x01, "rdi", "r9");
        self.assembler.mov_imm32("rax", 0x80);
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.mov_store_rsp_disp(PAD, "rax");
        self.assembler.label(&no_pad);
        self.sha_stack_addr("rsi", BLK);
        for i in 0..16i64 {
            self.assembler.mov_load32("rax", "rsi", 4 * i);
            self.assembler.bswap32("rax");
            self.assembler.mov_store_rsp_disp(W + 8 * i, "rax");
        }
        for t in 16..80i64 {
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 3), "rax");
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 8), "rcx");
            self.assembler.binary32(0x31, "rax", "rcx");
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 14), "rcx");
            self.assembler.binary32(0x31, "rax", "rcx");
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 16), "rcx");
            self.assembler.binary32(0x31, "rax", "rcx");
            self.assembler.ror32_imm("rax", 31);
            self.assembler.mov_store_rsp_disp(W + 8 * t, "rax");
        }
        for i in 0..5i64 {
            self.assembler.mov_load_rsp_disp(H + 8 * i, "rax");
            self.assembler.mov_store_rsp_disp(V + 8 * i, "rax");
        }
        for t in 0..80usize {
            self.assembler.mov_load_rsp_disp(V, "rax");
            self.assembler.mov_reg_reg32("rcx", "rax");
            self.assembler.ror32_imm("rcx", 27);
            self.assembler.mov_load_rsp_disp(V + 32, "rax");
            self.assembler.binary32(0x01, "rcx", "rax");
            match t {
                0..=19 => {
                    self.assembler.mov_load_rsp_disp(V + 16, "rdx");
                    self.assembler.mov_load_rsp_disp(V + 24, "rsi");
                    self.assembler.binary32(0x31, "rdx", "rsi");
                    self.assembler.mov_load_rsp_disp(V + 8, "rsi");
                    self.assembler.binary32(0x21, "rdx", "rsi");
                    self.assembler.mov_load_rsp_disp(V + 24, "rsi");
                    self.assembler.binary32(0x31, "rdx", "rsi");
                }
                20..=39 | 60..=79 => {
                    self.assembler.mov_load_rsp_disp(V + 8, "rdx");
                    self.assembler.mov_load_rsp_disp(V + 16, "rsi");
                    self.assembler.binary32(0x31, "rdx", "rsi");
                    self.assembler.mov_load_rsp_disp(V + 24, "rsi");
                    self.assembler.binary32(0x31, "rdx", "rsi");
                }
                _ => {
                    self.assembler.mov_load_rsp_disp(V + 8, "rdx");
                    self.assembler.mov_reg_reg32("rsi", "rdx");
                    self.assembler.mov_load_rsp_disp(V + 16, "r8");
                    self.assembler.binary32(0x21, "rdx", "r8");
                    self.assembler.binary32(0x09, "rsi", "r8");
                    self.assembler.mov_load_rsp_disp(V + 24, "r8");
                    self.assembler.binary32(0x21, "rsi", "r8");
                    self.assembler.binary32(0x09, "rdx", "rsi");
                }
            }
            self.assembler.binary32(0x01, "rcx", "rdx");
            self.assembler.mov_imm32("rdx", sha1_k(t) as i64);
            self.assembler.binary32(0x01, "rcx", "rdx");
            self.assembler.mov_load_rsp_disp(W + 8 * t as i64, "rdx");
            self.assembler.binary32(0x01, "rcx", "rdx");
            self.assembler.mov_load_rsp_disp(V + 24, "rdx");
            self.assembler.mov_store_rsp_disp(V + 32, "rdx");
            self.assembler.mov_load_rsp_disp(V + 16, "rdx");
            self.assembler.mov_store_rsp_disp(V + 24, "rdx");
            self.assembler.mov_load_rsp_disp(V + 8, "rdx");
            self.assembler.ror32_imm("rdx", 2);
            self.assembler.mov_store_rsp_disp(V + 16, "rdx");
            self.assembler.mov_load_rsp_disp(V, "rdx");
            self.assembler.mov_store_rsp_disp(V + 8, "rdx");
            self.assembler.mov_store_rsp_disp(V, "rcx");
        }
        for i in 0..5i64 {
            self.assembler.mov_load_rsp_disp(V + 8 * i, "rax");
            self.assembler.mov_load_rsp_disp(H + 8 * i, "rdx");
            self.assembler.binary32(0x01, "rdx", "rax");
            self.assembler.mov_store_rsp_disp(H + 8 * i, "rdx");
        }
        self.assembler.mov_load_rsp_disp(DONE, "rax");
        self.assembler.test("rax");
        self.assembler.jcc("nz", &block_end);
        self.assembler.jmp(&block_loop);
        self.assembler.label(&block_end);
        if hex {
            self.assembler.mov_imm32("rcx", 40);
            self.emit_arena_bump();
            let table = self.bytes_label("0123456789abcdef");
            self.assembler.mov_reg_reg("rsi", "rax"); // save buffer start
            self.assembler.mov_reg_reg("r9", "rax");
            self.assembler.lea_rip("r8", &table);
            for i in 0..5i64 {
                self.assembler.mov_load_rsp_disp(H + 8 * i, "rax");
                for n in 0..8u8 {
                    let shift = 28 - 4 * n;
                    self.assembler.mov_reg_reg32("rcx", "rax");
                    if shift > 0 {
                        self.assembler.shr32_imm("rcx", shift);
                    }
                    self.assembler.mov_imm32("rdx", 0xF);
                    self.assembler.binary32(0x21, "rcx", "rdx");
                    self.assembler.movzx_load8_sib("rdx", "r8", "rcx");
                    self.assembler.mov_store8("r9", 0, "rdx");
                    self.assembler.add_imm("r9", 1);
                }
            }
            self.assembler.add_rsp(FRAME);
            self.depth -= FRAME;
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.mov_reg_reg("rax", "rsi");
            self.assembler.mov_imm32("rdx", 40);
        } else {
            self.assembler.mov_imm32("rcx", 20);
            self.emit_arena_bump();
            self.assembler.mov_reg_reg("r8", "rax");
            for i in 0..5i64 {
                self.assembler.mov_load_rsp_disp(H + 8 * i, "rax");
                self.assembler.bswap32("rax");
                self.assembler.mov_store32("r8", 4 * i, "rax");
            }
            self.assembler.add_rsp(FRAME);
            self.depth -= FRAME;
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.mov_reg_reg("rax", "r8");
            self.assembler.mov_imm32("rdx", 20);
        }
    }

    fn emit_hash_sha512(&mut self, arguments: &[Expr], homes: &[(i64, &str)], hex: bool, variant: Sha512Variant) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.emit_sha512_core(hex, variant);
    }

    /// SHA-512 family core over the byte slice in rax=ptr, rdx=len: writes the
    /// 64/48/32-byte big-endian digest (SHA-512/SHA-384/SHA-512/256) or its
    /// 128/96/64 lowercase hex characters into the arena, returns rax=ptr,
    /// rdx=len, and preserves the rdi home register (ADR-710, ADR-713).
    fn emit_sha512_core(&mut self, hex: bool, variant: Sha512Variant) {
        const FRAME: i64 = 944;
        const W: i64 = 0;
        const H: i64 = 640;
        const V: i64 = 704;
        const BLK: i64 = 768;
        const PTR: i64 = 896;
        const REM: i64 = 904;
        const BITS_LO: i64 = 912;
        const BITS_HI: i64 = 920;
        const DONE: i64 = 928;
        const PAD: i64 = 936;
        let (iv, words): (&[u64; 8], usize) = match variant {
            Sha512Variant::Sha512 => (&SHA512_IV, 8),
            Sha512Variant::Sha384 => (&SHA384_IV, 6),
            Sha512Variant::Sha512_256 => (&SHA512_256_IV, 4),
        };
        let byte_len: i64 = 8 * words as i64;
        let hex_len: i64 = 2 * byte_len;
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.sub_rsp(FRAME);
        self.depth += FRAME;
        self.assembler.mov_store_rsp_disp(PTR, "rax");
        self.assembler.mov_store_rsp_disp(REM, "rdx");
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.shift_imm(4, "rax", 3);
        self.assembler.mov_store_rsp_disp(BITS_LO, "rax");
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.shift_imm(5, "rax", 61);
        self.assembler.mov_store_rsp_disp(BITS_HI, "rax");
        self.assembler.xor_zero("rax");
        self.assembler.mov_store_rsp_disp(PAD, "rax");
        for (i, word) in iv.iter().enumerate() {
            self.assembler.mov_imm64("rax", *word as i64);
            self.assembler.mov_store_rsp_disp(H + 8 * i as i64, "rax");
        }
        let block_loop = self.fresh("s512.blk");
        let block_end = self.fresh("s512.end");
        let min_ok = self.fresh("s512.min");
        let no_copy = self.fresh("s512.nocp");
        let long_pad = self.fresh("s512.lpad");
        let no_pad = self.fresh("s512.nopad");
        let skip_80 = self.fresh("s512.s80");
        self.assembler.label(&block_loop);
        self.assembler.xor_zero("rax");
        self.sha_stack_addr("rdi", BLK);
        self.assembler.mov_imm32("rcx", 128);
        self.assembler.rep_stosb();
        self.assembler.mov_load_rsp_disp(REM, "r9");
        self.assembler.cmp_imm("r9", 128);
        self.assembler.jcc("be", &min_ok);
        self.assembler.mov_imm32("r9", 128);
        self.assembler.label(&min_ok);
        self.assembler.test("r9");
        self.assembler.jcc("z", &no_copy);
        self.assembler.mov_load_rsp_disp(PTR, "rsi");
        self.sha_stack_addr("rdi", BLK);
        self.assembler.mov_reg_reg("rcx", "r9");
        self.assembler.rep_movsb();
        self.assembler.mov_store_rsp_disp(PTR, "rsi");
        self.assembler.label(&no_copy);
        self.assembler.mov_load_rsp_disp(REM, "rax");
        self.assembler.binary(0x29, "rax", "r9");
        self.assembler.mov_store_rsp_disp(REM, "rax");
        self.assembler.xor_zero("rax");
        self.assembler.mov_store_rsp_disp(DONE, "rax");
        self.assembler.cmp_imm("r9", 112);
        self.assembler.jcc("ae", &long_pad);
        self.assembler.mov_load_rsp_disp(PAD, "rax");
        self.assembler.test("rax");
        self.assembler.jcc("nz", &skip_80);
        self.sha_stack_addr("rdi", BLK);
        self.assembler.binary(0x01, "rdi", "r9");
        self.assembler.mov_imm32("rax", 0x80);
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.label(&skip_80);
        self.assembler.mov_load_rsp_disp(BITS_HI, "rax");
        self.assembler.bswap("rax");
        self.assembler.mov_store_rsp_disp(BLK + 112, "rax");
        self.assembler.mov_load_rsp_disp(BITS_LO, "rax");
        self.assembler.bswap("rax");
        self.assembler.mov_store_rsp_disp(BLK + 120, "rax");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.mov_store_rsp_disp(DONE, "rax");
        self.assembler.jmp(&no_pad);
        self.assembler.label(&long_pad);
        self.assembler.cmp_imm("r9", 128);
        self.assembler.jcc("ae", &no_pad);
        self.sha_stack_addr("rdi", BLK);
        self.assembler.binary(0x01, "rdi", "r9");
        self.assembler.mov_imm32("rax", 0x80);
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.mov_store_rsp_disp(PAD, "rax");
        self.assembler.label(&no_pad);
        self.sha_stack_addr("rsi", BLK);
        for i in 0..16i64 {
            self.assembler.lea_imm("rdx", "rsi", 8 * i);
            self.assembler.mov_load("rax", "rdx");
            self.assembler.bswap("rax");
            self.assembler.mov_store_rsp_disp(W + 8 * i, "rax");
        }
        for t in 16..80i64 {
            // s0 = rotr(W[t-15],1) ^ rotr(W[t-15],8) ^ (W[t-15] >> 7)
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 15), "rax");
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.ror64_imm("rcx", 1);
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.ror64_imm("rdx", 8);
            self.assembler.binary(0x31, "rcx", "rdx");
            self.assembler.shift_imm(5, "rax", 7);
            self.assembler.binary(0x31, "rcx", "rax");
            // s1 = rotr(W[t-2],19) ^ rotr(W[t-2],61) ^ (W[t-2] >> 6)
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 2), "rax");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.ror64_imm("rdx", 19);
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.ror64_imm("rsi", 61);
            self.assembler.binary(0x31, "rdx", "rsi");
            self.assembler.shift_imm(5, "rax", 6);
            self.assembler.binary(0x31, "rdx", "rax");
            self.assembler.binary(0x01, "rcx", "rdx");
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 16), "rax");
            self.assembler.binary(0x01, "rax", "rcx");
            self.assembler.mov_load_rsp_disp(W + 8 * (t - 7), "rdx");
            self.assembler.binary(0x01, "rax", "rdx");
            self.assembler.mov_store_rsp_disp(W + 8 * t, "rax");
        }
        for i in 0..8i64 {
            self.assembler.mov_load_rsp_disp(H + 8 * i, "rax");
            self.assembler.mov_store_rsp_disp(V + 8 * i, "rax");
        }
        for t in 0..80usize {
            // temp1 = h + S1 + ch + K[t] + W[t], with S1 = rotr(e,14)^rotr(e,18)^rotr(e,41)
            self.assembler.mov_load_rsp_disp(V + 32, "rax");
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.ror64_imm("rcx", 14);
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.ror64_imm("rdx", 18);
            self.assembler.binary(0x31, "rcx", "rdx");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.ror64_imm("rdx", 41);
            self.assembler.binary(0x31, "rcx", "rdx");
            self.assembler.mov_load_rsp_disp(V + 56, "rax");
            self.assembler.binary(0x01, "rax", "rcx");
            self.assembler.mov_reg_reg("r8", "rax"); // h + S1
            self.assembler.mov_load_rsp_disp(V + 40, "rdx"); // f
            self.assembler.mov_load_rsp_disp(V + 48, "rsi"); // g
            self.assembler.binary(0x31, "rdx", "rsi"); // f ^ g
            self.assembler.mov_load_rsp_disp(V + 32, "rsi"); // e
            self.assembler.binary(0x21, "rdx", "rsi"); // e & (f ^ g)
            self.assembler.mov_load_rsp_disp(V + 48, "rsi"); // g
            self.assembler.binary(0x31, "rdx", "rsi"); // ch
            self.assembler.binary(0x01, "r8", "rdx");
            self.assembler.mov_imm64("rdx", SHA512_K[t] as i64);
            self.assembler.binary(0x01, "r8", "rdx");
            self.assembler.mov_load_rsp_disp(W + 8 * t as i64, "rdx");
            self.assembler.binary(0x01, "r8", "rdx"); // r8 = temp1
            // temp2 = S0 + maj, with S0 = rotr(a,28)^rotr(a,34)^rotr(a,39)
            self.assembler.mov_load_rsp_disp(V, "rax"); // a
            self.assembler.mov_reg_reg("rcx", "rax");
            self.assembler.ror64_imm("rcx", 28);
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.ror64_imm("rdx", 34);
            self.assembler.binary(0x31, "rcx", "rdx");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.ror64_imm("rdx", 39);
            self.assembler.binary(0x31, "rcx", "rdx"); // rcx = S0
            self.assembler.mov_load_rsp_disp(V + 8, "rdx"); // b
            self.assembler.mov_reg_reg("r9", "rax");
            self.assembler.binary(0x21, "r9", "rdx"); // a & b
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.binary(0x31, "rsi", "rdx"); // a ^ b
            self.assembler.mov_load_rsp_disp(V + 16, "rdx"); // c
            self.assembler.binary(0x21, "rsi", "rdx"); // (a ^ b) & c
            self.assembler.binary(0x31, "r9", "rsi"); // maj
            self.assembler.binary(0x01, "rcx", "r9"); // rcx = temp2
            // new_a = temp1 + temp2
            self.assembler.mov_reg_reg("rax", "rcx");
            self.assembler.binary(0x01, "rax", "r8");
            // Rotate state: h=g, g=f, f=e, e=d+temp1, d=c, c=b, b=a, a=new_a.
            self.assembler.mov_load_rsp_disp(V + 48, "rdx");
            self.assembler.mov_store_rsp_disp(V + 56, "rdx");
            self.assembler.mov_load_rsp_disp(V + 40, "rdx");
            self.assembler.mov_store_rsp_disp(V + 48, "rdx");
            self.assembler.mov_load_rsp_disp(V + 32, "rdx");
            self.assembler.mov_store_rsp_disp(V + 40, "rdx");
            self.assembler.mov_load_rsp_disp(V + 24, "rdx");
            self.assembler.binary(0x01, "rdx", "r8");
            self.assembler.mov_store_rsp_disp(V + 32, "rdx");
            self.assembler.mov_load_rsp_disp(V + 16, "rdx");
            self.assembler.mov_store_rsp_disp(V + 24, "rdx");
            self.assembler.mov_load_rsp_disp(V + 8, "rdx");
            self.assembler.mov_store_rsp_disp(V + 16, "rdx");
            self.assembler.mov_load_rsp_disp(V, "rdx");
            self.assembler.mov_store_rsp_disp(V + 8, "rdx");
            self.assembler.mov_store_rsp_disp(V, "rax");
        }
        for i in 0..8i64 {
            self.assembler.mov_load_rsp_disp(V + 8 * i, "rax");
            self.assembler.mov_load_rsp_disp(H + 8 * i, "rdx");
            self.assembler.binary(0x01, "rdx", "rax");
            self.assembler.mov_store_rsp_disp(H + 8 * i, "rdx");
        }
        self.assembler.mov_load_rsp_disp(DONE, "rax");
        self.assembler.test("rax");
        self.assembler.jcc("nz", &block_end);
        self.assembler.jmp(&block_loop);
        self.assembler.label(&block_end);
        if hex {
            self.assembler.mov_imm32("rcx", hex_len);
            self.emit_arena_bump();
            let table = self.bytes_label("0123456789abcdef");
            self.assembler.mov_reg_reg("rsi", "rax"); // save buffer start
            self.assembler.mov_reg_reg("r9", "rax");
            self.assembler.lea_rip("r8", &table);
            for i in 0..words as i64 {
                self.assembler.mov_load_rsp_disp(H + 8 * i, "rax");
                for n in 0..16u8 {
                    let shift = 60 - 4 * n;
                    self.assembler.mov_reg_reg("rcx", "rax");
                    if shift > 0 {
                        self.assembler.shift_imm(5, "rcx", shift);
                    }
                    self.assembler.mov_imm32("rdx", 0xF);
                    self.assembler.binary(0x21, "rcx", "rdx");
                    self.assembler.movzx_load8_sib("rdx", "r8", "rcx");
                    self.assembler.mov_store8("r9", 0, "rdx");
                    self.assembler.add_imm("r9", 1);
                }
            }
            self.assembler.add_rsp(FRAME);
            self.depth -= FRAME;
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.mov_reg_reg("rax", "rsi");
            self.assembler.mov_imm32("rdx", hex_len);
        } else {
            self.assembler.mov_imm32("rcx", byte_len);
            self.emit_arena_bump();
            self.assembler.mov_reg_reg("rsi", "rax");
            self.assembler.mov_reg_reg("r8", "rax");
            for i in 0..words as i64 {
                self.assembler.mov_load_rsp_disp(H + 8 * i, "rax");
                self.assembler.bswap("rax");
                self.assembler.mov_store_reg("r8", "rax");
                self.assembler.add_imm("r8", 8);
            }
            self.assembler.add_rsp(FRAME);
            self.depth -= FRAME;
            self.assembler.pop("rdi");
            self.depth -= 8;
            self.assembler.mov_reg_reg("rax", "rsi");
            self.assembler.mov_imm32("rdx", byte_len);
        }
    }

    /// HMAC over key=arguments[0] and message=arguments[1] using `digest`:
    /// SHA-1 (64-byte block, 20-byte digest), SHA-256 (64/32), or SHA-512
    /// (128/64); `hex` selects lowercase hex output. Builds K' (zero-padded or
    /// hashed when longer than the block size), the ipad and opad blocks, and
    /// invokes the shared hash core twice (ADR-709, ADR-710).
    fn emit_hmac_core(&mut self, arguments: &[Expr], homes: &[(i64, &str)], digest: HmacDigest, hex: bool) {
        let (block_len, digest_len): (i64, i64) = match digest {
            HmacDigest::Sha1 => (64, 20),
            HmacDigest::Sha256 => (64, 32),
            HmacDigest::Sha384 => (128, 48),
            HmacDigest::Sha512 => (128, 64),
        };
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // key.ptr
        self.assembler.push("rdx"); // key.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.push("rax"); // msg.ptr
        self.assembler.push("rdx"); // msg.len
        self.depth += 16;
        self.assembler.push("rdi"); // saved home register
        self.depth += 8;
        self.assembler.sub_rsp(32);
        self.depth += 32;
        // Stack slots: +0 K'.ptr, +8 inner_buf, +16 inner_digest, +24 outer_buf,
        // +32 saved rdi, +40 msg.len, +48 msg.ptr, +56 key.len, +64 key.ptr.
        self.assembler.mov_imm32("rcx", block_len);
        self.emit_arena_bump();
        self.assembler.mov_store_rsp_disp(0, "rax");
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rax");
        self.assembler.mov_imm32("rcx", block_len);
        self.assembler.rep_stosb();
        self.assembler.mov_load_rsp_disp(56, "r9");
        self.assembler.mov_load_rsp_disp(64, "r8");
        let key_ready = self.fresh("hmac.kr");
        self.assembler.cmp_imm("r9", block_len);
        self.assembler.jcc("be", &key_ready);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.mov_reg_reg("rdx", "r9");
        match digest {
            HmacDigest::Sha1 => self.emit_sha1_core(false),
            HmacDigest::Sha256 => self.emit_sha256_core(false, false),
            HmacDigest::Sha384 => self.emit_sha512_core(false, Sha512Variant::Sha384),
            HmacDigest::Sha512 => self.emit_sha512_core(false, Sha512Variant::Sha512),
        }
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.label(&key_ready);
        self.assembler.mov_reg_reg("rsi", "r8");
        self.assembler.mov_load_rsp_disp(0, "rdi");
        self.assembler.mov_reg_reg("rcx", "r9");
        self.assembler.rep_movsb();
        self.assembler.mov_load_rsp_disp(40, "rcx");
        self.assembler.add_imm("rcx", block_len);
        self.emit_arena_bump();
        self.assembler.mov_store_rsp_disp(8, "rax");
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.mov_load_rsp_disp(0, "r8");
        self.assembler.mov_imm32("rsi", block_len);
        let ipad_loop = self.fresh("hmac.ip");
        self.assembler.label(&ipad_loop);
        self.assembler.movzx_load8("rcx", "r8");
        self.assembler.arith_imm(6, "rcx", 0x36);
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.add_imm("r8", 1);
        self.assembler.add_imm("rdi", 1);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.jcc("nz", &ipad_loop);
        self.assembler.mov_load_rsp_disp(48, "rsi");
        self.assembler.mov_load_rsp_disp(8, "rdi");
        self.assembler.add_imm("rdi", block_len);
        self.assembler.mov_load_rsp_disp(40, "rcx");
        self.assembler.rep_movsb();
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.mov_load_rsp_disp(40, "rdx");
        self.assembler.add_imm("rdx", block_len);
        match digest {
            HmacDigest::Sha1 => self.emit_sha1_core(false),
            HmacDigest::Sha256 => self.emit_sha256_core(false, false),
            HmacDigest::Sha384 => self.emit_sha512_core(false, Sha512Variant::Sha384),
            HmacDigest::Sha512 => self.emit_sha512_core(false, Sha512Variant::Sha512),
        }
        self.assembler.mov_store_rsp_disp(16, "rax");
        self.assembler.mov_imm32("rcx", block_len + digest_len);
        self.emit_arena_bump();
        self.assembler.mov_store_rsp_disp(24, "rax");
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.mov_load_rsp_disp(0, "r8");
        self.assembler.mov_imm32("rsi", block_len);
        let opad_loop = self.fresh("hmac.op");
        self.assembler.label(&opad_loop);
        self.assembler.movzx_load8("rcx", "r8");
        self.assembler.arith_imm(6, "rcx", 0x5C);
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.add_imm("r8", 1);
        self.assembler.add_imm("rdi", 1);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.jcc("nz", &opad_loop);
        self.assembler.mov_load_rsp_disp(16, "rsi");
        self.assembler.mov_load_rsp_disp(24, "rdi");
        self.assembler.add_imm("rdi", block_len);
        self.assembler.mov_imm32("rcx", digest_len);
        self.assembler.rep_movsb();
        self.assembler.mov_load_rsp_disp(24, "rax");
        self.assembler.mov_imm32("rdx", block_len + digest_len);
        match digest {
            HmacDigest::Sha1 => self.emit_sha1_core(hex),
            HmacDigest::Sha256 => self.emit_sha256_core(hex, false),
            HmacDigest::Sha384 => self.emit_sha512_core(hex, Sha512Variant::Sha384),
            HmacDigest::Sha512 => self.emit_sha512_core(hex, Sha512Variant::Sha512),
        }
        self.assembler.add_rsp(32);
        self.depth -= 32;
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.add_rsp(32);
        self.depth -= 32;
    }

    fn emit_bytes_pad(&mut self, arguments: &[Expr], homes: &[(i64, &str)], left: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax"); // width
        self.depth += 8;
        self.emit_expression(&arguments[2], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // fill
        self.assembler.pop("rcx"); // width
        self.assembler.pop("rdx"); // s.len
        self.assembler.pop("rax"); // s.ptr
        self.depth -= 24;
        let done = self.fresh("bpad.done");
        self.assembler.cmp_reg_reg("rdx", "rcx");
        self.assembler.jcc("ge", &done);
        self.assembler.push("rax"); // [rsp+24] s.ptr
        self.assembler.push("rdx"); // [rsp+16] s.len
        self.assembler.push("rcx"); // [rsp+8]  width
        self.assembler.push("r8");  // [rsp+0]  fill
        self.depth += 32;
        self.emit_arena_bump(); // rcx = width, returns rax = dst
        self.assembler.push("rdi");
        self.depth += 8;
        // Stack: [rsp+0]=rdi, [rsp+8]=fill, [rsp+16]=width, [rsp+24]=s.len, [rsp+32]=s.ptr
        self.assembler.mov_reg_reg("r8", "rax");  // save dst
        self.assembler.mov_reg_reg("rdi", "rax"); // cursor
        self.assembler.mov_load_rsp_disp(16, "r9");
        self.assembler.mov_load_rsp_disp(24, "rcx");
        self.assembler.binary(0x29, "r9", "rcx"); // pad_len = width - s.len
        if left {
            self.assembler.mov_load_rsp_disp(8, "rax");
            self.assembler.mov_reg_reg("rcx", "r9");
            self.assembler.rep_stosb();
            self.assembler.mov_load_rsp_disp(32, "rsi");
            self.assembler.mov_load_rsp_disp(24, "rcx");
            self.assembler.rep_movsb();
        } else {
            self.assembler.mov_load_rsp_disp(32, "rsi");
            self.assembler.mov_load_rsp_disp(24, "rcx");
            self.assembler.rep_movsb();
            self.assembler.mov_load_rsp_disp(8, "rax");
            self.assembler.mov_reg_reg("rcx", "r9");
            self.assembler.rep_stosb();
        }
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.mov_load_rsp_disp(16, "rdx");
        self.assembler.pop("rdi");
        self.assembler.add_rsp(32);
        self.depth -= 40;
        self.assembler.label(&done);
    }

    /// `bytes_center(s, width, fill) -> []u8`: centers `s` in an arena buffer of
    /// `width` bytes padded with `fill` (extra byte goes on the right when the
    /// padding is odd); when `s.len >= width` returns `s` unchanged without
    /// allocating (ADR-715).
    fn emit_bytes_center(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax"); // width
        self.depth += 8;
        self.emit_expression(&arguments[2], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // fill
        self.assembler.pop("rcx"); // width
        self.assembler.pop("rdx"); // s.len
        self.assembler.pop("rax"); // s.ptr
        self.depth -= 24;
        let done = self.fresh("bctr.done");
        self.assembler.cmp_reg_reg("rdx", "rcx");
        self.assembler.jcc("ge", &done);
        self.assembler.push("rax"); // [rsp+24] s.ptr
        self.assembler.push("rdx"); // [rsp+16] s.len
        self.assembler.push("rcx"); // [rsp+8]  width
        self.assembler.push("r8");  // [rsp+0]  fill
        self.depth += 32;
        self.emit_arena_bump(); // rcx = width, returns rax = dst
        self.assembler.push("rdi");
        self.depth += 8;
        // Stack: [rsp+0]=rdi, [rsp+8]=fill, [rsp+16]=width, [rsp+24]=s.len, [rsp+32]=s.ptr
        self.assembler.mov_reg_reg("r9", "rax");  // save dst
        self.assembler.mov_reg_reg("rdi", "rax"); // cursor
        // pad_len = width - s.len; left = pad_len >> 1; right = pad_len - left
        self.assembler.mov_load_rsp_disp(16, "rax"); // width
        self.assembler.mov_load_rsp_disp(24, "rcx"); // s.len
        self.assembler.binary(0x29, "rax", "rcx");   // rax = pad_len
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.shift_imm(5, "rcx", 1);       // rcx = left
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.binary(0x29, "r8", "rcx");    // r8 = right
        self.assembler.mov_load_rsp_disp(8, "rax");  // fill byte in al
        self.assembler.rep_stosb();                  // left fill
        self.assembler.mov_load_rsp_disp(32, "rsi"); // s.ptr
        self.assembler.mov_load_rsp_disp(24, "rcx"); // s.len
        self.assembler.rep_movsb();                  // s
        self.assembler.mov_load_rsp_disp(8, "rax");  // fill
        self.assembler.mov_reg_reg("rcx", "r8");     // right
        self.assembler.rep_stosb();                  // right fill
        self.assembler.mov_reg_reg("rax", "r9");     // dst
        self.assembler.mov_load_rsp_disp(16, "rdx"); // width
        self.assembler.pop("rdi");
        self.assembler.add_rsp(32);
        self.depth -= 40;
        self.assembler.label(&done);
    }

    fn emit_buf_push_f64(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_float_expr(&arguments[1], homes);
        self.assembler.movq_to_reg("rax", "xmm0");
        self.assembler.push("rax"); // x_bits
        self.depth += 8;
        self.emit_expression(&arguments[2], homes); // prec
        let prec_lo = self.fresh("bf64.plo");
        let prec_hi = self.fresh("bf64.phi");
        self.assembler.test("rax");
        self.assembler.jcc("ns", &prec_lo);
        self.assembler.xor_zero("rax");
        self.assembler.label(&prec_lo);
        self.assembler.cmp_imm("rax", 15);
        self.assembler.jcc("le", &prec_hi);
        self.assembler.mov_imm32("rax", 15);
        self.assembler.label(&prec_hi);
        self.assembler.pop("r8"); // x_bits
        self.depth -= 8;
        // Stack scratch: 96 bytes:
        // [rsp+0..64] = formatted ASCII bytes (forward cursor in rdi)
        // [rsp+64] = prec, [rsp+72] = scale, [rsp+80] = frac_part, [rsp+88] = saved rdi
        self.assembler.sub_rsp(96);
        self.depth += 96;
        self.assembler.mov_store_rsp_disp(64, "rax"); // prec
        self.assembler.mov_store_rsp_disp(88, "rdi"); // save rdi
        self.assembler.mov_reg_reg("rdi", "rsp");     // write cursor
        let is_nan = self.fresh("bf64.nan");
        let is_inf = self.fresh("bf64.inf");
        let inf_pos = self.fresh("bf64.infp");
        let fin_pos = self.fresh("bf64.finp");
        let scale_loop = self.fresh("bf64.scl");
        let scale_done = self.fresh("bf64.scld");
        let int_loop = self.fresh("bf64.intl");
        let frac_loop = self.fresh("bf64.frcl");
        let append = self.fresh("bf64.app");
        // abs_bits = x_bits & 0x7FFF_FFFF_FFFF_FFFF
        self.assembler.mov_imm64("rcx", 0x7FFF_FFFF_FFFF_FFFF);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.binary(0x21, "rax", "rcx"); // rax = abs_bits
        self.assembler.mov_imm64("rdx", 0x7FF0_0000_0000_0000);
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("a", &is_nan);
        self.assembler.jcc("e", &is_inf);
        // Finite value
        self.assembler.test("r8");
        self.assembler.jcc("ns", &fin_pos);
        self.assembler.mov_imm32("rcx", 45); // '-'
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.label(&fin_pos);
        self.assembler.movq_from_reg("xmm0", "rax"); // |x|
        // scale = 10^prec
        self.assembler.mov_imm32("r9", 1);
        self.assembler.mov_load_rsp_disp(64, "rcx");
        self.assembler.label(&scale_loop);
        self.assembler.test("rcx");
        self.assembler.jcc("z", &scale_done);
        self.assembler.imul_imm("r9", "r9", 10);
        self.assembler.sub_imm("rcx", 1);
        self.assembler.jmp(&scale_loop);
        self.assembler.label(&scale_done);
        self.assembler.mov_store_rsp_disp(72, "r9");
        self.assembler.cvtsi2sd("xmm1", "r9");
        self.assembler.arithsd(0x59, "xmm0", "xmm1"); // |x| * scale
        self.assembler.roundsd("xmm0", "xmm0", 0);    // round to nearest
        self.assembler.cvttsd2si("rax", "xmm0");      // scaled_int
        self.assembler.xor_zero("rdx");
        self.assembler.divide("r9", false);           // rax = int_part, rdx = frac_part
        self.assembler.mov_store_rsp_disp(80, "rdx"); // save frac_part
        // Format int_part backwards at [rsp+63] then copy forward to rdi
        self.assembler.mov_reg_reg("rsi", "rsp");
        self.assembler.add_imm("rsi", 64);
        self.assembler.mov_imm32("rcx", 10);
        self.assembler.label(&int_loop);
        self.assembler.xor_zero("rdx");
        self.assembler.divide("rcx", false);
        self.assembler.add_imm("rdx", 48);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.mov_store8("rsi", 0, "rdx");
        self.assembler.test("rax");
        self.assembler.jcc("nz", &int_loop);
        self.assembler.mov_reg_reg("rcx", "rsp");
        self.assembler.add_imm("rcx", 64);
        self.assembler.binary(0x29, "rcx", "rsi");
        self.assembler.rep_movsb();
        // Fractional part if prec > 0
        self.assembler.mov_load_rsp_disp(64, "r8"); // prec
        self.assembler.test("r8");
        self.assembler.jcc("z", &append);
        self.assembler.mov_imm32("rcx", 46); // '.'
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.add_imm("rdi", 1);
        // Write prec digits from right to left at [rdi .. rdi + prec]
        self.assembler.lea_scale("rsi", "rdi", "r8", 0, 0); // end of frac digits
        self.assembler.mov_reg_reg("rdi", "rsi");           // advance cursor to end
        self.assembler.mov_load_rsp_disp(80, "rax");        // frac_part
        self.assembler.mov_imm32("rcx", 10);
        self.assembler.label(&frac_loop);
        self.assembler.xor_zero("rdx");
        self.assembler.divide("rcx", false);
        self.assembler.add_imm("rdx", 48);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.mov_store8("rsi", 0, "rdx");
        self.assembler.sub_imm("r8", 1);
        self.assembler.jcc("nz", &frac_loop);
        self.assembler.jmp(&append);
        // "nan"
        self.assembler.label(&is_nan);
        self.assembler.mov_imm32("rcx", 110); // 'n'
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.mov_imm32("rcx", 97);  // 'a'
        self.assembler.mov_store8("rdi", 1, "rcx");
        self.assembler.mov_imm32("rcx", 110); // 'n'
        self.assembler.mov_store8("rdi", 2, "rcx");
        self.assembler.add_imm("rdi", 3);
        self.assembler.jmp(&append);
        // "[-]inf"
        self.assembler.label(&is_inf);
        self.assembler.test("r8");
        self.assembler.jcc("ns", &inf_pos);
        self.assembler.mov_imm32("rcx", 45);
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.label(&inf_pos);
        self.assembler.mov_imm32("rcx", 105); // 'i'
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.mov_imm32("rcx", 110); // 'n'
        self.assembler.mov_store8("rdi", 1, "rcx");
        self.assembler.mov_imm32("rcx", 102); // 'f'
        self.assembler.mov_store8("rdi", 2, "rcx");
        self.assembler.add_imm("rdi", 3);
        // Append [rsp .. rdi] to Buf at slot
        self.assembler.label(&append);
        self.assembler.mov_reg_reg("rcx", "rdi");
        self.assembler.binary(0x29, "rcx", "rsp"); // len = rdi - rsp
        self.assembler.mov_load_rsp_disp(88, "rdi"); // restore rdi before load_slot/call
        self.assembler.mov_reg_reg("rsi", "rsp");
        self.assembler.push("rsi"); // [rsp+8] = ptr
        self.assembler.push("rcx"); // [rsp+0] = len
        self.depth += 16;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.mov_load_rsp("r9");
        self.assembler.binary(0x01, "r9", "rdx");
        let enough = self.fresh("bf64.enough");
        self.assembler.cmp_reg_reg("r8", "r9");
        self.assembler.jcc("ae", &enough);
        let pad = if self.depth % 16 != 0 { 8 } else { 0 };
        if pad > 0 {
            self.assembler.sub_rsp(pad);
        }
        self.assembler.call(crate::runtime::BUF_ENSURE_LABEL);
        if pad > 0 {
            self.assembler.add_rsp(pad);
        }
        self.assembler.label(&enough);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.lea_scale("rdi", "rax", "rdx", 0, 0);
        self.assembler.mov_load_rsp_disp(16, "rsi");
        self.assembler.mov_load_rsp_disp(8, "rcx");
        self.assembler.rep_movsb();
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.mov_load_rsp("rcx");
        self.assembler.binary(0x01, "rdx", "rcx");
        self.assembler.add_rsp(112);
        self.depth -= 112;
    }

    fn emit_hex_encode(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let done = self.fresh("hexe.done");
        let loop_lbl = self.fresh("hexe.loop");
        let hi_dig = self.fresh("hexe.hi");
        let lo_dig = self.fresh("hexe.lo");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &done);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.assembler.lea_scale("rcx", "rdx", "rdx", 0, 0);
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9"); // s.len
        self.assembler.pop("r8"); // s.ptr
        self.depth -= 16;
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        let fin = self.fresh("hexe.fin");
        self.assembler.jcc("ae", &fin);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.shift_imm(5, "rcx", 4); // hi = b >> 4
        self.assembler.cmp_imm("rcx", 10);
        self.assembler.jcc("b", &hi_dig);
        self.assembler.add_imm("rcx", 39); // 'a' - '0' - 10
        self.assembler.label(&hi_dig);
        self.assembler.add_imm("rcx", 48);
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.mov_imm32("rcx", 15);
        self.assembler.binary(0x21, "rcx", "rdx"); // lo = b & 15
        self.assembler.cmp_imm("rcx", 10);
        self.assembler.jcc("b", &lo_dig);
        self.assembler.add_imm("rcx", 39);
        self.assembler.label(&lo_dig);
        self.assembler.add_imm("rcx", 48);
        self.assembler.mov_store8("rdi", 1, "rcx");
        self.assembler.add_imm("rdi", 2);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&fin);
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.lea_scale("rdx", "r9", "r9", 0, 0);
        self.assembler.label(&done);
    }

    fn emit_hex_nibble(&mut self, dst: &str, src: &str, bad: &str) {
        let dig = self.fresh("hnib.dig");
        let letter = self.fresh("hnib.let");
        self.assembler.mov_reg_reg(dst, src);
        self.assembler.sub_imm(dst, 48); // '0'
        self.assembler.cmp_imm(dst, 9);
        self.assembler.jcc("be", &dig);
        self.assembler.mov_reg_reg(dst, src);
        self.assembler.sub_imm(dst, 97); // 'a'
        self.assembler.cmp_imm(dst, 5);
        self.assembler.jcc("be", &letter);
        self.assembler.mov_reg_reg(dst, src);
        self.assembler.sub_imm(dst, 65); // 'A'
        self.assembler.cmp_imm(dst, 5);
        self.assembler.jcc("a", bad);
        self.assembler.label(&letter);
        self.assembler.add_imm(dst, 10);
        self.assembler.label(&dig);
    }

    fn emit_hex_decode(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let empty = self.fresh("hexd.empty");
        let loop_lbl = self.fresh("hexd.loop");
        let fin = self.fresh("hexd.fin");
        let bad = self.fresh("hexd.bad");
        let done = self.fresh("hexd.done");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &empty);
        self.assembler.test_imm("rdx", 1);
        self.assembler.jcc("nz", &empty);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.shift_imm(5, "rcx", 1); // out_len = s.len / 2
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9"); // s.len
        self.assembler.pop("r8"); // s.ptr
        self.depth -= 16;
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &fin);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.emit_hex_nibble("rcx", "rdx", &bad);
        self.assembler.shift_imm(4, "rcx", 4);
        self.assembler.push("rcx"); // hi << 4
        self.assembler.add_imm("rsi", 1);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        let bad_pop = self.fresh("hexd.badp");
        self.emit_hex_nibble("rcx", "rdx", &bad_pop);
        self.assembler.pop("rdx"); // hi << 4
        self.assembler.binary(0x09, "rdx", "rcx");
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&bad_pop);
        self.assembler.add_rsp(8);
        self.assembler.label(&bad);
        self.assembler.pop("rdi");
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&fin);
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.shift_imm(5, "rdx", 1);
        self.assembler.label(&done);
    }

    /// `base64_encode`, `base64url_encode`, and `base64url_encode_unpadded`
    /// (ADR-711): `url` selects the RFC 4648 section 5 alphabet (`-`, `_`),
    /// `pad` controls whether `=` padding is written.
    fn emit_base64_encode(&mut self, arguments: &[Expr], homes: &[(i64, &str)], url: bool, pad: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let alphabet = if url {
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
        } else {
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        };
        let alpha = self.bytes_label(alphabet);
        let done = self.fresh("b64e.done");
        let loop_lbl = self.fresh("b64e.loop");
        let fin = self.fresh("b64e.fin");
        let no_b1 = self.fresh("b64e.nb1");
        let no_b2 = self.fresh("b64e.nb2");
        let pad2 = self.fresh("b64e.p2");
        let set2 = self.fresh("b64e.s2");
        let pad3 = self.fresh("b64e.p3");
        let set3 = self.fresh("b64e.s3");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &done);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.add_imm("rax", 2);
        self.assembler.xor_zero("rdx");
        self.assembler.mov_imm32("rcx", 3);
        self.assembler.divide("rcx", false);
        self.assembler.shift_imm(4, "rax", 2); // out_len = ((len + 2) / 3) * 4
        self.assembler.push("rax"); // [rsp+0]=out_len, [rsp+8]=s.len, [rsp+16]=s.ptr
        self.depth += 8;
        self.assembler.mov_reg_reg("rcx", "rax");
        self.emit_arena_bump(); // rax = dst
        self.assembler.push("rdi");
        self.assembler.push("rax");
        self.depth += 16;
        // Stack: [rsp+0]=dst, [rsp+8]=rdi, [rsp+16]=out_len, [rsp+24]=s.len, [rsp+32]=s.ptr
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.mov_load_rsp_disp(32, "r8");
        self.assembler.mov_load_rsp_disp(24, "r9");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &fin);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.shift_imm(4, "rcx", 16); // b0 << 16
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.binary(0x29, "rdx", "rsi"); // rem = s.len - i
        self.assembler.cmp_imm("rdx", 2);
        self.assembler.jcc("b", &no_b1);
        self.assembler.lea_imm("rax", "rsi", 1);
        self.assembler.movzx_load8_sib("rax", "r8", "rax");
        self.assembler.shift_imm(4, "rax", 8);
        self.assembler.binary(0x09, "rcx", "rax");
        self.assembler.label(&no_b1);
        self.assembler.cmp_imm("rdx", 3);
        self.assembler.jcc("b", &no_b2);
        self.assembler.lea_imm("rax", "rsi", 2);
        self.assembler.movzx_load8_sib("rax", "r8", "rax");
        self.assembler.binary(0x09, "rcx", "rax");
        self.assembler.label(&no_b2);
        self.assembler.push("rdx"); // save rem
        self.assembler.lea_rip("rax", &alpha);
        // out[0]
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.shift_imm(5, "rdx", 18);
        self.assembler.mov_imm32("r8", 63);
        self.assembler.binary(0x21, "rdx", "r8");
        self.assembler.movzx_load8_sib("rdx", "rax", "rdx");
        self.assembler.mov_store8("rdi", 0, "rdx");
        // out[1]
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.shift_imm(5, "rdx", 12);
        self.assembler.binary(0x21, "rdx", "r8");
        self.assembler.movzx_load8_sib("rdx", "rax", "rdx");
        self.assembler.mov_store8("rdi", 1, "rdx");
        // out[2]
        self.assembler.mov_load_rsp("rdx"); // rem
        self.assembler.cmp_imm("rdx", 2);
        self.assembler.jcc("b", &pad2);
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.shift_imm(5, "rdx", 6);
        self.assembler.binary(0x21, "rdx", "r8");
        self.assembler.movzx_load8_sib("rdx", "rax", "rdx");
        self.assembler.mov_store8("rdi", 2, "rdx");
        self.assembler.jmp(&set2);
        self.assembler.label(&pad2);
        if pad {
            self.assembler.mov_imm32("rdx", 61); // '='
            self.assembler.mov_store8("rdi", 2, "rdx");
        } else {
            self.assembler.pop("rdx"); // rem == 1: two-char tail ends the group
            self.assembler.add_imm("rdi", 2);
            self.assembler.jmp(&fin);
        }
        self.assembler.label(&set2);
        // out[3]
        self.assembler.pop("rdx"); // rem
        self.assembler.cmp_imm("rdx", 3);
        self.assembler.jcc("b", &pad3);
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.binary(0x21, "rdx", "r8");
        self.assembler.movzx_load8_sib("rdx", "rax", "rdx");
        self.assembler.mov_store8("rdi", 3, "rdx");
        self.assembler.jmp(&set3);
        self.assembler.label(&pad3);
        if pad {
            self.assembler.mov_imm32("rdx", 61); // '='
            self.assembler.mov_store8("rdi", 3, "rdx");
        } else {
            self.assembler.add_imm("rdi", 3);
            self.assembler.jmp(&fin);
        }
        self.assembler.label(&set3);
        self.assembler.mov_load_rsp_disp(32, "r8"); // restore s.ptr
        self.assembler.add_imm("rdi", 4);
        self.assembler.add_imm("rsi", 3);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&fin);
        // Stack: [rsp+0]=dst, [rsp+8]=rdi, [rsp+16]=out_len, [rsp+24]=s.len, [rsp+32]=s.ptr
        if pad {
            self.assembler.pop("rax"); // dst
            self.assembler.pop("rdi");
            self.assembler.pop("rdx"); // out_len
            self.assembler.add_rsp(16);
        } else {
            self.assembler.mov_reg_reg("rcx", "rdi"); // end cursor before restoring rdi
            self.assembler.pop("rax"); // dst
            self.assembler.pop("rdi");
            self.assembler.add_rsp(8); // discard reserved out_len
            self.assembler.mov_reg_reg("rdx", "rcx");
            self.assembler.binary(0x29, "rdx", "rax");
            self.assembler.add_rsp(16);
        }
        self.depth -= 40;
        self.assembler.label(&done);
    }

    fn emit_b64_val(&mut self, dst: &str, src: &str, bad: &str, url: bool) {
        let ok = self.fresh("b64v.ok");
        let chk_dig = self.fresh("b64v.dig");
        let chk_plus = self.fresh("b64v.pl");
        let chk_sl = self.fresh("b64v.sl");
        self.assembler.mov_reg_reg(dst, src);
        self.assembler.sub_imm(dst, 65); // 'A'
        self.assembler.cmp_imm(dst, 25);
        self.assembler.jcc("be", &ok);
        self.assembler.mov_reg_reg(dst, src);
        self.assembler.sub_imm(dst, 97); // 'a'
        self.assembler.cmp_imm(dst, 25);
        self.assembler.jcc("a", &chk_dig);
        self.assembler.add_imm(dst, 26);
        self.assembler.jmp(&ok);
        self.assembler.label(&chk_dig);
        self.assembler.mov_reg_reg(dst, src);
        self.assembler.sub_imm(dst, 48); // '0'
        self.assembler.cmp_imm(dst, 9);
        self.assembler.jcc("a", &chk_plus);
        self.assembler.add_imm(dst, 52);
        self.assembler.jmp(&ok);
        self.assembler.label(&chk_plus);
        if url {
            self.assembler.cmp_imm(src, 45); // '-'
            self.assembler.jcc("ne", &chk_sl);
            self.assembler.mov_imm32(dst, 62);
            self.assembler.jmp(&ok);
            self.assembler.label(&chk_sl);
            self.assembler.cmp_imm(src, 95); // '_'
            self.assembler.jcc("ne", bad);
            self.assembler.mov_imm32(dst, 63);
        } else {
            self.assembler.cmp_imm(src, 43); // '+'
            self.assembler.jcc("ne", &chk_sl);
            self.assembler.mov_imm32(dst, 62);
            self.assembler.jmp(&ok);
            self.assembler.label(&chk_sl);
            self.assembler.cmp_imm(src, 47); // '/'
            self.assembler.jcc("ne", bad);
            self.assembler.mov_imm32(dst, 63);
        }
        self.assembler.label(&ok);
    }

    /// `base64_decode` (standard alphabet) and `base64url_decode` (RFC 4648
    /// section 5 alphabet; also accepts unpadded 2/3-char tails) (ADR-711).
    fn emit_base64_decode(&mut self, arguments: &[Expr], homes: &[(i64, &str)], url: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let empty = self.fresh("b64d.empty");
        let loop_lbl = self.fresh("b64d.loop");
        let c2_real = self.fresh("b64d.c2r");
        let c3_real = self.fresh("b64d.c3r");
        let fin = self.fresh("b64d.fin");
        let bad = self.fresh("b64d.bad");
        let done = self.fresh("b64d.done");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &empty);
        if url {
            self.assembler.mov_reg_reg("rcx", "rdx");
            self.assembler.mov_imm32("r8", 3);
            self.assembler.binary(0x21, "rcx", "r8");
            self.assembler.cmp_imm("rcx", 1);
            self.assembler.jcc("e", &empty);
        } else {
            self.assembler.test_imm("rdx", 3);
            self.assembler.jcc("nz", &empty);
        }
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        // Max out_len = ceil(s.len / 4) * 3 (unpadded url tails round up)
        self.assembler.lea_imm("rcx", "rdx", 3);
        self.assembler.shift_imm(5, "rcx", 2);
        self.assembler.imul_imm("rcx", "rcx", 3);
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9"); // s.len
        self.assembler.pop("r8"); // s.ptr
        self.depth -= 16;
        self.assembler.push("rdi");
        self.assembler.push("rax"); // [rsp+0]=dst, [rsp+8]=rdi
        self.depth += 16;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rsi");
        let bad_p = self.fresh("b64d.badp");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &fin);
        if url {
            // Unpadded tails: remaining 2 chars -> 1 byte, 3 chars -> 2 bytes.
            let tail2 = self.fresh("b64d.t2");
            let tail3 = self.fresh("b64d.t3");
            let full = self.fresh("b64d.full");
            self.assembler.mov_reg_reg("rdx", "r9");
            self.assembler.binary(0x29, "rdx", "rsi");
            self.assembler.cmp_imm("rdx", 4);
            self.assembler.jcc("ae", &full);
            // c0
            self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
            self.emit_b64_val("rcx", "rdx", &bad, url);
            self.assembler.shift_imm(4, "rcx", 18);
            self.assembler.push("rcx"); // acc
            // c1
            self.assembler.lea_imm("rax", "rsi", 1);
            self.assembler.movzx_load8_sib("rdx", "r8", "rax");
            self.emit_b64_val("rcx", "rdx", &bad_p, url);
            self.assembler.shift_imm(4, "rcx", 12);
            self.assembler.pop("rax");
            self.assembler.binary(0x09, "rax", "rcx");
            self.assembler.push("rax");
            self.assembler.mov_reg_reg("rdx", "r9");
            self.assembler.binary(0x29, "rdx", "rsi");
            self.assembler.cmp_imm("rdx", 2);
            self.assembler.jcc("e", &tail2);
            // rem == 3: c2
            self.assembler.lea_imm("rax", "rsi", 2);
            self.assembler.movzx_load8_sib("rdx", "r8", "rax");
            self.emit_b64_val("rcx", "rdx", &bad_p, url);
            self.assembler.shift_imm(4, "rcx", 6);
            self.assembler.pop("rax");
            self.assembler.binary(0x09, "rax", "rcx");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.shift_imm(5, "rdx", 16);
            self.assembler.mov_store8("rdi", 0, "rdx");
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.shift_imm(5, "rdx", 8);
            self.assembler.mov_store8("rdi", 1, "rdx");
            self.assembler.add_imm("rdi", 2);
            self.assembler.jmp(&fin);
            self.assembler.label(&tail2);
            self.assembler.pop("rax");
            self.assembler.shift_imm(5, "rax", 16);
            self.assembler.mov_store8("rdi", 0, "rax");
            self.assembler.add_imm("rdi", 1);
            self.assembler.jmp(&fin);
            self.assembler.label(&full);
        }
        // c0
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.emit_b64_val("rcx", "rdx", &bad, url);
        self.assembler.shift_imm(4, "rcx", 18);
        self.assembler.push("rcx"); // acc
        // c1
        self.assembler.lea_imm("rax", "rsi", 1);
        self.assembler.movzx_load8_sib("rdx", "r8", "rax");
        self.emit_b64_val("rcx", "rdx", &bad_p, url);
        self.assembler.shift_imm(4, "rcx", 12);
        self.assembler.pop("rax");
        self.assembler.binary(0x09, "rax", "rcx");
        self.assembler.push("rax"); // acc = (c0<<18)|(c1<<12)
        // c2
        self.assembler.lea_imm("rax", "rsi", 2);
        self.assembler.movzx_load8_sib("rdx", "r8", "rax");
        self.assembler.cmp_imm("rdx", 61); // '='
        self.assembler.jcc("ne", &c2_real);
        // Must be last group and s[i+3] == '='
        self.assembler.lea_imm("rax", "rsi", 4);
        self.assembler.cmp_reg_reg("rax", "r9");
        self.assembler.jcc("ne", &bad_p);
        self.assembler.lea_imm("rax", "rsi", 3);
        self.assembler.movzx_load8_sib("rdx", "r8", "rax");
        self.assembler.cmp_imm("rdx", 61);
        self.assembler.jcc("ne", &bad_p);
        self.assembler.pop("rax");
        self.assembler.shift_imm(5, "rax", 16);
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&fin);
        self.assembler.label(&c2_real);
        self.emit_b64_val("rcx", "rdx", &bad_p, url);
        self.assembler.shift_imm(4, "rcx", 6);
        self.assembler.pop("rax");
        self.assembler.binary(0x09, "rax", "rcx");
        self.assembler.push("rax");
        // c3
        self.assembler.lea_imm("rax", "rsi", 3);
        self.assembler.movzx_load8_sib("rdx", "r8", "rax");
        self.assembler.cmp_imm("rdx", 61); // '='
        self.assembler.jcc("ne", &c3_real);
        self.assembler.lea_imm("rax", "rsi", 4);
        self.assembler.cmp_reg_reg("rax", "r9");
        self.assembler.jcc("ne", &bad_p);
        self.assembler.pop("rax");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rdx", 16);
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.shift_imm(5, "rax", 8);
        self.assembler.mov_store8("rdi", 1, "rax");
        self.assembler.add_imm("rdi", 2);
        self.assembler.jmp(&fin);
        self.assembler.label(&c3_real);
        self.emit_b64_val("rcx", "rdx", &bad_p, url);
        self.assembler.pop("rax");
        self.assembler.binary(0x09, "rax", "rcx");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rdx", 16);
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rdx", 8);
        self.assembler.mov_store8("rdi", 1, "rdx");
        self.assembler.mov_store8("rdi", 2, "rax");
        self.assembler.add_imm("rdi", 3);
        self.assembler.add_imm("rsi", 4);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&bad_p);
        self.assembler.add_rsp(8);
        self.assembler.label(&bad);
        self.assembler.add_rsp(8);
        self.assembler.pop("rdi");
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&fin);
        self.assembler.pop("rax"); // dst
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.binary(0x29, "rdx", "rax"); // actual written length
        self.assembler.pop("rdi");
        self.depth -= 16;
        self.assembler.label(&done);
    }

    fn emit_path_join(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // a.ptr
        self.assembler.push("rdx"); // a.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // b.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // b.len
        self.assembler.pop("rdx"); // a.len
        self.assembler.pop("rax"); // a.ptr
        self.depth -= 16;
        let ret_b = self.fresh("pjoin.retb");
        let trim_a = self.fresh("pjoin.ta");
        let trim_a_done = self.fresh("pjoin.tad");
        let trim_b = self.fresh("pjoin.tb");
        let trim_b_done = self.fresh("pjoin.tbd");
        let done = self.fresh("pjoin.done");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &ret_b);
        self.assembler.test("r9");
        self.assembler.jcc("z", &done);
        // Strip trailing '/' or '\\' from a
        self.assembler.label(&trim_a);
        self.assembler.test("rdx");
        self.assembler.jcc("z", &trim_a_done);
        self.assembler.lea_imm("rsi", "rdx", -1);
        self.assembler.movzx_load8_sib("rcx", "rax", "rsi");
        self.assembler.cmp_imm("rcx", 47); // '/'
        let a_sep = self.fresh("pjoin.asep");
        self.assembler.jcc("e", &a_sep);
        self.assembler.cmp_imm("rcx", 92); // '\\'
        self.assembler.jcc("ne", &trim_a_done);
        self.assembler.label(&a_sep);
        self.assembler.sub_imm("rdx", 1);
        self.assembler.jmp(&trim_a);
        self.assembler.label(&trim_a_done);
        // Strip leading '/' or '\\' from b
        self.assembler.label(&trim_b);
        self.assembler.test("r9");
        self.assembler.jcc("z", &trim_b_done);
        self.assembler.movzx_load8("rcx", "r8");
        self.assembler.cmp_imm("rcx", 47);
        let b_sep = self.fresh("pjoin.bsep");
        self.assembler.jcc("e", &b_sep);
        self.assembler.cmp_imm("rcx", 92);
        self.assembler.jcc("ne", &trim_b_done);
        self.assembler.label(&b_sep);
        self.assembler.add_imm("r8", 1);
        self.assembler.sub_imm("r9", 1);
        self.assembler.jmp(&trim_b);
        self.assembler.label(&trim_b_done);
        // Allocate a.len + 1 + b.len + 1 (NUL-terminated)
        self.assembler.push("rax"); // [rsp+24] a.ptr
        self.assembler.push("rdx"); // [rsp+16] a.len
        self.assembler.push("r8");  // [rsp+8]  b.ptr
        self.assembler.push("r9");  // [rsp+0]  b.len
        self.depth += 32;
        self.assembler.lea_scale("rcx", "rdx", "r9", 0, 2);
        self.emit_arena_bump(); // rax = dst
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.mov_load_rsp_disp(32, "rsi"); // a.ptr
        self.assembler.mov_load_rsp_disp(24, "rcx"); // a.len
        self.assembler.rep_movsb();
        self.assembler.mov_imm32("rcx", 47); // '/'
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.mov_load_rsp_disp(16, "rsi"); // b.ptr
        self.assembler.mov_load_rsp_disp(8, "rcx");  // b.len
        self.assembler.rep_movsb();
        self.assembler.xor_zero("rcx");
        self.assembler.mov_store8("rdi", 0, "rcx"); // NUL
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.pop("rdi");
        self.assembler.add_rsp(32);
        self.depth -= 40;
        self.assembler.jmp(&done);
        self.assembler.label(&ret_b);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.label(&done);
    }

    fn emit_path_ext(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        let loop_lbl = self.fresh("pext.loop");
        let found_dot = self.fresh("pext.dot");
        let none = self.fresh("pext.none");
        let done = self.fresh("pext.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &none);
        self.assembler.lea_imm("rsi", "r9", -1);
        self.assembler.label(&loop_lbl);
        self.assembler.test("rsi");
        self.assembler.jcc("s", &none);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.cmp_imm("rcx", 47); // '/'
        self.assembler.jcc("e", &none);
        self.assembler.cmp_imm("rcx", 92); // '\\'
        self.assembler.jcc("e", &none);
        self.assembler.cmp_imm("rcx", 46); // '.'
        self.assembler.jcc("e", &found_dot);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&found_dot);
        self.assembler.test("rsi");
        self.assembler.jcc("z", &none); // leading dot ".gitignore"
        self.assembler.lea_imm("rax", "rsi", -1);
        self.assembler.movzx_load8_sib("rcx", "r8", "rax");
        self.assembler.cmp_imm("rcx", 47);
        self.assembler.jcc("e", &none); // "dir/.env"
        self.assembler.cmp_imm("rcx", 92);
        self.assembler.jcc("e", &none);
        self.assembler.add_imm("rsi", 1);
        self.assembler.lea_scale("rax", "r8", "rsi", 0, 0);
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.binary(0x29, "rdx", "rsi");
        self.assembler.jmp(&done);
        self.assembler.label(&none);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// `path_is_absolute(path) -> 1/0`: leading `'/'` or `'\\'` (POSIX root or
    /// UNC), or `X:/` / `X:\\` drive prefix with an ASCII letter drive
    /// (ADR-711).
    fn emit_path_is_absolute(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        let yes = self.fresh("pabs.yes");
        let no = self.fresh("pabs.no");
        let upper = self.fresh("pabs.up");
        let done = self.fresh("pabs.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &no);
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.cmp_imm("rcx", 47); // '/'
        self.assembler.jcc("e", &yes);
        self.assembler.cmp_imm("rcx", 92); // '\\'
        self.assembler.jcc("e", &yes);
        self.assembler.cmp_imm("r9", 3);
        self.assembler.jcc("b", &no);
        // Drive letter: 'A'..='Z' or 'a'..='z'
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.sub_imm("rdx", 65);
        self.assembler.cmp_imm("rdx", 25);
        self.assembler.jcc("be", &upper);
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.sub_imm("rdx", 97);
        self.assembler.cmp_imm("rdx", 25);
        self.assembler.jcc("a", &no);
        self.assembler.label(&upper);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.cmp_imm("rcx", 58); // ':'
        self.assembler.jcc("ne", &no);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.cmp_imm("rcx", 47);
        self.assembler.jcc("e", &yes);
        self.assembler.cmp_imm("rcx", 92);
        self.assembler.jcc("e", &yes);
        self.assembler.label(&no);
        self.assembler.xor_zero("rax");
        self.assembler.jmp(&done);
        self.assembler.label(&yes);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.label(&done);
    }

    /// `path_normalize(path) -> []u8`: lexically normalize a path — collapse
    /// `/` and `\` separators into `/`, drop `.` segments, pop the previous
    /// segment on `..` (never above root), keep a leading `/` or `X:/` drive
    /// prefix, and return `.` for an empty relative result or the root for an
    /// absolute one (ADR-712).
    fn emit_path_normalize(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rdi");
        self.assembler.push("rax"); // src.ptr
        self.assembler.push("rdx"); // src.len
        self.depth += 24;
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.add_imm("rcx", 2);
        self.emit_arena_bump(); // rax = out_base
        self.assembler.push("rax"); // out_base
        self.assembler.push("rax"); // root_end (initially out_base = relative)
        self.depth += 16;
        // Stack: [rsp+0]=root_end, [rsp+8]=out_base, [rsp+16]=src.len,
        //        [rsp+24]=src.ptr, [rsp+32]=saved rdi
        self.assembler.mov_reg_reg("rdi", "rax"); // out cursor
        self.assembler.mov_load_rsp_disp(24, "r8"); // src.ptr
        self.assembler.mov_load_rsp_disp(16, "r9"); // src.len
        self.assembler.xor_zero("rsi"); // input cursor
        let segments = self.fresh("pn.seg");
        let check_slash = self.fresh("pn.csl");
        let drive_ok = self.fresh("pn.drv");
        let abs_done = self.fresh("pn.abs");
        let skip_sep = self.fresh("pn.skip");
        let skip_one = self.fresh("pn.one");
        let seg_begin = self.fresh("pn.begin");
        let scan = self.fresh("pn.scan");
        let scan_done = self.fresh("pn.sdone");
        let append_seg = self.fresh("pn.app");
        let append_dotdot = self.fresh("pn.adt");
        let copy_seg = self.fresh("pn.copy");
        let dotdot_root = self.fresh("pn.ddr");
        let dd_scan = self.fresh("pn.dds");
        let dd_noslash = self.fresh("pn.ddn");
        let dd_found = self.fresh("pn.ddf");
        let dd_check = self.fresh("pn.ddc");
        let dd_pop_at = self.fresh("pn.ddp");
        let pop_to_root = self.fresh("pn.ptr");
        let finish = self.fresh("pn.fin");
        let ret_out = self.fresh("pn.ret");
        let unwind = self.fresh("pn.unw");
        // Prefix: drive letter + ":/" first (len >= 3), else leading separator.
        self.assembler.cmp_imm("r9", 3);
        self.assembler.jcc("b", &check_slash);
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.mov_imm32("rax", 0x20);
        self.assembler.binary(0x09, "rcx", "rax");
        self.assembler.sub_imm("rcx", 97);
        self.assembler.cmp_imm("rcx", 25);
        self.assembler.jcc("a", &check_slash);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.cmp_imm("rcx", 58); // ':'
        self.assembler.jcc("ne", &check_slash);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.cmp_imm("rcx", 47);
        self.assembler.jcc("e", &drive_ok);
        self.assembler.cmp_imm("rcx", 92);
        self.assembler.jcc("ne", &check_slash);
        self.assembler.label(&drive_ok);
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.mov_imm32("rcx", 58);
        self.assembler.mov_store8("rdi", 1, "rcx");
        self.assembler.mov_imm32("rcx", 47);
        self.assembler.mov_store8("rdi", 2, "rcx");
        self.assembler.add_imm("rdi", 3);
        self.assembler.mov_imm32("rsi", 3);
        self.assembler.mov_store_rsp_disp(0, "rdi"); // root_end = out_base + 3
        self.assembler.jmp(&segments);
        self.assembler.label(&check_slash);
        self.assembler.test("r9");
        self.assembler.jcc("z", &segments);
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.cmp_imm("rcx", 47);
        self.assembler.jcc("e", &abs_done);
        self.assembler.cmp_imm("rcx", 92);
        self.assembler.jcc("ne", &segments);
        self.assembler.label(&abs_done);
        self.assembler.mov_imm32("rcx", 47);
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.mov_imm32("rsi", 1);
        self.assembler.mov_store_rsp_disp(0, "rdi"); // root_end = out_base + 1
        self.assembler.label(&segments);
        self.assembler.label(&skip_sep);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &finish);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.cmp_imm("rcx", 47);
        self.assembler.jcc("e", &skip_one);
        self.assembler.cmp_imm("rcx", 92);
        self.assembler.jcc("ne", &seg_begin);
        self.assembler.label(&skip_one);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&skip_sep);
        self.assembler.label(&seg_begin);
        self.assembler.mov_reg_reg("rdx", "rsi"); // seg_start
        self.assembler.label(&scan);
        self.assembler.add_imm("rsi", 1);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &scan_done);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.cmp_imm("rcx", 47);
        self.assembler.jcc("e", &scan_done);
        self.assembler.cmp_imm("rcx", 92);
        self.assembler.jcc("ne", &scan);
        self.assembler.label(&scan_done);
        self.assembler.mov_reg_reg("rcx", "rsi");
        self.assembler.binary(0x29, "rcx", "rdx"); // seg_len
        self.assembler.movzx_load8_sib("rax", "r8", "rdx");
        self.assembler.cmp_imm("rax", 46); // '.'
        self.assembler.jcc("ne", &append_seg);
        self.assembler.cmp_imm("rcx", 1);
        self.assembler.jcc("e", &skip_sep); // "."
        self.assembler.cmp_imm("rcx", 2);
        self.assembler.jcc("ne", &append_seg);
        self.assembler.lea_imm("rax", "rdx", 1);
        self.assembler.movzx_load8_sib("rax", "r8", "rax");
        self.assembler.cmp_imm("rax", 46);
        self.assembler.jcc("ne", &append_seg);
        // ".."
        self.assembler.mov_load_rsp_disp(0, "rax"); // root_end
        self.assembler.cmp_reg_reg("rdi", "rax");
        self.assembler.jcc("be", &dotdot_root);
        self.assembler.mov_load_rsp_disp(8, "rax"); // out_base
        self.assembler.mov_reg_reg("rcx", "rdi");
        self.assembler.binary(0x29, "rcx", "rax"); // out_len
        self.assembler.sub_imm("rcx", 1); // k = out_len - 1
        self.assembler.label(&dd_scan);
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.lea_scale("rax", "rax", "rcx", 0, 0); // out_base + k
        self.assembler.mov_load_rsp_disp(0, "rdx"); // root_end
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("b", &dd_noslash);
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.movzx_load8_sib("rdx", "rax", "rcx");
        self.assembler.cmp_imm("rdx", 47);
        self.assembler.jcc("e", &dd_found);
        self.assembler.sub_imm("rcx", 1);
        self.assembler.jmp(&dd_scan);
        self.assembler.label(&dd_noslash);
        // No slash beyond root: the whole output above root is one segment.
        self.assembler.mov_load_rsp_disp(0, "rdx"); // root_end
        self.assembler.mov_load_rsp_disp(8, "rax"); // out_base
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.binary(0x29, "rcx", "rax"); // rcx = root_len = last_seg_start
        self.assembler.jmp(&dd_check);
        self.assembler.label(&dd_found);
        self.assembler.mov_load_rsp_disp(8, "rax"); // out_base
        self.assembler.add_imm("rcx", 1); // last_seg_start = k + 1
        self.assembler.label(&dd_check);
        // rax = out_base, rcx = last_seg_start
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.binary(0x29, "rdx", "rax"); // out_len
        self.assembler.binary(0x29, "rdx", "rcx"); // seg_len
        self.assembler.cmp_imm("rdx", 2);
        self.assembler.jcc("ne", &dd_pop_at);
        self.assembler.movzx_load8_sib("rdx", "rax", "rcx");
        self.assembler.cmp_imm("rdx", 46);
        self.assembler.jcc("ne", &dd_pop_at);
        self.assembler.lea_imm("rdx", "rcx", 1);
        self.assembler.movzx_load8_sib("rdx", "rax", "rdx");
        self.assembler.cmp_imm("rdx", 46);
        self.assembler.jcc("e", &append_dotdot);
        self.assembler.label(&dd_pop_at);
        // rax = out_base, rcx = last_seg_start
        self.assembler.lea_scale("rdx", "rax", "rcx", 0, 0); // seg start ptr
        self.assembler.mov_load_rsp_disp(0, "rcx"); // root_end
        self.assembler.cmp_reg_reg("rdx", "rcx");
        self.assembler.jcc("be", &pop_to_root);
        self.assembler.sub_imm("rdx", 1);
        self.assembler.mov_reg_reg("rdi", "rdx");
        self.assembler.jmp(&skip_sep);
        self.assembler.label(&pop_to_root);
        self.assembler.mov_reg_reg("rdi", "rcx");
        self.assembler.jmp(&skip_sep);
        self.assembler.label(&dotdot_root);
        // absolute when root_end != out_base
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.mov_load_rsp_disp(0, "rdx");
        self.assembler.cmp_reg_reg("rdx", "rax");
        self.assembler.jcc("ne", &skip_sep);
        self.assembler.label(&append_dotdot);
        self.assembler.mov_reg_reg("rdx", "rsi");
        self.assembler.sub_imm("rdx", 2);
        self.assembler.mov_imm32("rcx", 2);
        self.assembler.label(&append_seg);
        self.assembler.mov_load_rsp_disp(0, "rax"); // root_end
        self.assembler.cmp_reg_reg("rdi", "rax");
        self.assembler.jcc("be", &copy_seg);
        self.assembler.mov_imm32("rax", 47);
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.add_imm("rdi", 1);
        self.assembler.label(&copy_seg);
        self.assembler.test("rcx");
        self.assembler.jcc("z", &skip_sep);
        self.assembler.movzx_load8_sib("rax", "r8", "rdx");
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.add_imm("rdx", 1);
        self.assembler.add_imm("rdi", 1);
        self.assembler.sub_imm("rcx", 1);
        self.assembler.jmp(&copy_seg);
        self.assembler.label(&finish);
        self.assembler.mov_load_rsp_disp(8, "rax"); // out_base
        self.assembler.mov_load_rsp_disp(0, "rcx"); // root_end
        self.assembler.cmp_reg_reg("rdi", "rcx");
        self.assembler.jcc("ne", &ret_out);
        self.assembler.cmp_reg_reg("rcx", "rax");
        self.assembler.jcc("a", &ret_out);
        self.assembler.mov_imm32("rdx", 46); // '.'
        self.assembler.mov_store8("rax", 0, "rdx");
        self.assembler.mov_imm32("rdx", 1);
        self.assembler.jmp(&unwind);
        self.assembler.label(&ret_out);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.label(&unwind);
        self.assembler.add_rsp(32);
        self.assembler.pop("rdi");
        self.depth -= 40;
    }

    fn emit_path_part(&mut self, arguments: &[Expr], homes: &[(i64, &str)], mode: u8) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        let strip = self.fresh("ppart.strip");
        let strip_hit = self.fresh("ppart.shit");
        let strip_done = self.fresh("ppart.sdone");
        let scan = self.fresh("ppart.scan");
        let found_sep = self.fresh("ppart.sep");
        let no_sep = self.fresh("ppart.nosep");
        let empty = self.fresh("ppart.empty");
        let done = self.fresh("ppart.done");
        // Strip trailing '/' or '\\'
        self.assembler.label(&strip);
        self.assembler.test("r9");
        self.assembler.jcc("z", &empty);
        self.assembler.lea_imm("rsi", "r9", -1);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.cmp_imm("rcx", 47);
        self.assembler.jcc("e", &strip_hit);
        self.assembler.cmp_imm("rcx", 92);
        self.assembler.jcc("ne", &strip_done);
        self.assembler.label(&strip_hit);
        self.assembler.sub_imm("r9", 1);
        self.assembler.jmp(&strip);
        self.assembler.label(&strip_done);
        // Find last separator in r8[0..r9]
        self.assembler.lea_imm("rsi", "r9", -1);
        self.assembler.label(&scan);
        self.assembler.test("rsi");
        self.assembler.jcc("s", &no_sep);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.cmp_imm("rcx", 47);
        self.assembler.jcc("e", &found_sep);
        self.assembler.cmp_imm("rcx", 92);
        self.assembler.jcc("e", &found_sep);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.jmp(&scan);
        if mode == 1 {
            // dirname
            self.assembler.label(&found_sep);
            self.assembler.mov_reg_reg("rax", "r8");
            self.assembler.mov_reg_reg("rdx", "rsi");
            self.assembler.jmp(&done);
            self.assembler.label(&no_sep);
            self.assembler.label(&empty);
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
            self.assembler.label(&done);
            return;
        }
        let have_base = self.fresh("ppart.base");
        self.assembler.label(&found_sep);
        self.assembler.add_imm("rsi", 1);
        self.assembler.lea_scale("rax", "r8", "rsi", 0, 0);
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.binary(0x29, "rdx", "rsi");
        self.assembler.jmp(&have_base);
        self.assembler.label(&no_sep);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.label(&have_base);
        if mode == 2 {
            // stem: strip last '.' at index > 0
            let dot_loop = self.fresh("pstem.loop");
            self.assembler.lea_imm("rsi", "rdx", -1);
            self.assembler.label(&dot_loop);
            self.assembler.cmp_imm("rsi", 1);
            self.assembler.jcc("l", &done);
            self.assembler.movzx_load8_sib("rcx", "rax", "rsi");
            self.assembler.cmp_imm("rcx", 46); // '.'
            let found_dot = self.fresh("pstem.dot");
            self.assembler.jcc("e", &found_dot);
            self.assembler.sub_imm("rsi", 1);
            self.assembler.jmp(&dot_loop);
            self.assembler.label(&found_dot);
            self.assembler.mov_reg_reg("rdx", "rsi");
        }
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    fn emit_bytes_strip_affix(&mut self, arguments: &[Expr], homes: &[(i64, &str)], is_suffix: bool, nocase: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // sub.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // sub.len
        self.assembler.pop("rdx"); // s.len
        self.assembler.pop("rax"); // s.ptr
        self.depth -= 16;
        let done = self.fresh("bstripa.done");
        let scan = self.fresh("bstripa.scan");
        let matched = self.fresh("bstripa.hit");
        self.assembler.test("r9");
        self.assembler.jcc("z", &done);
        self.assembler.cmp_reg_reg("r9", "rdx");
        self.assembler.jcc("a", &done);
        self.assembler.push("rdi");
        self.depth += 8;
        if is_suffix {
            self.assembler.mov_reg_reg("rcx", "rdx");
            self.assembler.binary(0x29, "rcx", "r9");
            self.assembler.lea_scale("rcx", "rax", "rcx", 0, 0);
        } else {
            self.assembler.mov_reg_reg("rcx", "rax");
        }
        self.assembler.xor_zero("rsi");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &matched);
        self.assembler.movzx_load8_sib("rdi", "rcx", "rsi");
        let miss = self.fresh("bstripa.miss");
        self.assembler.push("rax");
        self.assembler.movzx_load8_sib("rax", "r8", "rsi");
        if nocase {
            self.emit_ascii_fold("rdi");
            self.emit_ascii_fold("rax");
        }
        self.assembler.cmp_reg_reg("rdi", "rax");
        self.assembler.pop("rax");
        self.assembler.jcc("ne", &miss);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&matched);
        if !is_suffix {
            self.assembler.binary(0x01, "rax", "r9");
        }
        self.assembler.binary(0x29, "rdx", "r9");
        self.assembler.label(&miss);
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.label(&done);
    }

    fn emit_buf_push_repeat(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes); // byte
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_expression(&arguments[2], homes); // count
        self.assembler.mov_reg_reg("r9", "rax");
        self.assembler.pop("rsi"); // byte
        self.depth -= 8;
        let done = self.fresh("bprep.done");
        let enough = self.fresh("bprep.enough");
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.test("r9");
        self.assembler.jcc("le", &done);
        self.assembler.push("rsi"); // [rsp+8] = byte
        self.assembler.push("r9");  // [rsp+0] = count
        self.depth += 16;
        self.assembler.binary(0x01, "r9", "rdx"); // new_len = count + len
        self.assembler.cmp_reg_reg("r8", "r9");
        self.assembler.jcc("ae", &enough);
        let pad = if self.depth % 16 != 0 { 8 } else { 0 };
        if pad > 0 {
            self.assembler.sub_rsp(pad);
        }
        self.assembler.call(crate::runtime::BUF_ENSURE_LABEL);
        if pad > 0 {
            self.assembler.add_rsp(pad);
        }
        self.assembler.label(&enough);
        self.assembler.mov_reg_reg("r9", "rcx"); // save buf.ptr
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.lea_scale("rdi", "r9", "rdx", 0, 0);
        self.assembler.mov_load_rsp_disp(16, "rax"); // byte
        self.assembler.mov_load_rsp_disp(8, "rcx");  // count
        self.assembler.rep_stosb();
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.mov_reg_reg("rax", "r9"); // restore buf.ptr
        self.assembler.mov_load_rsp("rcx");      // count
        self.assembler.binary(0x01, "rdx", "rcx"); // len += count
        self.assembler.add_rsp(16);
        self.depth -= 16;
        self.assembler.label(&done);
    }

    fn emit_buf_pop(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.load_slot(slot, "rax", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        let done = self.fresh("bpop.done");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &done);
        self.assembler.sub_imm("rdx", 1);
        self.assembler.label(&done);
    }

    fn emit_buf_truncate(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.load_slot(slot, "rax", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        let non_neg = self.fresh("btrunc.nn");
        let done = self.fresh("btrunc.done");
        self.assembler.test("rcx");
        self.assembler.jcc("g", &non_neg);
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&non_neg);
        self.assembler.cmp_reg_reg("rcx", "rdx");
        self.assembler.jcc("ae", &done);
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.label(&done);
    }

    fn emit_bytes_split_part(&mut self, arguments: &[Expr], homes: &[(i64, &str)], after: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // sep.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // sep.len
        self.assembler.pop("rcx"); // s.len
        self.assembler.pop("rdx"); // s.ptr
        self.depth -= 16;
        let miss = self.fresh("bspl.miss");
        let outer = self.fresh("bspl.outer");
        let check_rest = self.fresh("bspl.rest");
        let inner = self.fresh("bspl.inner");
        let next_reload = self.fresh("bspl.nrel");
        let found = self.fresh("bspl.found");
        let not_found = self.fresh("bspl.nf");
        let done = self.fresh("bspl.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &miss);
        self.assembler.cmp_reg_reg("r9", "rcx");
        self.assembler.jcc("a", &miss);
        self.assembler.push("rdi");
        self.assembler.push("rcx"); // [rsp+16] = s.len
        self.assembler.binary(0x29, "rcx", "r9"); // max_pos = s.len - sep.len
        self.assembler.push("rcx"); // [rsp+8]  = max_pos
        self.assembler.push("r9");  // [rsp+0]  = sep.len
        self.depth += 32;
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.movzx_load8("r9", "r8");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&outer);
        self.assembler.cmp_reg_reg("rsi", "rax");
        self.assembler.jcc("a", &not_found);
        self.assembler.movzx_load8_sib("rcx", "rdx", "rsi");
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("e", &check_rest);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&check_rest);
        self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0);
        self.assembler.mov_imm32("rdi", 1);
        self.assembler.label(&inner);
        self.assembler.mov_load_rsp("r9");
        self.assembler.cmp_reg_reg("rdi", "r9");
        self.assembler.jcc("ae", &found);
        self.assembler.movzx_load8_sib("rcx", "rax", "rdi");
        self.assembler.movzx_load8_sib("r9", "r8", "rdi");
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ne", &next_reload);
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&inner);
        self.assembler.label(&next_reload);
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.movzx_load8("r9", "r8");
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&found);
        if after {
            // start = rsi + sep.len; ptr = s.ptr + start; len = s.len - start
            self.assembler.mov_load_rsp("rcx"); // sep.len
            self.assembler.binary(0x01, "rsi", "rcx"); // start
            self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0);
            self.assembler.mov_load_rsp_disp(16, "rdx"); // s.len
            self.assembler.binary(0x29, "rdx", "rsi");
        } else {
            self.assembler.mov_reg_reg("rax", "rdx"); // s.ptr
            self.assembler.mov_reg_reg("rdx", "rsi"); // pos
        }
        self.assembler.add_rsp(24);
        self.assembler.pop("rdi");
        self.depth -= 32;
        self.assembler.jmp(&done);
        self.assembler.label(&not_found);
        self.assembler.mov_load_rsp_disp(16, "rcx"); // restore s.len
        self.assembler.add_rsp(24);
        self.assembler.pop("rdi");
        self.assembler.label(&miss);
        if after {
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
        } else {
            self.assembler.mov_reg_reg("rax", "rdx");
            self.assembler.mov_reg_reg("rdx", "rcx");
        }
        self.assembler.label(&done);
    }

    fn emit_url_encode(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let done = self.fresh("urle.done");
        let loop_lbl = self.fresh("urle.loop");
        let keep = self.fresh("urle.keep");
        let chk_lo = self.fresh("urle.lo");
        let chk_dig = self.fresh("urle.dig");
        let chk_sym = self.fresh("urle.sym");
        let encode = self.fresh("urle.enc");
        let hi_dig = self.fresh("urle.hi");
        let lo_dig = self.fresh("urle.lo2");
        let next = self.fresh("urle.next");
        let fin = self.fresh("urle.fin");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &done);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.assembler.imul_imm("rcx", "rdx", 3); // worst-case 3 * s.len
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9"); // s.len
        self.assembler.pop("r8"); // s.ptr
        self.depth -= 16;
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &fin);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        // Check unreserved: A-Z, a-z, 0-9, '-', '.', '_', '~'
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.sub_imm("rcx", 65);
        self.assembler.cmp_imm("rcx", 25);
        self.assembler.jcc("be", &keep);
        self.assembler.label(&chk_lo);
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.sub_imm("rcx", 97);
        self.assembler.cmp_imm("rcx", 25);
        self.assembler.jcc("be", &keep);
        self.assembler.label(&chk_dig);
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.sub_imm("rcx", 48);
        self.assembler.cmp_imm("rcx", 9);
        self.assembler.jcc("be", &keep);
        self.assembler.label(&chk_sym);
        self.assembler.cmp_imm("rdx", 45); // '-'
        self.assembler.jcc("e", &keep);
        self.assembler.cmp_imm("rdx", 46); // '.'
        self.assembler.jcc("e", &keep);
        self.assembler.cmp_imm("rdx", 95); // '_'
        self.assembler.jcc("e", &keep);
        self.assembler.cmp_imm("rdx", 126); // '~'
        self.assembler.jcc("ne", &encode);
        self.assembler.label(&keep);
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&next);
        self.assembler.label(&encode);
        self.assembler.mov_imm32("rcx", 37); // '%'
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.shift_imm(5, "rcx", 4);
        self.assembler.cmp_imm("rcx", 10);
        self.assembler.jcc("b", &hi_dig);
        self.assembler.add_imm("rcx", 7); // 'A' - '0' - 10
        self.assembler.label(&hi_dig);
        self.assembler.add_imm("rcx", 48);
        self.assembler.mov_store8("rdi", 1, "rcx");
        self.assembler.mov_imm32("rcx", 15);
        self.assembler.binary(0x21, "rcx", "rdx");
        self.assembler.cmp_imm("rcx", 10);
        self.assembler.jcc("b", &lo_dig);
        self.assembler.add_imm("rcx", 7);
        self.assembler.label(&lo_dig);
        self.assembler.add_imm("rcx", 48);
        self.assembler.mov_store8("rdi", 2, "rcx");
        self.assembler.add_imm("rdi", 3);
        self.assembler.label(&next);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&fin);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.label(&done);
    }

    fn emit_url_decode(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let empty = self.fresh("urld.empty");
        let loop_lbl = self.fresh("urld.loop");
        let literal = self.fresh("urld.lit");
        let fin = self.fresh("urld.fin");
        let bad = self.fresh("urld.bad");
        let bad_p = self.fresh("urld.badp");
        let done = self.fresh("urld.done");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &empty);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9"); // s.len
        self.assembler.pop("r8"); // s.ptr
        self.depth -= 16;
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &fin);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.cmp_imm("rdx", 37); // '%'
        self.assembler.jcc("ne", &literal);
        self.assembler.lea_imm("rcx", "rsi", 2);
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ae", &bad);
        self.assembler.add_imm("rsi", 1);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.emit_hex_nibble("rcx", "rdx", &bad);
        self.assembler.shift_imm(4, "rcx", 4);
        self.assembler.push("rcx");
        self.assembler.add_imm("rsi", 1);
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.emit_hex_nibble("rcx", "rdx", &bad_p);
        self.assembler.pop("rdx");
        self.assembler.binary(0x09, "rdx", "rcx");
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&literal);
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&bad_p);
        self.assembler.add_rsp(8);
        self.assembler.label(&bad);
        self.assembler.pop("rdi");
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&fin);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.label(&done);
    }

    /// Decode one UTF-8 scalar value starting at `r8 + rsi` within a slice of
    /// `r9` bytes. On return `rax` = codepoint, or -1 when the sequence is
    /// malformed, and `rcx` = bytes consumed (1..4; 1 for a malformed byte).
    /// Clobbers rax, rcx, rdx; preserves r8, r9, rsi (ADR-703).
    fn emit_utf8_decode(&mut self) {
        let ascii = self.fresh("u8d.ascii");
        let two = self.fresh("u8d.two");
        let three = self.fresh("u8d.three");
        let bad = self.fresh("u8d.bad");
        let done = self.fresh("u8d.done");
        self.assembler.movzx_load8_sib("rdx", "r8", "rsi");
        self.assembler.cmp_imm("rdx", 0x80);
        self.assembler.jcc("b", &ascii);
        self.assembler.cmp_imm("rdx", 0xC2);
        self.assembler.jcc("b", &bad);
        self.assembler.cmp_imm("rdx", 0xE0);
        self.assembler.jcc("b", &two);
        self.assembler.cmp_imm("rdx", 0xF0);
        self.assembler.jcc("b", &three);
        self.assembler.cmp_imm("rdx", 0xF5);
        self.assembler.jcc("ae", &bad);
        // Four-byte sequence: F0..F4.
        self.emit_utf8_bounds(4, &bad);
        self.assembler.lea_imm("rcx", "rsi", 1);
        self.assembler.movzx_load8_sib("rcx", "r8", "rcx");
        self.emit_utf8_cont("rcx", &bad);
        let not_f0 = self.fresh("u8d.nf0");
        self.assembler.cmp_imm("rdx", 0xF0);
        self.assembler.jcc("ne", &not_f0);
        self.assembler.cmp_imm("rcx", 0x90);
        self.assembler.jcc("b", &bad);
        self.assembler.label(&not_f0);
        let not_f4 = self.fresh("u8d.nf4");
        self.assembler.cmp_imm("rdx", 0xF4);
        self.assembler.jcc("ne", &not_f4);
        self.assembler.cmp_imm("rcx", 0x8F);
        self.assembler.jcc("a", &bad);
        self.assembler.label(&not_f4);
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.arith_imm(4, "rax", 0x07);
        self.assembler.shift_imm(4, "rax", 18);
        self.assembler.arith_imm(4, "rcx", 0x3F);
        self.assembler.shift_imm(4, "rcx", 12);
        self.assembler.binary(0x09, "rax", "rcx");
        self.assembler.lea_imm("rcx", "rsi", 2);
        self.assembler.movzx_load8_sib("rcx", "r8", "rcx");
        self.emit_utf8_cont("rcx", &bad);
        self.assembler.arith_imm(4, "rcx", 0x3F);
        self.assembler.shift_imm(4, "rcx", 6);
        self.assembler.binary(0x09, "rax", "rcx");
        self.assembler.lea_imm("rcx", "rsi", 3);
        self.assembler.movzx_load8_sib("rcx", "r8", "rcx");
        self.emit_utf8_cont("rcx", &bad);
        self.assembler.arith_imm(4, "rcx", 0x3F);
        self.assembler.binary(0x09, "rax", "rcx");
        self.assembler.mov_imm32("rcx", 4);
        self.assembler.jmp(&done);
        // Three-byte sequence: E0..EF.
        self.assembler.label(&three);
        self.emit_utf8_bounds(3, &bad);
        self.assembler.lea_imm("rcx", "rsi", 1);
        self.assembler.movzx_load8_sib("rcx", "r8", "rcx");
        self.emit_utf8_cont("rcx", &bad);
        let not_e0 = self.fresh("u8d.ne0");
        self.assembler.cmp_imm("rdx", 0xE0);
        self.assembler.jcc("ne", &not_e0);
        self.assembler.cmp_imm("rcx", 0xA0);
        self.assembler.jcc("b", &bad);
        self.assembler.label(&not_e0);
        let not_ed = self.fresh("u8d.ned");
        self.assembler.cmp_imm("rdx", 0xED);
        self.assembler.jcc("ne", &not_ed);
        self.assembler.cmp_imm("rcx", 0x9F);
        self.assembler.jcc("a", &bad);
        self.assembler.label(&not_ed);
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.arith_imm(4, "rax", 0x0F);
        self.assembler.shift_imm(4, "rax", 12);
        self.assembler.arith_imm(4, "rcx", 0x3F);
        self.assembler.shift_imm(4, "rcx", 6);
        self.assembler.binary(0x09, "rax", "rcx");
        self.assembler.lea_imm("rcx", "rsi", 2);
        self.assembler.movzx_load8_sib("rcx", "r8", "rcx");
        self.emit_utf8_cont("rcx", &bad);
        self.assembler.arith_imm(4, "rcx", 0x3F);
        self.assembler.binary(0x09, "rax", "rcx");
        self.assembler.mov_imm32("rcx", 3);
        self.assembler.jmp(&done);
        // Two-byte sequence: C2..DF.
        self.assembler.label(&two);
        self.emit_utf8_bounds(2, &bad);
        self.assembler.lea_imm("rcx", "rsi", 1);
        self.assembler.movzx_load8_sib("rcx", "r8", "rcx");
        self.emit_utf8_cont("rcx", &bad);
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.arith_imm(4, "rax", 0x1F);
        self.assembler.shift_imm(4, "rax", 6);
        self.assembler.arith_imm(4, "rcx", 0x3F);
        self.assembler.binary(0x09, "rax", "rcx");
        self.assembler.mov_imm32("rcx", 2);
        self.assembler.jmp(&done);
        // ASCII.
        self.assembler.label(&ascii);
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.mov_imm32("rcx", 1);
        self.assembler.jmp(&done);
        // Malformed lead or sequence: -1 and advance one byte.
        self.assembler.label(&bad);
        self.assembler.mov_imm64("rax", -1);
        self.assembler.mov_imm32("rcx", 1);
        self.assembler.label(&done);
    }

    /// Check `r9 - rsi >= count` (unsigned), else jump to `bad`.
    fn emit_utf8_bounds(&mut self, count: i64, bad: &str) {
        self.assembler.cmp_imm("r9", count);
        self.assembler.jcc("b", bad);
        self.assembler.lea_imm("rax", "rsi", count);
        self.assembler.cmp_reg_reg("rax", "r9");
        self.assembler.jcc("a", bad);
    }

    /// Check `reg` holds a continuation byte 0x80..=0xBF, else jump to `bad`.
    fn emit_utf8_cont(&mut self, reg: &str, bad: &str) {
        self.assembler.cmp_imm(reg, 0x80);
        self.assembler.jcc("b", bad);
        self.assembler.cmp_imm(reg, 0xBF);
        self.assembler.jcc("a", bad);
    }

    /// Byte length (0..=4) of the Unicode scalar in `rax`, written to `rcx`.
    /// Zero means negative, > U+10FFFF, or a UTF-16 surrogate. Clobbers rcx.
    fn emit_utf8_cp_len(&mut self) {
        let one = self.fresh("u8cl.one");
        let two = self.fresh("u8cl.two");
        let three = self.fresh("u8cl.three");
        let four = self.fresh("u8cl.four");
        let not_surr = self.fresh("u8cl.nsurr");
        let bad = self.fresh("u8cl.bad");
        let done = self.fresh("u8cl.done");
        self.assembler.test("rax");
        self.assembler.jcc("s", &bad);
        self.assembler.cmp_imm("rax", 0x80);
        self.assembler.jcc("b", &one);
        self.assembler.cmp_imm("rax", 0x800);
        self.assembler.jcc("b", &two);
        self.assembler.cmp_imm("rax", 0x10000);
        self.assembler.jcc("b", &three);
        self.assembler.cmp_imm("rax", 0x110000);
        self.assembler.jcc("b", &four);
        self.assembler.label(&bad);
        self.assembler.xor_zero("rcx");
        self.assembler.jmp(&done);
        self.assembler.label(&one);
        self.assembler.mov_imm32("rcx", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&two);
        self.assembler.mov_imm32("rcx", 2);
        self.assembler.jmp(&done);
        self.assembler.label(&three);
        self.assembler.cmp_imm("rax", 0xD800);
        self.assembler.jcc("b", &not_surr);
        self.assembler.cmp_imm("rax", 0xE000);
        self.assembler.jcc("b", &bad);
        self.assembler.label(&not_surr);
        self.assembler.mov_imm32("rcx", 3);
        self.assembler.jmp(&done);
        self.assembler.label(&four);
        self.assembler.mov_imm32("rcx", 4);
        self.assembler.label(&done);
    }

    fn emit_bytes_utf8_len(&mut self, arguments: &[Expr], homes: &[(i64, &str)], valid_only: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.xor_zero("rdi");
        let loop_lbl = self.fresh("u8l.loop");
        let bad = self.fresh("u8l.bad");
        let yes = self.fresh("u8l.yes");
        let done = self.fresh("u8l.done");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &yes);
        self.emit_utf8_decode();
        self.assembler.test("rax");
        self.assembler.jcc("s", &bad);
        self.assembler.binary(0x01, "rsi", "rcx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&yes);
        if valid_only {
            self.assembler.mov_imm32("rax", 1);
        } else {
            self.assembler.mov_reg_reg("rax", "rdi");
        }
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.jmp(&done);
        self.assembler.label(&bad);
        self.assembler.pop("rdi");
        self.depth -= 8;
        if valid_only {
            self.assembler.xor_zero("rax");
        } else {
            self.assembler.mov_imm64("rax", -1);
        }
        self.assembler.label(&done);
    }

    fn emit_bytes_utf8_codepoint_at(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rsi", "rax");
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 16;
        let bad = self.fresh("u8c.bad");
        let done = self.fresh("u8c.done");
        self.assembler.test("rsi");
        self.assembler.jcc("s", &bad);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &bad);
        self.emit_utf8_decode();
        self.assembler.jmp(&done);
        self.assembler.label(&bad);
        self.assembler.mov_imm64("rax", -1);
        self.assembler.label(&done);
    }

    fn emit_bytes_utf8_next(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax");
        self.assembler.push("rdx");
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rsi", "rax");
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 16;
        let neg = self.fresh("u8n.neg");
        let at_end = self.fresh("u8n.end");
        let done = self.fresh("u8n.done");
        self.assembler.test("rsi");
        self.assembler.jcc("s", &neg);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &at_end);
        self.emit_utf8_decode();
        self.assembler.binary(0x01, "rsi", "rcx");
        self.assembler.mov_reg_reg("rax", "rsi");
        self.assembler.jmp(&done);
        self.assembler.label(&neg);
        self.assembler.xor_zero("rax");
        self.assembler.jmp(&done);
        self.assembler.label(&at_end);
        self.assembler.mov_reg_reg("rax", "r9");
        self.assembler.label(&done);
    }

    fn emit_bytes_utf8_encode(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_expression(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // cp
        self.emit_utf8_cp_len();
        let empty = self.fresh("u8e.empty");
        let one = self.fresh("u8e.one");
        let two = self.fresh("u8e.two");
        let three = self.fresh("u8e.three");
        let done = self.fresh("u8e.done");
        self.assembler.test("rcx");
        self.assembler.jcc("z", &empty);
        self.emit_arena_bump(); // rax = dst, rcx = len preserved
        self.assembler.cmp_imm("rcx", 1);
        self.assembler.jcc("e", &one);
        self.assembler.cmp_imm("rcx", 2);
        self.assembler.jcc("e", &two);
        self.assembler.cmp_imm("rcx", 3);
        self.assembler.jcc("e", &three);
        // Four bytes.
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.shift_imm(5, "rdx", 18);
        self.assembler.arith_imm(1, "rdx", 0xF0);
        self.assembler.mov_store8("rax", 0, "rdx");
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.shift_imm(5, "rdx", 12);
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rax", 1, "rdx");
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.shift_imm(5, "rdx", 6);
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rax", 2, "rdx");
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rax", 3, "rdx");
        self.assembler.jmp(&done);
        // Three bytes.
        self.assembler.label(&three);
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.shift_imm(5, "rdx", 12);
        self.assembler.arith_imm(1, "rdx", 0xE0);
        self.assembler.mov_store8("rax", 0, "rdx");
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.shift_imm(5, "rdx", 6);
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rax", 1, "rdx");
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rax", 2, "rdx");
        self.assembler.jmp(&done);
        // Two bytes.
        self.assembler.label(&two);
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.shift_imm(5, "rdx", 6);
        self.assembler.arith_imm(1, "rdx", 0xC0);
        self.assembler.mov_store8("rax", 0, "rdx");
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rax", 1, "rdx");
        self.assembler.jmp(&done);
        // One byte.
        self.assembler.label(&one);
        self.assembler.mov_store8("rax", 0, "r8");
        self.assembler.jmp(&done);
        // Invalid scalar: empty slice.
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
        self.assembler.mov_reg_reg("rdx", "rcx");
    }

    /// Load one UTF-16 code unit from `[r8 + rsi + disp]` into `rax` as a
    /// zero-extended 16-bit value, honoring `big_endian`. Clobbers rdx, rcx.
    fn emit_utf16_load_unit(&mut self, disp: i64, big_endian: bool) {
        self.assembler.lea_scale("rdx", "r8", "rsi", 0, disp);
        self.assembler.mov_load8_zx("rax", "rdx", 0);
        self.assembler.mov_load8_zx("rcx", "rdx", 1);
        if big_endian {
            self.assembler.shift_imm(4, "rax", 8);
            self.assembler.binary(0x09, "rax", "rcx");
        } else {
            self.assembler.shift_imm(4, "rcx", 8);
            self.assembler.binary(0x09, "rax", "rcx");
        }
    }

    /// Store the low 16 bits of `src` at `[rdi + disp]` in UTF-16 byte order,
    /// using `scratch` as a temporary (must differ from `src`).
    fn emit_utf16_store_unit(&mut self, src: &str, scratch: &str, disp: i64, big_endian: bool) {
        self.assembler.mov_reg_reg(scratch, src);
        self.assembler.shift_imm(5, scratch, 8);
        if big_endian {
            self.assembler.mov_store8("rdi", disp, scratch);
            self.assembler.mov_store8("rdi", disp + 1, src);
        } else {
            self.assembler.mov_store8("rdi", disp, src);
            self.assembler.mov_store8("rdi", disp + 1, scratch);
        }
    }

    /// Write the Unicode scalar in `rax` as UTF-8 at `[rdi]` and advance `rdi`
    /// by 1..4 bytes. Assumes a valid scalar (no surrogates or out-of-range).
    /// Clobbers rax, rcx, rdx; preserves rsi, r8, r9 (ADR-704).
    fn emit_utf8_write_cp(&mut self) {
        let one = self.fresh("u8w.one");
        let two = self.fresh("u8w.two");
        let three = self.fresh("u8w.three");
        let done = self.fresh("u8w.done");
        self.assembler.cmp_imm("rax", 0x80);
        self.assembler.jcc("b", &one);
        self.assembler.cmp_imm("rax", 0x800);
        self.assembler.jcc("b", &two);
        self.assembler.cmp_imm("rax", 0x10000);
        self.assembler.jcc("b", &three);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rdx", 18);
        self.assembler.arith_imm(1, "rdx", 0xF0);
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rdx", 12);
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rdi", 1, "rdx");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rdx", 6);
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rdi", 2, "rdx");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rdi", 3, "rdx");
        self.assembler.add_imm("rdi", 4);
        self.assembler.jmp(&done);
        self.assembler.label(&three);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rdx", 12);
        self.assembler.arith_imm(1, "rdx", 0xE0);
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rdx", 6);
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rdi", 1, "rdx");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rdi", 2, "rdx");
        self.assembler.add_imm("rdi", 3);
        self.assembler.jmp(&done);
        self.assembler.label(&two);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(5, "rdx", 6);
        self.assembler.arith_imm(1, "rdx", 0xC0);
        self.assembler.mov_store8("rdi", 0, "rdx");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.arith_imm(4, "rdx", 0x3F);
        self.assembler.arith_imm(1, "rdx", 0x80);
        self.assembler.mov_store8("rdi", 1, "rdx");
        self.assembler.add_imm("rdi", 2);
        self.assembler.jmp(&done);
        self.assembler.label(&one);
        self.assembler.mov_store8("rdi", 0, "rax");
        self.assembler.add_imm("rdi", 1);
        self.assembler.label(&done);
    }

    /// `bytes_utf16le_valid(s)` / `bytes_utf16le_len(s)` and BE siblings:
    /// strict UTF-16 validity and code-unit count without allocation (ADR-704).
    fn emit_utf16_scan(&mut self, arguments: &[Expr], homes: &[(i64, &str)], big_endian: bool, valid_only: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.xor_zero("rsi");
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.xor_zero("rdi");
        let loop_lbl = self.fresh("u16s.loop");
        let bmp = self.fresh("u16s.bmp");
        let high = self.fresh("u16s.high");
        let bad = self.fresh("u16s.bad");
        let bad_pop = self.fresh("u16s.badp");
        let yes = self.fresh("u16s.yes");
        let done = self.fresh("u16s.done");
        self.assembler.test_imm("rdx", 1);
        self.assembler.jcc("nz", &bad);
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &yes);
        self.emit_utf16_load_unit(0, big_endian);
        self.assembler.cmp_imm("rax", 0xD800);
        self.assembler.jcc("b", &bmp);
        self.assembler.cmp_imm("rax", 0xDBFF);
        self.assembler.jcc("be", &high);
        self.assembler.cmp_imm("rax", 0xDFFF);
        self.assembler.jcc("be", &bad);
        self.assembler.jmp(&bmp);
        self.assembler.label(&high);
        self.assembler.lea_imm("rcx", "rsi", 4);
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("a", &bad);
        self.assembler.push("rax");
        self.emit_utf16_load_unit(2, big_endian);
        self.assembler.cmp_imm("rax", 0xDC00);
        self.assembler.jcc("b", &bad_pop);
        self.assembler.cmp_imm("rax", 0xDFFF);
        self.assembler.jcc("a", &bad_pop);
        self.assembler.pop("rax");
        self.assembler.add_imm("rsi", 4);
        self.assembler.add_imm("rdi", 2);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&bad_pop);
        self.assembler.pop("rax");
        self.assembler.jmp(&bad);
        self.assembler.label(&bmp);
        self.assembler.add_imm("rsi", 2);
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&yes);
        if valid_only {
            self.assembler.mov_imm32("rax", 1);
        } else {
            self.assembler.mov_reg_reg("rax", "rdi");
        }
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.jmp(&done);
        self.assembler.label(&bad);
        self.assembler.pop("rdi");
        self.depth -= 8;
        if valid_only {
            self.assembler.xor_zero("rax");
        } else {
            self.assembler.mov_imm64("rax", -1);
        }
        self.assembler.label(&done);
    }

    /// `bytes_utf16le_encode(s)` and BE sibling: strict UTF-8 input to UTF-16
    /// bytes (surrogate pairs for astral scalars); empty slice on invalid input.
    /// With `bom`, a leading FF FE / FE FF mark is prepended (ADR-705).
    fn emit_utf16_encode(&mut self, arguments: &[Expr], homes: &[(i64, &str)], big_endian: bool, bom: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let empty = self.fresh("u16e.empty");
        let loop_lbl = self.fresh("u16e.loop");
        let fin = self.fresh("u16e.fin");
        let bmp = self.fresh("u16e.bmp");
        let next = self.fresh("u16e.next");
        let fail_pop = self.fresh("u16e.failp");
        let done = self.fresh("u16e.done");
        if !bom {
            self.assembler.test("rdx");
            self.assembler.jcc("z", &empty);
        }
        self.assembler.push("rax"); // src.ptr
        self.assembler.push("rdx"); // src.len
        self.depth += 16;
        self.assembler.lea_scale("rcx", "rdx", "rdx", 0, 0);
        if bom {
            self.assembler.add_imm("rcx", 2);
        }
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 16;
        self.assembler.push("rax"); // out_base
        self.assembler.push("rdi");
        self.depth += 16;
        self.assembler.mov_reg_reg("rdi", "rax");
        if bom {
            let first = if big_endian { 0xFE } else { 0xFF };
            let second = if big_endian { 0xFF } else { 0xFE };
            self.assembler.mov_imm32("rcx", first);
            self.assembler.mov_store8("rdi", 0, "rcx");
            self.assembler.mov_imm32("rcx", second);
            self.assembler.mov_store8("rdi", 1, "rcx");
            self.assembler.add_imm("rdi", 2);
        }
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &fin);
        self.emit_utf8_decode();
        self.assembler.test("rax");
        self.assembler.jcc("s", &fail_pop);
        self.assembler.binary(0x01, "rsi", "rcx");
        self.assembler.cmp_imm("rax", 0x10000);
        self.assembler.jcc("b", &bmp);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.sub_imm("rdx", 0x10000);
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.shift_imm(5, "rcx", 10);
        self.assembler.arith_imm(1, "rcx", 0xD800);
        self.assembler.arith_imm(4, "rdx", 0x3FF);
        self.assembler.arith_imm(1, "rdx", 0xDC00);
        self.emit_utf16_store_unit("rcx", "rax", 0, big_endian);
        self.emit_utf16_store_unit("rdx", "rax", 2, big_endian);
        self.assembler.add_imm("rdi", 4);
        self.assembler.jmp(&next);
        self.assembler.label(&bmp);
        self.emit_utf16_store_unit("rax", "rcx", 0, big_endian);
        self.assembler.add_imm("rdi", 2);
        self.assembler.label(&next);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&fail_pop);
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&fin);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// `bytes_utf16le_decode(s)` and BE sibling: strict UTF-16 bytes to UTF-8;
    /// empty slice on odd length or unpaired surrogates (ADR-704).
    fn emit_utf16_decode(&mut self, arguments: &[Expr], homes: &[(i64, &str)], big_endian: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let empty = self.fresh("u16d.empty");
        let fin = self.fresh("u16d.fin");
        let fail = self.fresh("u16d.fail");
        let done = self.fresh("u16d.done");
        self.assembler.test_imm("rdx", 1);
        self.assembler.jcc("nz", &empty);
        self.assembler.test("rdx");
        self.assembler.jcc("z", &empty);
        self.assembler.push("rax"); // src.ptr
        self.assembler.push("rdx"); // src.len
        self.depth += 16;
        self.assembler.lea_scale("rcx", "rdx", "rdx", 0, 0);
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 16;
        self.assembler.push("rax"); // out_base
        self.assembler.push("rdi");
        self.depth += 16;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rsi");
        let loop_lbl = self.fresh("u16d.loop");
        self.emit_utf16_decode_loop(big_endian, &loop_lbl, &fin, &fail);
        self.assembler.label(&fail);
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&fin);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// The decode loop shared by fixed-endian and BOM-detecting decoders:
    /// r8 = src.ptr, r9 = src.len, rsi = start offset, rdi = write ptr.
    /// Jumps to `fin` at end of input or `fail` on invalid UTF-16 (ADR-705).
    fn emit_utf16_decode_loop(&mut self, big_endian: bool, loop_lbl: &std::rc::Rc<str>, fin: &std::rc::Rc<str>, fail: &std::rc::Rc<str>) {
        let bmp = self.fresh("u16l.bmp");
        let high = self.fresh("u16l.high");
        let fail_pop = self.fresh("u16l.failp");
        let write_cp = self.fresh("u16l.write");
        self.assembler.label(loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", fin);
        self.emit_utf16_load_unit(0, big_endian);
        self.assembler.cmp_imm("rax", 0xD800);
        self.assembler.jcc("b", &bmp);
        self.assembler.cmp_imm("rax", 0xDBFF);
        self.assembler.jcc("be", &high);
        self.assembler.cmp_imm("rax", 0xDFFF);
        self.assembler.jcc("be", fail);
        self.assembler.jmp(&bmp);
        self.assembler.label(&high);
        self.assembler.lea_imm("rcx", "rsi", 4);
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("a", fail);
        self.assembler.push("rax");
        self.emit_utf16_load_unit(2, big_endian);
        self.assembler.cmp_imm("rax", 0xDC00);
        self.assembler.jcc("b", &fail_pop);
        self.assembler.cmp_imm("rax", 0xDFFF);
        self.assembler.jcc("a", &fail_pop);
        self.assembler.pop("rcx");
        self.assembler.sub_imm("rcx", 0xD800);
        self.assembler.shift_imm(4, "rcx", 10);
        self.assembler.add_imm("rcx", 0x10000);
        self.assembler.sub_imm("rax", 0xDC00);
        self.assembler.binary(0x01, "rax", "rcx");
        self.assembler.add_imm("rsi", 4);
        self.assembler.jmp(&write_cp);
        self.assembler.label(&fail_pop);
        self.assembler.pop("rcx");
        self.assembler.jmp(fail);
        self.assembler.label(&bmp);
        self.assembler.add_imm("rsi", 2);
        self.assembler.label(&write_cp);
        self.emit_utf8_write_cp();
        self.assembler.jmp(loop_lbl);
    }

    /// `bytes_utf16_decode_auto(s)`: decode UTF-16 bytes to UTF-8, honoring a
    /// leading FF FE (LE) or FE FF (BE) BOM and defaulting to LE without one
    /// (ADR-705).
    fn emit_utf16_decode_auto(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let empty = self.fresh("u16a.empty");
        let check_be = self.fresh("u16a.cbe");
        let after_detect = self.fresh("u16a.det");
        let no_bom = self.fresh("u16a.nob");
        let be_entry = self.fresh("u16a.bee");
        let fin = self.fresh("u16a.fin");
        let fail = self.fresh("u16a.fail");
        let done = self.fresh("u16a.done");
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &empty);
        self.assembler.xor_zero("rsi"); // start = 0
        self.assembler.cmp_imm("rdx", 2);
        self.assembler.jcc("b", &no_bom);
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.mov_load8_zx("rdx", "r8", 1);
        self.assembler.cmp_imm("rcx", 0xFF);
        self.assembler.jcc("ne", &check_be);
        self.assembler.cmp_imm("rdx", 0xFE);
        self.assembler.jcc("ne", &check_be);
        self.assembler.mov_imm32("rsi", 2);
        self.assembler.xor_zero("rdx"); // LE flag = 0
        self.assembler.jmp(&after_detect);
        self.assembler.label(&check_be);
        self.assembler.cmp_imm("rcx", 0xFE);
        self.assembler.jcc("ne", &no_bom);
        self.assembler.cmp_imm("rdx", 0xFF);
        self.assembler.jcc("ne", &no_bom);
        self.assembler.mov_imm32("rsi", 2);
        self.assembler.mov_imm32("rdx", 1); // BE flag = 1
        self.assembler.jmp(&after_detect);
        self.assembler.label(&no_bom);
        self.assembler.xor_zero("rdx");
        self.assembler.label(&after_detect);
        self.assembler.mov_reg_reg("rcx", "r9");
        self.assembler.binary(0x29, "rcx", "rsi"); // remaining = len - start
        self.assembler.test_imm("rcx", 1);
        self.assembler.jcc("nz", &empty);
        self.assembler.test("rcx");
        self.assembler.jcc("z", &empty);
        self.assembler.push("r8");
        self.assembler.push("r9");
        self.assembler.push("rsi");
        self.assembler.push("rdx");
        self.depth += 32;
        self.assembler.shift_imm(4, "rcx", 1); // budget = remaining * 2
        self.emit_arena_bump(); // rax = dst (clobbers rax, rdx, rsi)
        self.assembler.pop("rdx");
        self.assembler.pop("rsi");
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 32;
        self.assembler.push("rax"); // out_base
        self.assembler.push("rdi");
        self.depth += 16;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.test("rdx");
        self.assembler.jcc("nz", &be_entry);
        let le_loop = self.fresh("u16a.loop");
        self.emit_utf16_decode_loop(false, &le_loop, &fin, &fail);
        self.assembler.label(&be_entry);
        let be_loop = self.fresh("u16a.bloop");
        self.emit_utf16_decode_loop(true, &be_loop, &fin, &fail);
        self.assembler.label(&fail);
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&fin);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// Load one UTF-32 code unit from `[r8 + rsi]` into `rax` as a
    /// zero-extended 32-bit value honoring `big_endian`; clobbers rdx.
    fn emit_utf32_load_unit(&mut self, big_endian: bool) {
        self.assembler.lea_scale("rdx", "r8", "rsi", 0, 0);
        self.assembler.mov_load32("rax", "rdx", 0);
        if big_endian {
            self.assembler.bswap32("rax");
        }
    }

    /// `bytes_utf32le_valid(s)` / `bytes_utf32le_len(s)` and BE siblings:
    /// strict UTF-32 validity (multiple-of-4 length, no surrogates, at most
    /// U+10FFFF) and code-point count without allocation (ADR-707).
    fn emit_utf32_scan(&mut self, arguments: &[Expr], homes: &[(i64, &str)], big_endian: bool, valid_only: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        let yes = self.fresh("u32s.yes");
        let bad = self.fresh("u32s.bad");
        let ok = self.fresh("u32s.ok");
        let loop_lbl = self.fresh("u32s.loop");
        let done = self.fresh("u32s.done");
        self.assembler.test_imm("r9", 3);
        self.assembler.jcc("nz", &bad);
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &yes);
        self.emit_utf32_load_unit(big_endian);
        self.assembler.cmp_imm("rax", 0x110000);
        self.assembler.jcc("ae", &bad);
        self.assembler.cmp_imm("rax", 0xD800);
        self.assembler.jcc("b", &ok);
        self.assembler.cmp_imm("rax", 0xE000);
        self.assembler.jcc("b", &bad);
        self.assembler.label(&ok);
        self.assembler.add_imm("rsi", 4);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&yes);
        if valid_only {
            self.assembler.mov_imm32("rax", 1);
        } else {
            self.assembler.mov_reg_reg("rax", "r9");
            self.assembler.shift_imm(5, "rax", 2);
        }
        self.assembler.jmp(&done);
        self.assembler.label(&bad);
        if valid_only {
            self.assembler.xor_zero("rax");
        } else {
            self.assembler.mov_imm64("rax", -1);
        }
        self.assembler.label(&done);
    }

    /// `bytes_utf32le_encode(s)` and BE sibling: strict UTF-8 input to UTF-32
    /// bytes (four bytes per scalar); empty slice on invalid input (ADR-707).
    /// With `bom`, a leading FF FE 00 00 / 00 00 FE FF mark is prepended
    /// (ADR-708).
    fn emit_utf32_encode(&mut self, arguments: &[Expr], homes: &[(i64, &str)], big_endian: bool, bom: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let empty = self.fresh("u32e.empty");
        let loop_lbl = self.fresh("u32e.loop");
        let fin = self.fresh("u32e.fin");
        let fail_pop = self.fresh("u32e.failp");
        let done = self.fresh("u32e.done");
        if !bom {
            self.assembler.test("rdx");
            self.assembler.jcc("z", &empty);
        }
        self.assembler.push("rax"); // src.ptr
        self.assembler.push("rdx"); // src.len
        self.depth += 16;
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.shift_imm(4, "rcx", 2); // budget = src.len * 4
        if bom {
            self.assembler.add_imm("rcx", 4);
        }
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 16;
        self.assembler.push("rax"); // out_base
        self.assembler.push("rdi");
        self.depth += 16;
        self.assembler.mov_reg_reg("rdi", "rax");
        if bom {
            let bytes: [i64; 4] = if big_endian {
                [0x00, 0x00, 0xFE, 0xFF]
            } else {
                [0xFF, 0xFE, 0x00, 0x00]
            };
            for (i, byte) in bytes.iter().enumerate() {
                self.assembler.mov_imm32("rcx", *byte);
                self.assembler.mov_store8("rdi", i as i64, "rcx");
            }
            self.assembler.add_imm("rdi", 4);
        }
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &fin);
        self.emit_utf8_decode();
        self.assembler.test("rax");
        self.assembler.jcc("s", &fail_pop);
        self.assembler.binary(0x01, "rsi", "rcx");
        if big_endian {
            self.assembler.bswap32("rax");
        }
        self.assembler.mov_store32("rdi", 0, "rax");
        self.assembler.add_imm("rdi", 4);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&fail_pop);
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&fin);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// `bytes_utf32le_decode(s)` and BE sibling: strict UTF-32 bytes to UTF-8;
    /// empty slice on misaligned length or invalid scalar (ADR-707).
    fn emit_utf32_decode(&mut self, arguments: &[Expr], homes: &[(i64, &str)], big_endian: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let empty = self.fresh("u32d.empty");
        let fin = self.fresh("u32d.fin");
        let fail = self.fresh("u32d.fail");
        let done = self.fresh("u32d.done");
        self.assembler.test_imm("rdx", 3);
        self.assembler.jcc("nz", &empty);
        self.assembler.test("rdx");
        self.assembler.jcc("z", &empty);
        self.assembler.push("rax"); // src.ptr
        self.assembler.push("rdx"); // src.len
        self.depth += 16;
        self.assembler.mov_reg_reg("rcx", "rdx"); // budget = len (max 4 UTF-8 bytes per 4-byte unit)
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 16;
        self.assembler.push("rax"); // out_base
        self.assembler.push("rdi");
        self.depth += 16;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.xor_zero("rsi");
        let loop_lbl = self.fresh("u32d.loop");
        self.emit_utf32_decode_loop(big_endian, &loop_lbl, &fin, &fail);
        self.assembler.label(&fail);
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&fin);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// The UTF-32 decode loop shared by fixed-endian and BOM-detecting
    /// decoders: r8 = src.ptr, r9 = src.len, rsi = start offset, rdi = write
    /// pointer. Jumps to `fin` at end of input or `fail` on invalid scalar
    /// (ADR-708).
    fn emit_utf32_decode_loop(&mut self, big_endian: bool, loop_lbl: &std::rc::Rc<str>, fin: &std::rc::Rc<str>, fail: &std::rc::Rc<str>) {
        let ok = self.fresh("u32l.ok");
        self.assembler.label(loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", fin);
        self.emit_utf32_load_unit(big_endian);
        self.assembler.cmp_imm("rax", 0x110000);
        self.assembler.jcc("ae", fail);
        self.assembler.cmp_imm("rax", 0xD800);
        self.assembler.jcc("b", &ok);
        self.assembler.cmp_imm("rax", 0xE000);
        self.assembler.jcc("b", fail);
        self.assembler.label(&ok);
        self.emit_utf8_write_cp();
        self.assembler.add_imm("rsi", 4);
        self.assembler.jmp(loop_lbl);
    }

    /// `bytes_utf32_decode_auto(s)`: decode UTF-32 bytes to UTF-8 honoring a
    /// leading FF FE 00 00 (LE) or 00 00 FE FF (BE) BOM, defaulting to LE
    /// without one (ADR-708).
    fn emit_utf32_decode_auto(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let empty = self.fresh("u32a.empty");
        let try_be = self.fresh("u32a.tbe");
        let after_detect = self.fresh("u32a.det");
        let be_entry = self.fresh("u32a.bee");
        let fin = self.fresh("u32a.fin");
        let fail = self.fresh("u32a.fail");
        let done = self.fresh("u32a.done");
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.test("rdx");
        self.assembler.jcc("z", &empty);
        self.assembler.xor_zero("rsi"); // start = 0
        self.assembler.xor_zero("rdx"); // LE flag = 0
        self.assembler.cmp_imm("r9", 4);
        self.assembler.jcc("b", &after_detect);
        // UTF-32LE BOM: FF FE 00 00.
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.cmp_imm("rcx", 0xFF);
        self.assembler.jcc("ne", &try_be);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.cmp_imm("rcx", 0xFE);
        self.assembler.jcc("ne", &try_be);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &try_be);
        self.assembler.mov_load8_zx("rcx", "r8", 3);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &try_be);
        self.assembler.mov_imm32("rsi", 4);
        self.assembler.jmp(&after_detect);
        self.assembler.label(&try_be);
        // UTF-32BE BOM: 00 00 FE FF.
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &after_detect);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &after_detect);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.cmp_imm("rcx", 0xFE);
        self.assembler.jcc("ne", &after_detect);
        self.assembler.mov_load8_zx("rcx", "r8", 3);
        self.assembler.cmp_imm("rcx", 0xFF);
        self.assembler.jcc("ne", &after_detect);
        self.assembler.mov_imm32("rsi", 4);
        self.assembler.mov_imm32("rdx", 1); // BE flag = 1
        self.assembler.label(&after_detect);
        self.assembler.mov_reg_reg("rcx", "r9");
        self.assembler.binary(0x29, "rcx", "rsi"); // remaining = len - start
        self.assembler.test_imm("rcx", 3);
        self.assembler.jcc("nz", &empty);
        self.assembler.test("rcx");
        self.assembler.jcc("z", &empty);
        self.assembler.push("r8");
        self.assembler.push("r9");
        self.assembler.push("rsi");
        self.assembler.push("rdx");
        self.depth += 32;
        self.emit_arena_bump(); // rax = dst (clobbers rax, rdx, rsi)
        self.assembler.pop("rdx");
        self.assembler.pop("rsi");
        self.assembler.pop("r9");
        self.assembler.pop("r8");
        self.depth -= 32;
        self.assembler.push("rax"); // out_base
        self.assembler.push("rdi");
        self.depth += 16;
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.test("rdx");
        self.assembler.jcc("nz", &be_entry);
        let le_loop = self.fresh("u32a.loop");
        self.emit_utf32_decode_loop(false, &le_loop, &fin, &fail);
        self.assembler.label(&be_entry);
        let be_loop = self.fresh("u32a.bloop");
        self.emit_utf32_decode_loop(true, &be_loop, &fin, &fail);
        self.assembler.label(&fail);
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.jmp(&done);
        self.assembler.label(&fin);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 16;
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// `bytes_has_bom(s) -> i64`: 0 none, 1 UTF-8 (EF BB BF), 2 UTF-16LE
    /// (FF FE), 3 UTF-16BE (FE FF), 4 UTF-32LE (FF FE 00 00), 5 UTF-32BE
    /// (00 00 FE FF) (ADR-705, ADR-708).
    fn emit_bytes_has_bom(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        let check3 = self.fresh("bom.c3");
        let try_be32 = self.fresh("bom.b32");
        let check2 = self.fresh("bom.c2");
        let check_le = self.fresh("bom.le");
        let none = self.fresh("bom.none");
        let done = self.fresh("bom.done");
        self.assembler.cmp_imm("r9", 4);
        self.assembler.jcc("b", &check3);
        // UTF-32LE: FF FE 00 00.
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.cmp_imm("rcx", 0xFF);
        self.assembler.jcc("ne", &try_be32);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.cmp_imm("rcx", 0xFE);
        self.assembler.jcc("ne", &try_be32);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &check3);
        self.assembler.mov_load8_zx("rcx", "r8", 3);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &check3);
        self.assembler.mov_imm32("rax", 4);
        self.assembler.jmp(&done);
        self.assembler.label(&try_be32);
        // UTF-32BE: 00 00 FE FF.
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &check3);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &check3);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.cmp_imm("rcx", 0xFE);
        self.assembler.jcc("ne", &check3);
        self.assembler.mov_load8_zx("rcx", "r8", 3);
        self.assembler.cmp_imm("rcx", 0xFF);
        self.assembler.jcc("ne", &check3);
        self.assembler.mov_imm32("rax", 5);
        self.assembler.jmp(&done);
        self.assembler.label(&check3);
        self.assembler.cmp_imm("r9", 3);
        self.assembler.jcc("b", &check2);
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.cmp_imm("rcx", 0xEF);
        self.assembler.jcc("ne", &check2);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.cmp_imm("rcx", 0xBB);
        self.assembler.jcc("ne", &check2);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.cmp_imm("rcx", 0xBF);
        self.assembler.jcc("ne", &check2);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&check2);
        self.assembler.cmp_imm("r9", 2);
        self.assembler.jcc("b", &none);
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.mov_load8_zx("rdx", "r8", 1);
        self.assembler.cmp_imm("rcx", 0xFF);
        self.assembler.jcc("ne", &check_le);
        self.assembler.cmp_imm("rdx", 0xFE);
        self.assembler.jcc("ne", &none);
        self.assembler.mov_imm32("rax", 2);
        self.assembler.jmp(&done);
        self.assembler.label(&check_le);
        self.assembler.cmp_imm("rcx", 0xFE);
        self.assembler.jcc("ne", &none);
        self.assembler.cmp_imm("rdx", 0xFF);
        self.assembler.jcc("ne", &none);
        self.assembler.mov_imm32("rax", 3);
        self.assembler.jmp(&done);
        self.assembler.label(&none);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    /// `bytes_strip_bom(s) -> []u8`: zero-allocation strip of a leading UTF-8,
    /// UTF-16LE/BE, or UTF-32LE/BE BOM; returns `s` unchanged when absent
    /// (ADR-705, ADR-708).
    fn emit_bytes_strip_bom(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.mov_reg_reg("r9", "rdx");
        let check3 = self.fresh("sbm.c3");
        let try_be32 = self.fresh("sbm.b32");
        let strip4 = self.fresh("sbm.s4");
        let check2 = self.fresh("sbm.c2");
        let try_fe = self.fresh("sbm.fe");
        let strip2 = self.fresh("sbm.s2");
        let done = self.fresh("sbm.done");
        self.assembler.cmp_imm("r9", 4);
        self.assembler.jcc("b", &check3);
        // UTF-32LE: FF FE 00 00.
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.cmp_imm("rcx", 0xFF);
        self.assembler.jcc("ne", &try_be32);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.cmp_imm("rcx", 0xFE);
        self.assembler.jcc("ne", &try_be32);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &check3);
        self.assembler.mov_load8_zx("rcx", "r8", 3);
        self.assembler.test("rcx");
        self.assembler.jcc("e", &strip4);
        self.assembler.jmp(&check3);
        self.assembler.label(&try_be32);
        // UTF-32BE: 00 00 FE FF.
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &check3);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.test("rcx");
        self.assembler.jcc("nz", &check3);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.cmp_imm("rcx", 0xFE);
        self.assembler.jcc("ne", &check3);
        self.assembler.mov_load8_zx("rcx", "r8", 3);
        self.assembler.cmp_imm("rcx", 0xFF);
        self.assembler.jcc("e", &strip4);
        self.assembler.jmp(&check3);
        self.assembler.label(&strip4);
        self.assembler.add_imm("r8", 4);
        self.assembler.sub_imm("r9", 4);
        self.assembler.jmp(&done);
        self.assembler.label(&check3);
        self.assembler.cmp_imm("r9", 3);
        self.assembler.jcc("b", &check2);
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.cmp_imm("rcx", 0xEF);
        self.assembler.jcc("ne", &check2);
        self.assembler.mov_load8_zx("rcx", "r8", 1);
        self.assembler.cmp_imm("rcx", 0xBB);
        self.assembler.jcc("ne", &check2);
        self.assembler.mov_load8_zx("rcx", "r8", 2);
        self.assembler.cmp_imm("rcx", 0xBF);
        self.assembler.jcc("ne", &check2);
        self.assembler.add_imm("r8", 3);
        self.assembler.sub_imm("r9", 3);
        self.assembler.jmp(&done);
        self.assembler.label(&check2);
        self.assembler.cmp_imm("r9", 2);
        self.assembler.jcc("b", &done);
        self.assembler.mov_load8_zx("rcx", "r8", 0);
        self.assembler.mov_load8_zx("rdx", "r8", 1);
        self.assembler.cmp_imm("rcx", 0xFF);
        self.assembler.jcc("ne", &try_fe);
        self.assembler.cmp_imm("rdx", 0xFE);
        self.assembler.jcc("e", &strip2);
        self.assembler.jmp(&done);
        self.assembler.label(&try_fe);
        self.assembler.cmp_imm("rcx", 0xFE);
        self.assembler.jcc("ne", &done);
        self.assembler.cmp_imm("rdx", 0xFF);
        self.assembler.jcc("ne", &done);
        self.assembler.label(&strip2);
        self.assembler.add_imm("r8", 2);
        self.assembler.sub_imm("r9", 2);
        self.assembler.label(&done);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.mov_reg_reg("rdx", "r9");
    }

    /// `bytes_utf8_with_bom(s) -> []u8`: arena copy of `s` prefixed with the
    /// three-byte UTF-8 BOM EF BB BF (ADR-705).
    fn emit_bytes_utf8_with_bom(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        let loop_lbl = self.fresh("u8b.loop");
        let done = self.fresh("u8b.done");
        self.assembler.push("rax"); // src.ptr
        self.assembler.push("rdx"); // src.len
        self.depth += 16;
        self.assembler.lea_imm("rcx", "rdx", 3);
        self.emit_arena_bump(); // rax = dst
        self.assembler.pop("r9"); // src.len
        self.assembler.pop("r8"); // src.ptr
        self.depth -= 16;
        self.assembler.mov_imm32("rcx", 0xEF);
        self.assembler.mov_store8("rax", 0, "rcx");
        self.assembler.mov_imm32("rcx", 0xBB);
        self.assembler.mov_store8("rax", 1, "rcx");
        self.assembler.mov_imm32("rcx", 0xBF);
        self.assembler.mov_store8("rax", 2, "rcx");
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.lea_imm("rdi", "rax", 3);
        self.assembler.xor_zero("rsi");
        self.assembler.label(&loop_lbl);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("rcx", "r8", "rsi");
        self.assembler.mov_store8("rdi", 0, "rcx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&loop_lbl);
        self.assembler.label(&done);
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.lea_imm("rdx", "r9", 3);
    }

    fn emit_bytes_split_part_last(&mut self, arguments: &[Expr], homes: &[(i64, &str)], after: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_slice_into_rax_rdx(&arguments[1], homes);
        self.assembler.mov_reg_reg("r8", "rax"); // sep.ptr
        self.assembler.mov_reg_reg("r9", "rdx"); // sep.len
        self.assembler.pop("rcx"); // s.len
        self.assembler.pop("rdx"); // s.ptr
        self.depth -= 16;
        let miss = self.fresh("bsplr.miss");
        let outer = self.fresh("bsplr.outer");
        let check_rest = self.fresh("bsplr.rest");
        let inner = self.fresh("bsplr.inner");
        let next_reload = self.fresh("bsplr.nrel");
        let found = self.fresh("bsplr.found");
        let not_found = self.fresh("bsplr.nf");
        let done = self.fresh("bsplr.done");
        self.assembler.test("r9");
        self.assembler.jcc("z", &miss);
        self.assembler.cmp_reg_reg("r9", "rcx");
        self.assembler.jcc("a", &miss);
        self.assembler.push("rdi");
        self.assembler.push("rcx"); // [rsp+8] = s.len
        self.assembler.binary(0x29, "rcx", "r9"); // pos = s.len - sep.len
        self.assembler.push("r9");  // [rsp+0] = sep.len
        self.depth += 24;
        self.assembler.mov_reg_reg("rsi", "rcx");
        self.assembler.movzx_load8("r9", "r8");
        self.assembler.label(&outer);
        self.assembler.test("rsi");
        self.assembler.jcc("s", &not_found);
        self.assembler.movzx_load8_sib("rcx", "rdx", "rsi");
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("e", &check_rest);
        self.assembler.sub_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&check_rest);
        self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0);
        self.assembler.mov_imm32("rdi", 1);
        self.assembler.label(&inner);
        self.assembler.mov_load_rsp("r9");
        self.assembler.cmp_reg_reg("rdi", "r9");
        self.assembler.jcc("ae", &found);
        self.assembler.movzx_load8_sib("rcx", "rax", "rdi");
        self.assembler.movzx_load8_sib("r9", "r8", "rdi");
        self.assembler.cmp_reg_reg("rcx", "r9");
        self.assembler.jcc("ne", &next_reload);
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&inner);
        self.assembler.label(&next_reload);
        self.assembler.movzx_load8("r9", "r8");
        self.assembler.sub_imm("rsi", 1);
        self.assembler.jmp(&outer);
        self.assembler.label(&found);
        if after {
            self.assembler.mov_load_rsp("rcx"); // sep.len
            self.assembler.binary(0x01, "rsi", "rcx"); // start
            self.assembler.lea_scale("rax", "rdx", "rsi", 0, 0);
            self.assembler.mov_load_rsp_disp(8, "rdx"); // s.len
            self.assembler.binary(0x29, "rdx", "rsi");
        } else {
            self.assembler.mov_reg_reg("rax", "rdx");
            self.assembler.mov_reg_reg("rdx", "rsi");
        }
        self.assembler.add_rsp(16);
        self.assembler.pop("rdi");
        self.depth -= 24;
        self.assembler.jmp(&done);
        self.assembler.label(&not_found);
        self.assembler.mov_load_rsp_disp(8, "rcx");
        self.assembler.add_rsp(16);
        self.assembler.pop("rdi");
        self.assembler.label(&miss);
        if after {
            self.assembler.xor_zero("rax");
            self.assembler.xor_zero("rdx");
        } else {
            self.assembler.mov_reg_reg("rax", "rdx");
            self.assembler.mov_reg_reg("rdx", "rcx");
        }
        self.assembler.label(&done);
    }

    fn emit_buf_push_int(&mut self, arguments: &[Expr], homes: &[(i64, &str)], width: i64, big_endian: bool) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax"); // val
        self.depth += 8;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.lea_imm("r9", "rdx", width);
        let enough = self.fresh("bple.enough");
        self.assembler.cmp_reg_reg("r8", "r9");
        self.assembler.jcc("ae", &enough);
        let pad = if self.depth % 16 != 0 { 8 } else { 0 };
        if pad > 0 {
            self.assembler.sub_rsp(pad);
        }
        self.assembler.call(crate::runtime::BUF_ENSURE_LABEL);
        if pad > 0 {
            self.assembler.add_rsp(pad);
        }
        self.assembler.label(&enough);
        self.assembler.lea_scale("rsi", "rcx", "rdx", 0, 0);
        self.assembler.pop("rax"); // val
        self.depth -= 8;
        if width == 2 {
            if big_endian {
                self.assembler.mov_reg_reg("r9", "rax");
                self.assembler.shift_imm(5, "rax", 8);
                self.assembler.mov_store8("rsi", 0, "rax");
                self.assembler.mov_store8("rsi", 1, "r9");
            } else {
                self.assembler.mov_store8("rsi", 0, "rax");
                self.assembler.shift_imm(5, "rax", 8);
                self.assembler.mov_store8("rsi", 1, "rax");
            }
        } else if width == 4 {
            if big_endian {
                self.assembler.bswap("rax");
                self.assembler.shift_imm(5, "rax", 32);
            }
            self.assembler.mov_store32("rsi", 0, "rax");
        } else {
            if big_endian {
                self.assembler.bswap("rax");
            }
            self.assembler.mov_store_reg("rsi", "rax");
        }
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.add_imm("rdx", width);
    }

    fn emit_buf_push_float_bits(&mut self, arguments: &[Expr], homes: &[(i64, &str)], width: i64, big_endian: bool) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_float_expr(&arguments[1], homes);
        if width == 4 {
            self.assembler.cvtsd2ss("xmm0", "xmm0");
        }
        self.assembler.movq_to_reg("rax", "xmm0");
        self.assembler.push("rax"); // bits
        self.depth += 8;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.lea_imm("r9", "rdx", width);
        let enough = self.fresh("bpf.enough");
        self.assembler.cmp_reg_reg("r8", "r9");
        self.assembler.jcc("ae", &enough);
        let pad = if self.depth % 16 != 0 { 8 } else { 0 };
        if pad > 0 {
            self.assembler.sub_rsp(pad);
        }
        self.assembler.call(crate::runtime::BUF_ENSURE_LABEL);
        if pad > 0 {
            self.assembler.add_rsp(pad);
        }
        self.assembler.label(&enough);
        self.assembler.lea_scale("rsi", "rcx", "rdx", 0, 0);
        self.assembler.pop("rax"); // bits
        self.depth -= 8;
        if width == 4 {
            if big_endian {
                self.assembler.bswap("rax");
                self.assembler.shift_imm(5, "rax", 32);
            }
            self.assembler.mov_store32("rsi", 0, "rax");
        } else {
            if big_endian {
                self.assembler.bswap("rax");
            }
            self.assembler.mov_store_reg("rsi", "rax");
        }
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.add_imm("rdx", width);
    }

    fn emit_bytes_read_float_bits(&mut self, arguments: &[Expr], homes: &[(i64, &str)], width: i64, big_endian: bool) {
        self.emit_bytes_read_int(arguments, homes, width, big_endian);
        self.assembler.movq_from_reg("xmm0", "rax");
        if width == 4 {
            self.assembler.cvtss2sd("xmm0", "xmm0");
        }
    }

    fn emit_bytes_write_int(&mut self, arguments: &[Expr], homes: &[(i64, &str)], width: i64, big_endian: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax"); // offset
        self.depth += 8;
        self.emit_expression(&arguments[2], homes);
        self.assembler.mov_reg_reg("r9", "rax"); // val
        self.assembler.pop("rcx"); // offset
        self.assembler.pop("r8");  // s.len
        self.assembler.pop("rdx"); // s.ptr
        self.depth -= 24;
        self.emit_bytes_write_store(width, big_endian);
    }

    fn emit_bytes_write_float(&mut self, arguments: &[Expr], homes: &[(i64, &str)], width: i64, big_endian: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax"); // offset
        self.depth += 8;
        self.emit_float_expr(&arguments[2], homes);
        if width == 4 {
            self.assembler.cvtsd2ss("xmm0", "xmm0");
        }
        self.assembler.movq_to_reg("r9", "xmm0"); // bits
        self.assembler.pop("rcx"); // offset
        self.assembler.pop("r8");  // s.len
        self.assembler.pop("rdx"); // s.ptr
        self.depth -= 24;
        self.emit_bytes_write_store(width, big_endian);
    }

    fn emit_bytes_write_store(&mut self, width: i64, big_endian: bool) {
        let ok = self.fresh("bwle.ok");
        let trap = self.fresh("bwle.trap");
        self.assembler.cmp_imm("r8", width);
        self.assembler.jcc("b", &trap);
        self.assembler.sub_imm("r8", width);
        self.assembler.cmp_reg_reg("rcx", "r8");
        self.assembler.jcc("be", &ok);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&ok);
        self.assembler.lea_scale("rsi", "rdx", "rcx", 0, 0);
        if width == 2 {
            if big_endian {
                self.assembler.mov_reg_reg("r8", "r9");
                self.assembler.shift_imm(5, "r9", 8);
                self.assembler.mov_store8("rsi", 0, "r9");
                self.assembler.mov_store8("rsi", 1, "r8");
            } else {
                self.assembler.mov_reg_reg("r8", "r9");
                self.assembler.shift_imm(5, "r8", 8);
                self.assembler.mov_store8("rsi", 0, "r9");
                self.assembler.mov_store8("rsi", 1, "r8");
            }
        } else if width == 4 {
            if big_endian {
                self.assembler.bswap("r9");
                self.assembler.shift_imm(5, "r9", 32);
            }
            self.assembler.mov_store32("rsi", 0, "r9");
        } else {
            if big_endian {
                self.assembler.bswap("r9");
            }
            self.assembler.mov_store_reg("rsi", "r9");
        }
        self.assembler.mov_imm32("rax", width);
    }

    fn emit_bytes_read_int(&mut self, arguments: &[Expr], homes: &[(i64, &str)], width: i64, big_endian: bool) {
        self.emit_slice_into_rax_rdx(&arguments[0], homes);
        self.assembler.push("rax"); // s.ptr
        self.assembler.push("rdx"); // s.len
        self.depth += 16;
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rcx", "rax"); // offset
        self.assembler.pop("r8");  // s.len
        self.assembler.pop("rdx"); // s.ptr
        self.depth -= 16;
        let ok = self.fresh("brle.ok");
        let trap = self.fresh("brle.trap");
        self.assembler.cmp_imm("r8", width);
        self.assembler.jcc("b", &trap);
        self.assembler.sub_imm("r8", width);
        self.assembler.cmp_reg_reg("rcx", "r8");
        self.assembler.jcc("be", &ok);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&ok);
        self.assembler.lea_scale("rsi", "rdx", "rcx", 0, 0);
        if width == 2 {
            if big_endian {
                self.assembler.movzx_load8("rax", "rsi");
                self.assembler.shift_imm(4, "rax", 8);
                self.assembler.mov_load8_zx("rcx", "rsi", 1);
                self.assembler.binary(0x09, "rax", "rcx");
            } else {
                self.assembler.movzx_load8("rax", "rsi");
                self.assembler.mov_load8_zx("rcx", "rsi", 1);
                self.assembler.shift_imm(4, "rcx", 8);
                self.assembler.binary(0x09, "rax", "rcx");
            }
        } else if width == 4 {
            self.assembler.mov_load32("rax", "rsi", 0);
            if big_endian {
                self.assembler.bswap("rax");
                self.assembler.shift_imm(5, "rax", 32);
            }
        } else {
            self.assembler.mov_load("rax", "rsi");
            if big_endian {
                self.assembler.bswap("rax");
            }
        }
    }

    fn emit_slice_from(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_expression(&arguments[0], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.pop("rax");
        self.depth -= 8;
    }

    fn emit_buf_new(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_expression(&arguments[0], homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        // The bump overwrites rdx with the base address, so the cap is saved first.
        self.assembler.mov_reg_reg("r8", "rcx");
        self.emit_arena_bump();
        self.assembler.xor_zero("rdx");
    }

    fn emit_buf_push(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        // The byte is evaluated first and parked so a call in that position
        // cannot clobber the handle words.
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        let in_place = self.fresh("buf.inplace");
        let done = self.fresh("buf.done");
        self.assembler.pop("r9");
        self.depth -= 8;
        self.assembler.cmp_reg_reg("rdx", "r8");
        self.assembler.jcc("b", &in_place);
        let padding = if self.depth % 16 != 0 { 8 } else { 0 };
        if padding > 0 {
            self.assembler.sub_rsp(padding);
        }
        self.assembler.call(crate::runtime::BUF_GROW_LABEL);
        if padding > 0 {
            self.assembler.add_rsp(padding);
        }
        self.assembler.jmp(&done);
        self.assembler.label(&in_place);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.lea_scale("rsi", "rax", "rdx", 0, 0);
        self.assembler.mov_store8("rsi", 0, "r9");
        self.assembler.add_imm("rdx", 1);
        self.assembler.label(&done);
    }

    /// `buf_set(b, index, byte) -> Buf`: a checked random write (ADR-408).
    fn emit_buf_set(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_expression(&arguments[2], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.pop("r9");
        self.depth -= 8;
        self.assembler.pop("rsi");
        self.depth -= 8;
        let ok = self.fresh("bufset.ok");
        self.assembler.cmp_reg_reg("rsi", "rdx");
        self.assembler.jcc("b", &ok);
        self.emit_arena_trap();
        self.assembler.label(&ok);
        self.assembler.lea_scale("rsi", "rcx", "rsi", 0, 0);
        self.assembler.mov_store8("rsi", 0, "r9");
        self.assembler.mov_reg_reg("rax", "rcx");
    }

    /// `buf_set_u16_le(b, offset, v) -> Buf` and endian siblings: checked
    /// random-access integer writes into a `Buf` (ADR-700, ADR-702).
    fn emit_buf_set_int(&mut self, arguments: &[Expr], homes: &[(i64, &str)], width: i64, big_endian: bool) {
        self.emit_buf_set_value(arguments, homes, width, big_endian, false);
    }

    /// `buf_set_f32_le(b, offset, x) -> Buf` and siblings: checked random-access
    /// IEEE-754 float writes into a `Buf` (ADR-702).
    fn emit_buf_set_float(&mut self, arguments: &[Expr], homes: &[(i64, &str)], width: i64, big_endian: bool) {
        self.emit_buf_set_value(arguments, homes, width, big_endian, true);
    }

    fn emit_buf_set_value(&mut self, arguments: &[Expr], homes: &[(i64, &str)], width: i64, big_endian: bool, float: bool) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax");
        self.depth += 8;
        if float {
            self.emit_float_expr(&arguments[2], homes);
            if width == 4 {
                self.assembler.cvtsd2ss("xmm0", "xmm0");
            }
            self.assembler.movq_to_reg("rax", "xmm0");
        } else {
            self.emit_expression(&arguments[2], homes);
        }
        self.assembler.push("rax");
        self.depth += 8;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.pop("r9");
        self.depth -= 8;
        self.assembler.pop("rsi");
        self.depth -= 8;
        let ok = self.fresh("bset.ok");
        let trap = self.fresh("bset.trap");
        self.assembler.cmp_imm("rdx", width);
        self.assembler.jcc("b", &trap);
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.sub_imm("rax", width);
        self.assembler.cmp_reg_reg("rsi", "rax");
        self.assembler.jcc("be", &ok);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&ok);
        self.assembler.lea_scale("rsi", "rcx", "rsi", 0, 0);
        if width == 2 {
            self.assembler.mov_reg_reg("rax", "r9");
            if big_endian {
                self.assembler.shift_imm(5, "r9", 8);
                self.assembler.mov_store8("rsi", 0, "r9");
                self.assembler.mov_store8("rsi", 1, "rax");
            } else {
                self.assembler.shift_imm(5, "rax", 8);
                self.assembler.mov_store8("rsi", 0, "r9");
                self.assembler.mov_store8("rsi", 1, "rax");
            }
        } else if width == 4 {
            if big_endian {
                self.assembler.bswap("r9");
                self.assembler.shift_imm(5, "r9", 32);
            }
            self.assembler.mov_store32("rsi", 0, "r9");
        } else {
            if big_endian {
                self.assembler.bswap("r9");
            }
            self.assembler.mov_store_reg("rsi", "r9");
        }
        self.assembler.mov_reg_reg("rax", "rcx");
    }
    fn emit_map_new(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        self.emit_expression(&arguments[0], homes);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.push("rcx");
        self.depth += 8;
        self.assembler.mov_imm32("rsi", 0);
        self.assembler.lea_scale("rcx", "rsi", "rcx", 3, 0);
        self.emit_arena_bump();
        self.assembler.push("rax");
        self.depth += 8;
        self.assembler.mov_load_rsp_disp(8, "rcx");
        self.assembler.mov_imm32("rsi", 0);
        self.assembler.lea_scale("rcx", "rsi", "rcx", 3, 0);
        self.emit_arena_bump();
        // Words: keys (rax), values (rdx), len (r8), cap (r9).
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.pop("rax");
        self.depth -= 8;
        self.assembler.pop("r9");
        self.depth -= 8;
        self.assembler.xor_zero("r8");
    }

    fn emit_map_set(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_expression(&arguments[2], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.load_slot(slot + 3, "r9", homes);
        self.assembler.push("r9");
        self.depth += 8;
        self.assembler.mov_load_rsp_disp(16, "r9");
        self.assembler.xor_zero("rsi");
        let scan = self.fresh("map.scan");
        let hit = self.fresh("map.hit");
        let miss = self.fresh("map.miss");
        let full = self.fresh("map.full");
        let done = self.fresh("map.done");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "r8");
        self.assembler.jcc("ae", &miss);
        self.assembler.mov_load_indexed("rax", "rcx", "rsi", 3, 0);
        self.assembler.cmp_reg_reg("rax", "r9");
        self.assembler.jcc("e", &hit);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&hit);
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.mov_store_indexed("rdx", "rsi", 3, 0, "rax");
        self.assembler.jmp(&done);
        self.assembler.label(&miss);
        self.assembler.mov_load_rsp("rax");
        self.assembler.cmp_reg_reg("r8", "rax");
        self.assembler.jcc("ae", &full);
        self.assembler.mov_store_indexed("rcx", "rsi", 3, 0, "r9");
        self.assembler.mov_load_rsp_disp(8, "rax");
        self.assembler.mov_store_indexed("rdx", "rsi", 3, 0, "rax");
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&full);
        self.emit_arena_trap();
        self.assembler.label(&done);
        self.assembler.pop("r9");
        self.assembler.add_rsp(16);
        self.depth -= 24;
        self.assembler.mov_reg_reg("rax", "rcx");
    }

    fn emit_map_get(&mut self, arguments: &[Expr], homes: &[(i64, &str)], present: bool) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.emit_expression(&arguments[1], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.load_slot(slot, "rcx", homes);
        self.load_slot(slot + 1, "rdx", homes);
        self.load_slot(slot + 2, "r8", homes);
        self.assembler.mov_load_rsp("r9");
        self.assembler.xor_zero("rsi");
        let scan = self.fresh("map.scan");
        let hit = self.fresh("map.hit");
        let miss = self.fresh("map.miss");
        let done = self.fresh("map.done");
        self.assembler.label(&scan);
        self.assembler.cmp_reg_reg("rsi", "r8");
        self.assembler.jcc("ae", &miss);
        self.assembler.mov_load_indexed("rax", "rcx", "rsi", 3, 0);
        self.assembler.cmp_reg_reg("rax", "r9");
        self.assembler.jcc("e", &hit);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&hit);
        if present {
            self.assembler.mov_imm32("rax", 1);
        } else {
            self.assembler.mov_load_indexed("rax", "rdx", "rsi", 3, 0);
        }
        self.assembler.jmp(&done);
        self.assembler.label(&miss);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
        self.assembler.add_rsp(8);
        self.depth -= 8;
    }
    fn emit_buf_at(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        // A buffer over existing words: pointer from arg 0, length and
        // capacity both from arg 1.
        self.emit_expression(&arguments[0], homes);
        self.assembler.push("rax");
        self.depth += 8;
        self.emit_expression(&arguments[1], homes);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.pop("rax");
        self.depth -= 8;
    }
    fn emit_syscall(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        // Linux syscall: number in rax, args in rdi/rsi/rdx (ADR-607). The
        // numbers are the Linux ABI; on Windows the call traps like an exhausted
        // arena - Windows programs use extern kernel32 calls instead.
        if self.target == crate::target::Target::Windows {
            self.emit_arena_trap();
            return;
        }
        for argument in arguments {
            self.emit_expression(argument, homes);
            self.assembler.push("rax");
            self.depth += 8;
        }
        self.assembler.pop("rdx");
        self.assembler.pop("rsi");
        self.assembler.pop("rdi");
        self.assembler.pop("rax");
        self.depth -= 32;
        self.assembler.syscall();
    }
    fn emit_buf_view(&mut self, arguments: &[Expr], homes: &[(i64, &str)]) {
        let Some(slot) = aggregate_argument_slot(&arguments[0]) else { return };
        self.load_slot(slot, "rax", homes);
        self.load_slot(slot + 1, "rdx", homes);
    }
    /// arguments wait on the stack until all are known; stack arguments 4.. are stored
    /// into an outgoing area at `[rsp + 8(k-4)]`, where the callee reads them at
    /// `[rbp + 16 + 8(k-4)]` (SPEC Â§12).
    fn emit_ordered_call(&mut self, name: &str, arguments: &[Expr], homes: &[(i64, &str)],
                         callee_index: Option<usize>) {
        if self.emit_node_field_call(name, arguments, homes) {
            return;
        }
        if self.emit_buf_reader_call(name, arguments, homes) {
            return;
        }
        if self.emit_node_alloc_call(name, arguments, homes) {
            return;
        }
        let registers = crate::codegen::ARGUMENT_REGISTERS;
        // Word width of each argument: a slice is two words (data, length), a
        // struct or enum one word per slot, a scalar one (ADR-391, ADR-394).
        let mut total_words = 0i64;
        for index in 0..arguments.len() {
            total_words += self.call_parameter_width(callee_index, index).1;
        }
        // Signed saturating_sub clamps at i64::MIN, not zero: clamp explicitly.
        let stack_count = (total_words - 4).max(0);
        if stack_count > 0 {
            // Caller-saved homes are saved above the outgoing area, not between it and
            // the call as `call_site` would place them.
            for home in &self.extra_homes {
                self.assembler.push(home);
                self.depth += 8;
            }
        }
        let mut area = 8 * stack_count;
        if stack_count > 0 && (self.depth + area) % 16 != 0 {
            area += 8;
        }
        if area > 0 {
            self.assembler.sub_rsp(area);
            self.depth += area;
        }
        let mut parked = 0i64;
        let mut word = 0i64;
        for (index, argument) in arguments.iter().enumerate() {
            let (is_slice, width) = self.call_parameter_width(callee_index, index);
            if width > 1 && !is_slice {
                // A struct or enum argument travels one word per slot, in order.
                for offset in 0..width {
                    self.emit_aggregate_word(argument, offset, homes);
                    self.park_word(word + offset, &mut parked);
                }
                word += width;
                continue;
            }
            if self.call_parameter_is_float(callee_index, index) {
                // The float's bits travel like an integer's and land in the
                // positional xmm register after the pops.
                self.emit_float_expr(argument, homes);
                self.assembler.movq_to_reg("rax", "xmm0");
            } else {
                self.emit_call_argument(argument, homes);
            }
            self.park_word(word, &mut parked);
            if is_slice {
                // A nested slice call already left its length in rdx; asking again
                // would evaluate the call twice and take a pointer as the length.
                if matches!(crate::optimize::peel_parens(Some(argument)).unwrap(), Expr::Call { .. }) {
                    self.assembler.mov_reg_reg("rax", "rdx");
                } else {
                    self.emit_slice_length(argument, homes);
                }
                self.park_word(word + 1, &mut parked);
            }
            word += width;
        }
        for word_index in (0..total_words.min(4)).rev() {
            self.assembler.pop(registers[word_index as usize]);
            self.depth -= 8;
        }
        let mut float_word = 0i64;
        for index in 0..arguments.len() {
            let (_, width) = self.call_parameter_width(callee_index, index);
            if self.call_parameter_is_float(callee_index, index) && float_word < 4 {
                self.assembler.movq_from_reg(
                    ["xmm0", "xmm1", "xmm2", "xmm3"][float_word as usize],
                    registers[float_word as usize]);
            }
            float_word += width;
        }
        if stack_count == 0 {
            if self.emit_token_reader_call(name, arguments.len()) {
                return;
            }
            if self.emit_trivial_call(name) {
                return;
            }
            if name == "word_at_pack" && arguments.len() == 2
                && self.call_signature_is("word_at_pack", &["[]u8", "i64"], "[]u8")
            {
                self.emit_word_at_pack_call();
                return;
            }
            if name == "slice_equal" && arguments.len() == 2
                && self.call_signature_is("slice_equal", &["[]u8", "[]u8"], "i64")
            {
                self.emit_slice_equal_call();
                return;
            }
            if name == "name_hash" && arguments.len() == 1
                && self.call_signature_is("name_hash", &["[]u8"], "i64")
            {
                self.emit_name_hash_call();
                return;
            }
            if name == "buf_put_i32_le" && arguments.len() == 2
                && self.call_signature_is("buf_put_i32_le", &["Buf", "i64"], "Buf")
            {
                let slow = self.fresh("bp32i.slow");
                let done = self.fresh("bp32i.done");
                self.assembler.lea_imm("rax", "rdx", 4);
                self.assembler.cmp_reg_reg("rax", "r8");
                self.assembler.jcc("a", &slow);
                self.assembler.mov_store_indexed("rcx", "rdx", 0, 0, "r9");
                self.assembler.add_imm("rdx", 4);
                self.assembler.mov_reg_reg("rax", "rcx");
                self.assembler.jmp(&done);
                self.assembler.label(&slow);
            self.call_site(&function_label("buf_put_i32_le"));
            self.assembler.label(&done);
            return;
        }
        if (name == "emit_load_slot" || name == "emit_store_slot") && arguments.len() == 2
            && self.call_signature_is(name, &["Buf", "i64"], "Buf")
        {
            let slow = self.fresh("sopc.slow");
            let done = self.fresh("sopc.done");
            let opcode = if name == "emit_load_slot" { [72i64, 139, 133] } else { [72, 137, 133] };
            self.assembler.lea_imm("rax", "rdx", 7);
            self.assembler.cmp_reg_reg("rax", "r8");
            self.assembler.jcc("a", &slow);
            self.assembler.lea_scale("rsi", "rcx", "rdx", 0, 0);
            for (index, byte) in opcode.iter().enumerate() {
                self.assembler.mov_imm32("rax", *byte);
                self.assembler.mov_store8("rsi", index as i64, "rax");
            }
            self.assembler.mov_reg_reg("rax", "r9");
            self.assembler.imul_imm("rax", "rax", -8);
            self.assembler.mov_store32("rsi", 3, "rax");
            self.assembler.add_imm("rdx", 7);
            self.assembler.mov_reg_reg("rax", "rcx");
            self.assembler.jmp(&done);
            self.assembler.label(&slow);
            self.call_site(&function_label(name));
            self.assembler.label(&done);
            return;
        }
        if arguments.len() == 2 && self.call_signature_is(name, &["Buf", "i64"], "i64") {
                let slot_scan = match name {
                    "slot_find" => Some((8, 48)),
                    "slot_width" => Some((16, 1)),
                    "slot_type" => Some((24, 0)),
                    _ => None,
                };
                if let Some((offset, default)) = slot_scan {
                    self.emit_slot_scan_call(offset, default);
                    return;
                }
                if name == "label_find" {
                    self.emit_label_find_call();
                    return;
                }
                if name == "fixup_site" || name == "fixup_hash" {
                    let base = if name == "fixup_site" { 8 } else { 16 };
                    self.emit_fixup_field_call(base);
                    return;
                }
            }
            if self.try_emit_foreign_inline(name, arguments, homes) {
                return;
            }
            let label = self.call_target(name, callee_index);
            self.call_site(&label);
            return;
        }
        if name == "word_is" && arguments.len() == 4
            && self.call_signature_is("word_is", &["[]u8", "[]u8", "i64", "[]u8"], "i64")
        {
            self.emit_word_is_inline();
            self.assembler.add_rsp(area);
            self.depth -= area;
            for home in self.extra_homes.iter().rev() {
                self.assembler.pop(home);
                self.depth -= 8;
            }
            return;
        }
        let push_count = match name {
            "push2" if arguments.len() == 3 => Some(2i64),
            "push3" if arguments.len() == 4 => Some(3),
            "push4" if arguments.len() == 5 => Some(4),
            _ => None,
        };
        if let Some(count) = push_count {
            let params: &[&str] = match count {
                2 => &["Buf", "i64", "i64"],
                3 => &["Buf", "i64", "i64", "i64"],
                _ => &["Buf", "i64", "i64", "i64", "i64"],
            };
            if self.call_signature_is(name, params, "Buf") {
                self.emit_push_inline(count);
                self.assembler.add_rsp(area);
                self.depth -= area;
                for home in self.extra_homes.iter().rev() {
                    self.assembler.pop(home);
                    self.depth -= 8;
                }
                return;
            }
        }
        if name == "node_set" && arguments.len() == 6
            && self.call_signature_is("node_set",
                &["Buf", "i64", "i64", "i64", "i64", "i64"], "i64")
        {
            self.emit_node_set_inline();
            self.assembler.add_rsp(area);
            self.depth -= area;
            for home in self.extra_homes.iter().rev() {
                self.assembler.pop(home);
                self.depth -= 8;
            }
            return;
        }
        if (name == "emit_patch_i32" || name == "fixup_put" || name == "label_put")
            && arguments.len() == 3
            && self.call_signature_is(name, &["Buf", "i64", "i64"], "Buf")
        {
            if name == "emit_patch_i32" {
                self.emit_patch_i32_inline();
            } else {
                self.emit_table_put_inline();
            }
            self.assembler.add_rsp(area);
            self.depth -= area;
            for home in self.extra_homes.iter().rev() {
                self.assembler.pop(home);
                self.depth -= 8;
            }
            return;
        }
        let label = self.call_target(name, callee_index);
        self.assembler.call(&label);
        self.assembler.add_rsp(area);
        self.depth -= area;
        for home in self.extra_homes.iter().rev() {
            self.assembler.pop(home);
            self.depth -= 8;
        }
    }

    fn call_parameter_width(&self, callee_index: Option<usize>, index: usize) -> (bool, i64) {
        callee_index
            .and_then(|callee| self.functions[callee].parameters.get(index))
            .map(|parameter| (parameter.type_name.starts_with("[]"),
                              self.parameter_word_count(&parameter.type_name)))
            .unwrap_or((false, 1))
    }

    fn call_parameter_is_float(&self, callee_index: Option<usize>, index: usize) -> bool {
        callee_index
            .and_then(|callee| self.functions[callee].parameters.get(index))
            .is_some_and(|parameter| parameter.type_name == "f64" && parameter.array_size.is_none())
    }

    fn call_signature_is(&self, name: &str, parameters: &[&str], result: &str) -> bool {
        self.function_index.get(name).is_some_and(|index| {
            let function = &self.functions[*index];
            function.return_type == result
                && function.parameters.len() == parameters.len()
                && function.parameters.iter().zip(parameters).all(|(parameter, wanted)| {
                    parameter.type_name == *wanted && parameter.array_size.is_none()
                })
        })
    }

    /// `node_alloc(nodes)` at the call site (ADR-634): the parser allocates one
    /// node per AST cell, so the framed call and its ordered argument marshal
    /// are paid over forty thousand times per walk. The Buf binding's data and
    /// length are already in slots; the native body's length guard, counter
    /// increment and exit-3 trap run here instead.
    /// `slot_find` / `slot_width` / `slot_type` after the ordered binding
    /// filled rcx (data), rdx (length), r8 (capacity) and r9 (pack): a backward
    /// scan of the 32-byte slot rows with direct 8-byte loads; `offset` is the
    /// answer field from the pack word (8 slot, 16 width, 24 type hash) and
    /// `default` answers a miss.
    fn emit_slot_scan_call(&mut self, offset: i64, default: i64) {
        let trap = self.fresh("slots.trap");
        let again = self.fresh("slots.again");
        let next = self.fresh("slots.next");
        let miss = self.fresh("slots.miss");
        let done = self.fresh("slots.done");
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.mov_load("r8", "rcx");
        self.assembler.label(&again);
        self.assembler.sub_imm("r8", 1);
        self.assembler.test("r8");
        self.assembler.jcc("s", &miss);
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.shift_imm(4, "rdx", 5);
        self.assembler.mov_load_indexed("rax", "rcx", "rdx", 0, 8);
        self.assembler.cmp_reg_reg("rax", "r9");
        self.assembler.jcc("ne", &next);
        self.assembler.mov_load_indexed("rax", "rcx", "rdx", 0, 8 + offset);
        self.assembler.jmp(&done);
        self.assembler.label(&next);
        self.assembler.jmp(&again);
        self.assembler.label(&miss);
        self.assembler.mov_imm32("rax", default);
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
    }

    /// `label_find` after the ordered binding: forward scan of 16-byte label
    /// rows (hash at 8 + i * 16, offset at 16 + i * 16), -1 on a miss.
    fn emit_label_find_call(&mut self) {
        let trap = self.fresh("lfind.trap");
        let again = self.fresh("lfind.again");
        let next = self.fresh("lfind.next");
        let miss = self.fresh("lfind.miss");
        let done = self.fresh("lfind.done");
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.mov_load("r8", "rcx");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&again);
        self.assembler.cmp_reg_reg("rdx", "r8");
        self.assembler.jcc("ge", &miss);
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.shift_imm(4, "rax", 4);
        self.assembler.mov_load_indexed("rax", "rcx", "rax", 0, 8);
        self.assembler.cmp_reg_reg("rax", "r9");
        self.assembler.jcc("ne", &next);
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.shift_imm(4, "rax", 4);
        self.assembler.mov_load_indexed("rax", "rcx", "rax", 0, 16);
        self.assembler.jmp(&done);
        self.assembler.label(&next);
        self.assembler.add_imm("rdx", 1);
        self.assembler.jmp(&again);
        self.assembler.label(&miss);
        self.assembler.mov_imm64("rax", -1);
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
    }

    /// `fixup_site` / `fixup_hash` after the ordered binding: read the 8-byte
    /// field at `base + index * 16` with the same negative/overflow trap check
    /// as `read_i64_le`.
    fn emit_fixup_field_call(&mut self, base: i64) {
        let trap = self.fresh("ffld.trap");
        let done = self.fresh("ffld.done");
        self.assembler.mov_reg_reg("rax", "r9");
        self.assembler.shift_imm(4, "rax", 4);
        if base != 0 {
            self.assembler.add_imm("rax", base);
        }
        self.assembler.test("rax");
        self.assembler.jcc("s", &trap);
        self.assembler.lea_imm("r9", "rax", 8);
        self.assembler.cmp_reg_reg("r9", "rdx");
        self.assembler.jcc("a", &trap);
        self.assembler.mov_load_indexed("rax", "rcx", "rax", 0, 0);
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
    }

    /// `name_hash(text)` after the ordered binding filled rcx (data) and rdx
    /// (length): djb2 with multiplier 33, in place with rax as the hash and
    /// r8 the index; scratch r9 holds each zero-extended byte.
    fn emit_name_hash_call(&mut self) {
        let again = self.fresh("nhash.loop");
        let done = self.fresh("nhash.done");
        self.assembler.mov_imm32("rax", 5381);
        self.assembler.xor_zero("r8");
        self.assembler.label(&again);
        self.assembler.cmp_reg_reg("r8", "rdx");
        self.assembler.jcc("ae", &done);
        self.assembler.movzx_load8_sib("r9", "rcx", "r8");
        self.assembler.imul_imm("rax", "rax", 33);
        self.assembler.binary(0x01, "rax", "r9");
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&again);
        self.assembler.label(&done);
    }

    /// `slice_equal(left, right)` after the ordered binding filled the two slice
    /// pairs (rcx/rdx and r8/r9): unequal lengths answer 0 immediately, equal
    /// lengths compare bytes with one repz cmpsb, preserving the scratch pair.
    fn emit_slice_equal_call(&mut self) {
        let noteq = self.fresh("sliceeq.noteq");
        let done = self.fresh("sliceeq.done");
        self.assembler.cmp_reg_reg("rdx", "r9");
        self.assembler.jcc("ne", &noteq);
        self.push_compare_scratch();
        self.assembler.mov_reg_reg("rsi", "rcx");
        self.assembler.mov_reg_reg("rdi", "r8");
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.xor_zero("rax");
        self.assembler.repz_cmpsb();
        self.assembler.setcc("z");
        self.pop_compare_scratch();
        self.assembler.jmp(&done);
        self.assembler.label(&noteq);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    /// `word_at_pack(text, packed)` after the ordered binding filled rcx (text
    /// data), rdx (text length) and r8 (pack): the native body's four moves,
    /// returning the slice in rax/rdx, without a framed call.
    fn emit_word_at_pack_call(&mut self) {
        let empty = self.fresh("watp.empty");
        let done = self.fresh("watp.done");
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.shift_imm(5, "rax", 32);
        self.assembler.mov_reg_reg("r9", "r8");
        self.assembler.shift_imm(4, "r9", 32);
        self.assembler.shift_imm(5, "r9", 32);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.binary(0x01, "r8", "r9");
        self.assembler.cmp_reg_reg("r8", "rdx");
        self.assembler.jcc("a", &empty);
        self.assembler.binary(0x01, "rax", "rcx");
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// `emit_patch_i32(out, at, value)` in place after the ordered binding:
    /// rcx data, rdx length, r8 capacity, r9 at, value at [rsp]. Each of the
    /// four `buf_set` byte checks collapses into at < len and at + 3 < len,
    /// then one 32-bit store; the buffer is returned in rax/rdx/r8.
    fn emit_patch_i32_inline(&mut self) {
        let trap = self.fresh("patch.trap");
        let done = self.fresh("patch.done");
        self.assembler.mov_load_rsp_disp(0, "rsi");
        self.assembler.cmp_reg_reg("r9", "rdx");
        self.assembler.jcc("ae", &trap);
        self.assembler.lea_imm("rax", "r9", 3);
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("ae", &trap);
        self.assembler.lea_scale("r11", "rcx", "r9", 0, 0);
        self.assembler.mov_store32("r11", 0, "rsi");
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
    }

    /// `fixup_put` / `label_put` in place after the ordered binding: rcx data,
    /// rdx length, r8 capacity, r9 first word, second word at [rsp]. Writes the
    /// two 8-byte fields at 8 + count * 16 and 16 + count * 16 with the
    /// library's bounds checks, stores count + 1 in the header and returns the
    /// buffer in rax/rdx/r8.
    fn emit_table_put_inline(&mut self) {
        let trap = self.fresh("tput.trap");
        let done = self.fresh("tput.done");
        self.assembler.mov_load_rsp_disp(0, "rsi");
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.mov_load("rax", "rcx");
        self.assembler.mov_reg_reg("r11", "rax");
        self.assembler.shift_imm(4, "r11", 4);
        self.assembler.add_imm("r11", 8);
        self.assembler.sub_imm("rdx", 8);
        self.assembler.cmp_reg_reg("r11", "rdx");
        self.assembler.jcc("a", &trap);
        self.assembler.mov_store_indexed("rcx", "r11", 0, 0, "r9");
        self.assembler.add_imm("r11", 8);
        self.assembler.cmp_reg_reg("r11", "rdx");
        self.assembler.jcc("a", &trap);
        self.assembler.mov_store_indexed("rcx", "r11", 0, 0, "rsi");
        self.assembler.add_imm("rax", 1);
        self.assembler.mov_store_reg("rcx", "rax");
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.add_imm("rdx", 8);
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
    }

    /// Special body for `emit_patch_i32`: same checks and store, in place.
    fn emit_patch_i32_body(&mut self, parameters: &[crate::syntax::Parameter],
                           homes: &[(i64, &str)]) {
        let b = parameters[0].slot;
        let at = parameters[1].slot;
        let value = parameters[2].slot;
        let trap = self.fresh("patch.trap");
        let done = self.fresh("patch.done");
        self.load_slot(b, "rax", homes);
        self.load_slot(b + 1, "rdx", homes);
        self.load_slot(b + 2, "r8", homes);
        self.load_slot(at, "r9", homes);
        self.load_slot(value, "rsi", homes);
        self.assembler.cmp_reg_reg("r9", "rdx");
        self.assembler.jcc("ae", &trap);
        self.assembler.lea_imm("rcx", "r9", 3);
        self.assembler.cmp_reg_reg("rcx", "rdx");
        self.assembler.jcc("ae", &trap);
        self.assembler.lea_scale("rcx", "rax", "r9", 0, 0);
        self.assembler.mov_store32("rcx", 0, "rsi");
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
    }

    /// Special body for `fixup_put` / `label_put`: appends two 8-byte fields
    /// at 8 + count * 16 and bumps the header count at [0..8].
    fn emit_table_put_body(&mut self, parameters: &[crate::syntax::Parameter],
                           homes: &[(i64, &str)]) {
        let b = parameters[0].slot;
        let first = parameters[1].slot;
        let second = parameters[2].slot;
        let trap = self.fresh("tput.trap");
        let done = self.fresh("tput.done");
        self.load_slot(b, "rcx", homes);
        self.load_slot(b + 1, "rdx", homes);
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.mov_load("rax", "rcx");
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.shift_imm(4, "r8", 4);
        self.assembler.add_imm("r8", 8);
        self.assembler.sub_imm("rdx", 8);
        self.assembler.cmp_reg_reg("r8", "rdx");
        self.assembler.jcc("a", &trap);
        self.load_slot(first, "r9", homes);
        self.assembler.mov_store_indexed("rcx", "r8", 0, 0, "r9");
        self.assembler.add_imm("r8", 8);
        self.assembler.cmp_reg_reg("r8", "rdx");
        self.assembler.jcc("a", &trap);
        self.load_slot(second, "rsi", homes);
        self.assembler.mov_store_indexed("rcx", "r8", 0, 0, "rsi");
        self.assembler.add_imm("rax", 1);
        self.assembler.mov_store_reg("rcx", "rax");
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
        self.load_slot(b, "rax", homes);
        self.load_slot(b + 1, "rdx", homes);
        self.load_slot(b + 2, "r8", homes);
    }

    /// `word_is(text, tokens, index, want)` in place after the ordered binding:
    /// rcx text data, rdx text length, r8 token data, r9 token length and the
    /// trailing words at [rsp] (index), [rsp+8] (want data), [rsp+16] (want
    /// length). Same record decode and guards as the native body, then one
    /// repz cmpsb; the scratch pair is saved only on the compare path.
    fn emit_word_is_inline(&mut self) {
        let bad = self.fresh("wi.bad");
        let trap = self.fresh("wi.trap");
        let side = self.fresh("wi.side");
        let have = self.fresh("wi.have");
        let done = self.fresh("wi.done");
        self.assembler.mov_load_rsp_disp(0, "rax");
        self.assembler.test("rax");
        self.assembler.jcc("s", &bad);
        self.assembler.lea_index("rsi", "rax", 2, 8);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("g", &bad);
        self.assembler.shift_imm(4, "rax", 2);
        self.assembler.cmp_imm("rsi", 8);
        self.assembler.jcc("l", &trap);
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.mov_load_indexed("rax", "rdx", "rax", 0, 0);
        self.assembler.test_imm("rax", 7);
        self.assembler.jcc("e", &side);
        self.assembler.mov_reg_reg("rsi", "rax");
        self.assembler.arith_imm(4, "rsi", 7);
        self.assembler.cmp_imm("rsi", 2);
        self.assembler.jcc("ne", &bad);
        self.assembler.shift_imm(4, "rax", 32);
        self.assembler.shift_imm(5, "rax", 35);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.shift_imm(5, "r8", 9);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(4, "rdx", 55);
        self.assembler.shift_imm(5, "rdx", 55);
        self.assembler.jmp(&have);
        self.assembler.label(&side);
        self.assembler.shift_imm(4, "rax", 32);
        self.assembler.shift_imm(5, "rax", 35);
        self.assembler.test("rax");
        self.assembler.jcc("e", &bad);
        self.assembler.mov_reg_reg("r8", "r9");
        self.assembler.binary(0x29, "r8", "rax");
        self.assembler.test("r8");
        self.assembler.jcc("s", &bad);
        self.assembler.mov_reg_reg("rsi", "r8");
        self.assembler.add_imm("rsi", 8);
        self.assembler.cmp_reg_reg("rsi", "r9");
        self.assembler.jcc("g", &bad);
        self.assembler.mov_load_indexed("rax", "rdx", "r8", 0, 0);
        self.assembler.mov_reg_reg("rsi", "rax");
        self.assembler.shift_imm(5, "rsi", 60);
        self.assembler.cmp_imm("rsi", 2);
        self.assembler.jcc("ne", &bad);
        self.assembler.shift_imm(4, "rax", 4);
        self.assembler.shift_imm(5, "rax", 4);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.shift_imm(5, "r8", 32);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(4, "rdx", 32);
        self.assembler.shift_imm(5, "rdx", 32);
        self.assembler.label(&have);
        self.assembler.mov_load_rsp_disp(16, "rax");
        self.assembler.cmp_reg_reg("rdx", "rax");
        self.assembler.jcc("ne", &bad);
        self.push_compare_scratch();
        self.assembler.mov_reg_reg("rsi", "rcx");
        self.assembler.lea_scale("rsi", "rsi", "r8", 0, 0);
        self.assembler.mov_load_rsp_disp(24, "rdi");
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.xor_zero("rax");
        self.assembler.repz_cmpsb();
        self.assembler.setcc("z");
        self.pop_compare_scratch();
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&bad);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    /// `push2`/`push3`/`push4(b, v0, ...)` after the ordered binding: rcx data,
    /// rdx length, r8 capacity, r9 first byte, and the remaining bytes at
    /// [rsp+0], [rsp+8], ... A single len + count <= capacity check and N byte
    /// stores replace N separate `buf_push` checks; the slow path calls the
    /// library helper with the same stack layout.
    fn emit_push_inline(&mut self, count: i64) {
        let slow = self.fresh("push.slow");
        let done = self.fresh("push.done");
        self.assembler.lea_imm("rax", "rdx", count);
        self.assembler.cmp_reg_reg("rax", "r8");
        self.assembler.jcc("a", &slow);
        self.assembler.lea_scale("rsi", "rcx", "rdx", 0, 0);
        self.assembler.mov_store8("rsi", 0, "r9");
        for index in 1..count {
            self.assembler.mov_load_rsp_disp(8 * (index - 1), "rax");
            self.assembler.mov_store8("rsi", index, "rax");
        }
        self.assembler.add_imm("rdx", count);
        self.assembler.mov_reg_reg("rax", "rcx");
        self.assembler.jmp(&done);
        self.assembler.label(&slow);
        self.assembler.call(&function_label(if count == 2 { "push2" } else if count == 3 { "push3" } else { "push4" }));
        self.assembler.label(&done);
    }

    /// `node_set(nodes, id, kind, value, first, next)` after the ordered
    /// binding: rcx data, rdx length, r8 capacity, r9 id and the four trailing
    /// words at [rsp], [rsp+8], [rsp+16], [rsp+24]. The native body's two
    /// checked stores run here instead of paying the framed call and its stack
    /// argument marshal for every AST node.
    fn emit_node_set_inline(&mut self) {
        let trap = self.fresh("nset.trap");
        let done = self.fresh("nset.done");
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.sub_imm("rdx", 8);
        self.assembler.mov_reg_reg("rax", "r9");
        self.assembler.shift_imm(4, "rax", 4);
        self.assembler.add_imm("rax", 8);
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("a", &trap);
        self.assembler.mov_load_rsp_disp(8, "rsi");
        self.assembler.mov_store_indexed("rcx", "rax", 0, 0, "rsi");
        self.assembler.add_imm("rax", 8);
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("a", &trap);
        self.assembler.mov_load_rsp_disp(0, "rsi");
        self.assembler.arith_imm(4, "rsi", 255);
        self.assembler.mov_load_rsp_disp(16, "r8");
        self.assembler.shift_imm(4, "r8", 36);
        self.assembler.shift_imm(5, "r8", 28);
        self.assembler.binary(0x09, "rsi", "r8");
        self.assembler.mov_load_rsp_disp(24, "r8");
        self.assembler.shift_imm(4, "r8", 36);
        self.assembler.binary(0x09, "rsi", "r8");
        self.assembler.mov_store_indexed("rcx", "rax", 0, 0, "rsi");
        self.assembler.mov_reg_reg("rax", "r9");
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
    }

    fn emit_node_alloc_call(&mut self, name: &str, arguments: &[Expr],
                            homes: &[(i64, &str)]) -> bool {
        if name != "node_alloc" || arguments.len() != 1
            || !self.call_signature_is("node_alloc", &["Buf"], "i64")
        {
            return false;
        }
        let Expr::Name { slot, .. } = crate::optimize::peel_parens(Some(&arguments[0])).unwrap()
        else {
            return false;
        };
        let trap = self.fresh("nalloc.trap");
        let done = self.fresh("nalloc.done");
        self.load_slot(*slot, "rcx", homes);
        self.load_slot(*slot + 1, "rdx", homes);
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.mov_load("rax", "rcx");
        self.assembler.lea_imm("r9", "rax", 1);
        self.assembler.mov_store_reg("rcx", "r9");
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
        true
    }

    /// Tiny library helpers whose argument words are already in the argument
    /// registers after the ordered binding: `pack(node, next)` is one shift and
    /// one LEA, `unpack_node` a 32-bit move (zero-extending), `unpack_next` a
    /// shift. The parser calls them on every expression result and child link.
    fn emit_trivial_call(&mut self, name: &str) -> bool {
        match name {
            "pack" if self.call_signature_is("pack", &["i64", "i64"], "i64") => {
                self.assembler.shift_imm(4, "rdx", 32);
                self.assembler.lea_scale("rax", "rcx", "rdx", 0, 0);
                true
            }
            "unpack_node" if self.call_signature_is("unpack_node", &["i64"], "i64") => {
                self.assembler.mov_reg_reg32("rax", "rcx");
                true
            }
            "unpack_next" if self.call_signature_is("unpack_next", &["i64"], "i64") => {
                self.assembler.mov_reg_reg("rax", "rcx");
                self.assembler.shift_imm(5, "rax", 32);
                true
            }
            _ => false,
        }
    }

    /// `type_lookup(types, name_hash)` lowered at the call site (ADR-630): four
    /// argument words fit the registers, so the ordered binding already holds
    /// data, length and the hash; the body then runs here instead of a call
    /// with a frame of its own. The scan is the library's - backwards from the
    /// count, 16-byte entries of (hash, type), the first match wins, and a miss
    /// answers -1 - and `type_count`/`error_count` are the single-load reads
    /// the same gate covers.
    fn emit_buf_reader_call(&mut self, name: &str, arguments: &[Expr],
                            homes: &[(i64, &str)]) -> bool {
        if name == "type_count" || name == "sig_count" || name == "error_count"
            || name == "node_count" || name == "fixup_count"
        {
            if arguments.len() != 1 {
                return false;
            }
            let Expr::Name { slot, .. } = crate::optimize::peel_parens(Some(&arguments[0])).unwrap()
            else {
                return false;
            };
            let trap = self.fresh("count.trap");
            let done = self.fresh("count.done");
            self.load_slot(*slot + 1, "rdx", homes);
            self.assembler.cmp_imm("rdx", 8);
            self.assembler.jcc("b", &trap);
            self.load_slot(*slot, "rcx", homes);
            self.assembler.mov_load("rax", "rcx");
            self.assembler.jmp(&done);
            self.assembler.label(&trap);
            self.emit_arena_trap();
            self.assembler.label(&done);
            return true;
        }
        if (name != "type_lookup" && name != "sig_lookup") || arguments.len() != 2 {
            return false;
        }
        let Expr::Name { slot, .. } = crate::optimize::peel_parens(Some(&arguments[0])).unwrap()
        else {
            return false;
        };
        if !matches!(crate::optimize::peel_parens(Some(&arguments[1])).unwrap(),
                     Expr::Name { .. } | Expr::IntLiteral { .. })
        {
            return false;
        }
        let types = *slot;
        let trap = self.fresh("tl.trap");
        let again = self.fresh("tl.loop");
        let done = self.fresh("tl.done");
        let miss = self.fresh("tl.miss");
        // data rcx, length rdx, hash r9, cursor r8, type-byte base rdx.
        self.load_slot(types + 1, "rdx", homes);
        self.emit_value_into(&arguments[1], "r9", homes);
        self.assembler.cmp_imm("rdx", 16);
        self.assembler.jcc("b", &trap);
        self.load_slot(types, "rcx", homes);
        self.assembler.mov_load("r8", "rcx");
        self.assembler.mov_load32("rdx", "rcx", 8);
        self.assembler.shift_imm(4, "rdx", 3);
        self.assembler.lea_scale("rdx", "rcx", "rdx", 0, 16);
        self.assembler.label(&again);
        self.assembler.test("r8");
        self.assembler.jcc("le", &miss);
        self.assembler.sub_imm("r8", 1);
        self.assembler.mov_load_indexed("rax", "rcx", "r8", 3, 16);
        self.assembler.cmp_reg_reg("rax", "r9");
        let next = self.fresh("tl.next");
        self.assembler.jcc("ne", &next);
        self.assembler.movzx_load8_sib("rax", "rdx", "r8");
        self.assembler.jmp(&done);
        self.assembler.label(&next);
        self.assembler.jmp(&again);
        self.assembler.label(&miss);
        self.assembler.xor_zero("rax");
        self.assembler.sub_imm("rax", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
        true
    }

    /// `node_field(nodes, id, which)` lowered straight at the call site when all
    /// three arguments are simple - a Buf binding, and slot values or literals
    /// that emit no call and therefore cannot clobber the registers the load
    /// holds. The Buf is three words, so the generic path must marshal five and
    /// the register-only inline never reaches it; the library makes this call
    /// 1,020 times and the type checker alone 6 to 10 times per node visit
    /// (ADR-630). The sequence is the ADR-624 body: a negative id answers zero
    /// before any load, the length guard and the field offset keep the same
    /// exit-3 trap, and an id at or past the count answers zero.
    fn emit_node_field_call(&mut self, name: &str, arguments: &[Expr],
                            homes: &[(i64, &str)]) -> bool {
        if name != "node_field" || arguments.len() != 3 {
            return false;
        }
        let Expr::Name { slot, .. } = crate::optimize::peel_parens(Some(&arguments[0])).unwrap()
        else {
            return false;
        };
        let simple = |expression: &Expr| {
            matches!(crate::optimize::peel_parens(Some(expression)).unwrap(),
                     Expr::Name { .. } | Expr::IntLiteral { .. })
        };
        if !simple(&arguments[1]) || !simple(&arguments[2]) {
            return false;
        }
        let literal_which = match crate::optimize::peel_parens(Some(&arguments[2])).unwrap() {
            Expr::IntLiteral { value, .. } if *value <= 3 => Some(*value as i64),
            _ => None,
        };
        let nodes = *slot;
        let bad = self.fresh("nf.bad");
        let trap = self.fresh("nf.trap");
        let done = self.fresh("nf.done");
        // data rcx, length rdx, id r8, which r9, meta rdx - none of these four
        // evaluations is a call, so no register below is disturbed, and the
        // extra home registers r10/r11 are left alone.
        self.load_slot(nodes + 1, "rdx", homes);
        self.emit_value_into(&arguments[1], "r8", homes);
        if literal_which.is_none() {
            self.emit_value_into(&arguments[2], "r9", homes);
        }
        self.assembler.test("r8");
        self.assembler.jcc("s", &bad);
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.load_slot(nodes, "rcx", homes);
        self.assembler.mov_load("rax", "rcx");
        self.assembler.cmp_reg_reg("r8", "rax");
        self.assembler.jcc("ge", &bad);
        self.assembler.shift_imm(4, "r8", 4);
        self.assembler.add_imm("r8", 8);
        self.assembler.lea_imm("rax", "r8", 8);
        self.assembler.sub_imm("rdx", 8);
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("a", &trap);
        if let Some(which) = literal_which {
            match which {
                0 => {
                    self.assembler.mov_load_indexed("rax", "rcx", "r8", 0, 8);
                    self.assembler.arith_imm(4, "rax", 255);
                }
                1 => {
                    self.assembler.mov_load_indexed("rax", "rcx", "r8", 0, 0);
                }
                2 => {
                    self.assembler.mov_load_indexed("rax", "rcx", "r8", 0, 8);
                    self.assembler.shift_imm(4, "rax", 28);
                    self.assembler.shift_imm(7, "rax", 36);
                }
                _ => {
                    self.assembler.mov_load_indexed("rax", "rcx", "r8", 0, 8);
                    self.assembler.shift_imm(7, "rax", 36);
                }
            }
            self.assembler.jmp(&done);
        } else {
            let kind = self.fresh("nf.kind");
            let value = self.fresh("nf.value");
            let first = self.fresh("nf.first");
            let next = self.fresh("nf.next");
            self.assembler.mov_load_indexed("rdx", "rcx", "r8", 0, 8);
            self.assembler.cmp_imm("r9", 0);
            self.assembler.jcc("e", &kind);
            self.assembler.cmp_imm("r9", 1);
            self.assembler.jcc("e", &value);
            self.assembler.cmp_imm("r9", 2);
            self.assembler.jcc("e", &first);
            self.assembler.cmp_imm("r9", 3);
            self.assembler.jcc("e", &next);
            self.assembler.xor_zero("rax");
            self.assembler.jmp(&done);
            self.assembler.label(&kind);
            self.assembler.mov_reg_reg("rax", "rdx");
            self.assembler.arith_imm(4, "rax", 255);
            self.assembler.jmp(&done);
            self.assembler.label(&value);
            self.assembler.mov_load_indexed("rax", "rcx", "r8", 0, 0);
            self.assembler.jmp(&done);
            self.assembler.label(&first);
            self.assembler.mov_reg_reg("rax", "rdx");
            self.assembler.shift_imm(4, "rax", 28);
            self.assembler.shift_imm(7, "rax", 36);
            self.assembler.jmp(&done);
            self.assembler.label(&next);
            self.assembler.mov_reg_reg("rax", "rdx");
            self.assembler.shift_imm(7, "rax", 36);
            self.assembler.jmp(&done);
        }
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&bad);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
        true
    }

    /// A call to one of the packed-record readers (ADR-623) lowers inline: the
    /// ordered binding already placed the slice data in rcx, its length in rdx
    /// and the index in r8, so the guard and the record read run here instead of
    /// a machine call. `node_alloc` (ADR-624) takes the same path with the Buf
    /// words in rcx/rdx/r8. The answer lands in rax exactly as the called body
    /// left it, including the kind-5/zero answers and the slice trap.
    fn emit_token_reader_call(&mut self, name: &str, arguments: usize) -> bool {
        if name == "node_alloc" {
            if arguments != 1 {
                return false;
            }
            let trap = self.fresh("nalloccall.trap");
            let done = self.fresh("nalloccall.done");
            self.assembler.cmp_imm("rdx", 8);
            self.assembler.jcc("b", &trap);
            self.assembler.mov_load("rax", "rcx");
            self.assembler.lea_imm("r9", "rax", 1);
            self.assembler.mov_store_reg("rcx", "r9");
            self.assembler.jmp(&done);
            self.assembler.label(&trap);
            self.emit_arena_trap();
            self.assembler.label(&done);
            return true;
        }
        let reader = match name {
            "token_kind" => 1,
            "token_a" => 2,
            "token_b" => 3,
            _ => return false,
        };
        if arguments != 2 {
            return false;
        }
        let bad = self.fresh("tokcall.bad");
        let done = self.fresh("tokcall.done");
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.test("rax");
        self.assembler.jcc("s", &bad);
        self.assembler.lea_index("r9", "rax", 2, 8);
        self.assembler.cmp_reg_reg("r9", "rdx");
        self.assembler.jcc("g", &bad);
        if reader == 3 {
            self.assembler.add_imm("rax", 1);
            self.assembler.jmp(&done);
        } else {
            self.assembler.shift_imm(4, "rax", 2);
            let trap = self.fresh("tokcall.trap");
            let ok = self.fresh("tokcall.ok");
            self.assembler.cmp_imm("r9", 8);
            self.assembler.jcc("l", &trap);
            self.assembler.mov_load_indexed("rax", "rcx", "rax", 0, 0);
            self.assembler.jmp(&ok);
            self.assembler.label(&trap);
            self.emit_arena_trap();
            self.assembler.label(&ok);
            if reader == 1 {
                let side = self.fresh("tkcall.side");
                let ret_five = self.fresh("tkcall.five");
                self.assembler.test_imm("rax", 7);
                self.assembler.jcc("e", &side);
                self.assembler.arith_imm(4, "rax", 7);
                self.assembler.jmp(&done);
                self.assembler.label(&side);
                self.assembler.shift_imm(4, "rax", 32);
                self.assembler.shift_imm(5, "rax", 35);
                self.assembler.test("rax");
                self.assembler.jcc("e", &ret_five);
                self.assembler.mov_reg_reg("r9", "rdx");
                self.assembler.binary(0x29, "r9", "rax");
                self.assembler.test("r9");
                self.assembler.jcc("s", &ret_five);
                self.assembler.mov_reg_reg("rax", "r9");
                self.assembler.add_imm("rax", 8);
                self.assembler.cmp_reg_reg("rax", "rdx");
                self.assembler.jcc("g", &ret_five);
                self.assembler.mov_load_indexed("rax", "rcx", "r9", 0, 0);
                self.assembler.shift_imm(5, "rax", 60);
                self.assembler.jmp(&done);
                self.assembler.label(&ret_five);
                self.assembler.mov_imm32("rax", 5);
            } else {
                let side = self.fresh("tacall.side");
                let packed = self.fresh("tacall.packed");
                let ret_zero = self.fresh("tacall.zero");
                self.assembler.test_imm("rax", 7);
                self.assembler.jcc("e", &side);
                self.assembler.mov_reg_reg("r9", "rax");
                self.assembler.arith_imm(4, "r9", 7);
                self.assembler.shift_imm(4, "rax", 32);
                self.assembler.shift_imm(5, "rax", 35);
                self.assembler.cmp_imm("r9", 2);
                self.assembler.jcc("e", &packed);
                self.assembler.cmp_imm("r9", 6);
                self.assembler.jcc("ge", &packed);
                self.assembler.jmp(&done);
                self.assembler.label(&packed);
                self.assembler.mov_reg_reg("r9", "rax");
                self.assembler.shift_imm(5, "r9", 9);
                self.assembler.shift_imm(4, "r9", 32);
                self.assembler.shift_imm(4, "rax", 55);
                self.assembler.shift_imm(5, "rax", 55);
                self.assembler.binary(0x01, "rax", "r9");
                self.assembler.jmp(&done);
                self.assembler.label(&side);
                self.assembler.shift_imm(4, "rax", 32);
                self.assembler.shift_imm(5, "rax", 35);
                self.assembler.test("rax");
                self.assembler.jcc("e", &ret_zero);
                self.assembler.mov_reg_reg("r9", "rdx");
                self.assembler.binary(0x29, "r9", "rax");
                self.assembler.test("r9");
                self.assembler.jcc("s", &ret_zero);
                self.assembler.mov_reg_reg("rax", "r9");
                self.assembler.add_imm("rax", 8);
                self.assembler.cmp_reg_reg("rax", "rdx");
                self.assembler.jcc("g", &ret_zero);
                self.assembler.mov_load_indexed("rax", "rcx", "r9", 0, 0);
                self.assembler.shift_imm(4, "rax", 4);
                self.assembler.shift_imm(5, "rax", 4);
                self.assembler.jmp(&done);
                self.assembler.label(&ret_zero);
                self.assembler.xor_zero("rax");
            }
        }
        self.assembler.label(&bad);
        if reader == 1 {
            self.assembler.mov_imm32("rax", 5);
        } else {
            self.assembler.xor_zero("rax");
        }
        self.assembler.label(&done);
        true
    }

    /// Save the two scratch registers a rep-prefixed compare borrows. `rdi` can
    /// be a live home, so the general-body convension is to push both and pop
    /// them before the epilogue (the str_eq and str_cmp lowerings do the same).
    fn push_compare_scratch(&mut self) {
        self.assembler.push("rdi");
        self.assembler.push("rsi");
        self.depth += 16;
    }

    fn pop_compare_scratch(&mut self) {
        self.assembler.pop("rsi");
        self.assembler.pop("rdi");
        self.depth -= 16;
    }

    /// The library comparison (ADR-623): the general body walks both slices with
    /// checked loads even though its bound is their minimum; here the byte
    /// compare is one `repz cmpsb` and the prefix tie is settled by the lengths.
    /// Same answers: -1, 0 or 1, unsigned byte order.
    fn emit_str_compare(&mut self, parameters: &[crate::syntax::Parameter],
                        homes: &[(i64, &str)]) {
        let left = parameters[0].slot;
        let right = parameters[1].slot;
        let less = self.fresh("strcmp.less");
        let greater = self.fresh("strcmp.greater");
        let prefix = self.fresh("strcmp.prefix");
        let keep = self.fresh("strcmp.keep");
        let done = self.fresh("strcmp.done");
        self.push_compare_scratch();
        self.load_slot(left, "rsi", homes);
        self.load_slot(left + 1, "r8", homes);
        self.load_slot(right, "rdi", homes);
        self.load_slot(right + 1, "r9", homes);
        self.assembler.mov_reg_reg("rcx", "r8");
        self.assembler.cmp_reg_reg("r9", "rcx");
        self.assembler.jcc("ae", &keep);
        self.assembler.mov_reg_reg("rcx", "r9");
        self.assembler.label(&keep);
        self.assembler.test("rcx");
        self.assembler.jcc("z", &prefix);
        self.assembler.repz_cmpsb();
        self.assembler.jcc("e", &prefix);
        self.assembler.jcc("b", &less);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&less);
        self.assembler.mov_imm64("rax", -1);
        self.assembler.jmp(&done);
        self.assembler.label(&greater);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&prefix);
        self.assembler.cmp_reg_reg("r8", "r9");
        self.assembler.jcc("l", &less);
        self.assembler.jcc("g", &greater);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
        self.pop_compare_scratch();
    }

    /// `slice_equal` is the same walk reduced to equality: the lengths must
    /// match, then one `repz cmpsb` answers 1 or 0.
    fn emit_slice_equal(&mut self, parameters: &[crate::syntax::Parameter],
                        homes: &[(i64, &str)]) {
        let left = parameters[0].slot;
        let right = parameters[1].slot;
        let noteq = self.fresh("sliceeq.noteq");
        let done = self.fresh("sliceeq.done");
        self.push_compare_scratch();
        self.load_slot(left, "rsi", homes);
        self.load_slot(left + 1, "r8", homes);
        self.load_slot(right, "rdi", homes);
        self.load_slot(right + 1, "r9", homes);
        self.assembler.cmp_reg_reg("r8", "r9");
        self.assembler.jcc("ne", &noteq);
        self.assembler.xor_zero("rax");
        self.assembler.mov_reg_reg("rcx", "r8");
        self.assembler.repz_cmpsb();
        self.assembler.setcc("z");
        self.assembler.jmp(&done);
        self.assembler.label(&noteq);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
        self.pop_compare_scratch();
    }

    /// `word_is` in one body (ADR-623): the token guard and one record load
    /// (kind 2 and the packed source offset plus length), then the wanted
    /// word's length against the token's and one `repz cmpsb`. The two library
    /// calls the source makes (token_a after token_kind, then slice_equal) read
    /// the same bytes twice, so the one load answers both.
    fn emit_word_is(&mut self, parameters: &[crate::syntax::Parameter],
                    homes: &[(i64, &str)]) {
        let text = parameters[0].slot;
        let tokens = parameters[1].slot;
        let index = parameters[2].slot;
        let want = parameters[3].slot;
        let bad = self.fresh("word.bad");
        let trap = self.fresh("word.trap");
        let side = self.fresh("word.side");
        let inline = self.fresh("word.inline");
        let have = self.fresh("word.have");
        let done = self.fresh("word.done");
        self.load_slot(index, "rax", homes);
        self.assembler.test("rax");
        self.assembler.jcc("s", &bad);
        self.assembler.lea_index("r9", "rax", 2, 8);
        self.load_slot(tokens + 1, "rdx", homes);
        self.assembler.cmp_reg_reg("r9", "rdx");
        self.assembler.jcc("g", &bad);
        self.assembler.shift_imm(4, "rax", 2);
        self.assembler.cmp_imm("r9", 8);
        self.assembler.jcc("l", &trap);
        self.load_slot(tokens, "r10", homes);
        self.assembler.mov_load_indexed("rax", "r10", "rax", 0, 0);
        self.assembler.test_imm("rax", 7);
        self.assembler.jcc("e", &side);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.arith_imm(4, "rcx", 7);
        self.assembler.cmp_imm("rcx", 2);
        self.assembler.jcc("ne", &bad);
        self.assembler.shift_imm(4, "rax", 32);
        self.assembler.shift_imm(5, "rax", 35);
        self.assembler.mov_reg_reg("r11", "rax");
        self.assembler.jmp(&inline);
        self.assembler.label(&side);
        self.assembler.shift_imm(4, "rax", 32);
        self.assembler.shift_imm(5, "rax", 35);
        self.assembler.test("rax");
        self.assembler.jcc("e", &bad);
        self.assembler.mov_reg_reg("r11", "rax");
        self.assembler.mov_reg_reg("rax", "rdx");
        self.assembler.binary(0x29, "rax", "r11");
        self.assembler.test("rax");
        self.assembler.jcc("s", &bad);
        self.assembler.lea_imm("rcx", "rax", 8);
        self.assembler.cmp_reg_reg("rcx", "rdx");
        self.assembler.jcc("g", &bad);
        self.assembler.mov_load_indexed("rax", "r10", "rax", 0, 0);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.shift_imm(5, "rcx", 60);
        self.assembler.cmp_imm("rcx", 2);
        self.assembler.jcc("ne", &bad);
        self.assembler.shift_imm(4, "rax", 4);
        self.assembler.shift_imm(5, "rax", 4);
        self.assembler.mov_reg_reg("r9", "rax");
        self.assembler.shift_imm(5, "r9", 32);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.shift_imm(4, "rcx", 32);
        self.assembler.shift_imm(5, "rcx", 32);
        self.assembler.jmp(&have);
        self.assembler.label(&inline);
        self.assembler.mov_reg_reg("r9", "r11");
        self.assembler.shift_imm(5, "r9", 9);
        self.assembler.mov_reg_reg("rcx", "r11");
        self.assembler.shift_imm(4, "rcx", 55);
        self.assembler.shift_imm(5, "rcx", 55);
        self.assembler.label(&have);
        self.load_slot(want + 1, "r8", homes);
        self.assembler.cmp_reg_reg("rcx", "r8");
        self.assembler.jcc("ne", &bad);
        self.push_compare_scratch();
        self.load_slot(text, "rsi", homes);
        self.assembler.lea_scale("rsi", "rsi", "r9", 0, 0);
        self.load_slot(want, "rdi", homes);
        self.assembler.xor_zero("rax");
        self.assembler.repz_cmpsb();
        self.assembler.setcc("z");
        self.pop_compare_scratch();
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&bad);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    /// `buf_set_i64_le` in one store (ADR-624): the library's eight byte stores
    /// and their per-byte index rules collapse to one unaligned 8-byte store
    /// behind the same trap, and the Buf comes back unchanged in the return
    /// registers.
    fn emit_buf_set_i64_le(&mut self, parameters: &[crate::syntax::Parameter],
                           homes: &[(i64, &str)]) {
        let b = parameters[0].slot;
        let at = parameters[1].slot;
        let value = parameters[2].slot;
        let trap = self.fresh("bset.trap");
        let done = self.fresh("bset.done");
        self.load_slot(at, "rax", homes);
        self.load_slot(b + 1, "rdx", homes);
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.sub_imm("rdx", 8);
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("a", &trap);
        self.load_slot(b, "rcx", homes);
        self.load_slot(value, "r9", homes);
        self.assembler.mov_store_indexed("rcx", "rax", 0, 0, "r9");
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
        self.load_slot(b, "rax", homes);
        self.load_slot(b + 1, "rdx", homes);
        self.load_slot(b + 2, "r8", homes);
    }

    /// `buf_put_i32_le` in one fast path (ADR-636): the four `buf_push`
    /// expansions collapse into a single 32-bit store when `len + 4 <= cap`;
    /// the slow path keeps the four sequential byte pushes, including the
    /// library's 8-then-double growth and copy, so capacities match exactly.
    fn emit_buf_put_i32_le(&mut self, parameters: &[crate::syntax::Parameter],
                           homes: &[(i64, &str)]) {
        let b = parameters[0].slot;
        let value = parameters[1].slot;
        let slow = self.fresh("bp32.slow");
        let loop_label = self.fresh("bp32.loop");
        let have = self.fresh("bp32.have");
        let grew = self.fresh("bp32.grew");
        let append = self.fresh("bp32.append");
        let done = self.fresh("bp32.done");
        // data rcx, len rdx, cap r8, value r9, outer byte count r11, scratch
        // rax/rsi/r10 (rdi saved around the copy only).
        self.load_slot(b, "rcx", homes);
        self.load_slot(b + 1, "rdx", homes);
        self.load_slot(b + 2, "r8", homes);
        self.load_slot(value, "r9", homes);
        self.assembler.lea_imm("rax", "rdx", 4);
        self.assembler.cmp_reg_reg("rax", "r8");
        self.assembler.jcc("a", &slow);
        self.assembler.lea_scale("rax", "rcx", "rdx", 0, 0);
        self.assembler.mov_store32("rax", 0, "r9");
        self.assembler.add_imm("rdx", 4);
        self.assembler.jmp(&done);
        self.assembler.label(&slow);
        self.assembler.mov_imm32("r11", 4);
        self.assembler.label(&loop_label);
        self.assembler.cmp_reg_reg("rdx", "r8");
        self.assembler.jcc("b", &append);
        self.assembler.push("rcx");
        self.assembler.push("rdx");
        self.assembler.mov_imm32("rcx", 8);
        self.assembler.test("r8");
        self.assembler.jcc("e", &grew);
        self.assembler.lea_scale("rcx", "r8", "r8", 0, 0);
        self.assembler.label(&grew);
        self.emit_arena_bump();
        self.assembler.mov_reg_reg("r8", "rcx");
        self.assembler.pop("rdx");
        self.assembler.pop("rsi");
        self.assembler.push("rdi");
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.mov_reg_reg("rcx", "rdx");
        self.assembler.rep_movsb();
        self.assembler.pop("rdi");
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.label(&append);
        self.assembler.lea_scale("r10", "rcx", "rdx", 0, 0);
        self.assembler.mov_store8("r10", 0, "r9");
        self.assembler.shift_imm(5, "r9", 8);
        self.assembler.add_imm("rdx", 1);
        self.assembler.sub_imm("r11", 1);
        self.assembler.test("r11");
        self.assembler.jcc("ne", &loop_label);
        self.assembler.label(&done);
        self.assembler.mov_reg_reg("rax", "rcx");
    }

    /// `emit_load_slot` / `emit_store_slot` (ADR-637): append a three-byte
    /// modrm prefix and the four-byte negative slot displacement as one 7-byte
    /// write when it fits, else grow through the runtime `buf_ensure` helper.
    fn emit_slot_op_append(&mut self, parameters: &[crate::syntax::Parameter],
                           homes: &[(i64, &str)], opcode: [i64; 3]) {
        let b = parameters[0].slot;
        let slot = parameters[1].slot;
        let slow = self.fresh("sop.slow");
        let done = self.fresh("sop.done");
        self.load_slot(b, "rax", homes);
        self.load_slot(b + 1, "rdx", homes);
        self.load_slot(b + 2, "r8", homes);
        self.load_slot(slot, "r9", homes);
        self.assembler.lea_imm("rcx", "rdx", 7);
        self.assembler.cmp_reg_reg("rcx", "r8");
        self.assembler.jcc("a", &slow);
        self.emit_slot_op_write(opcode);
        self.assembler.jmp(&done);
        self.assembler.label(&slow);
        self.assembler.mov_reg_reg("rcx", "rax");
        self.assembler.lea_imm("r9", "rdx", 7);
        self.call_site(crate::runtime::BUF_ENSURE_LABEL);
        self.load_slot(slot, "r9", homes);
        self.emit_slot_op_write(opcode);
        self.assembler.label(&done);
    }

    fn emit_slot_op_write(&mut self, opcode: [i64; 3]) {
        let ptr = "rsi";
        let temp = "rcx";
        self.assembler.lea_scale(ptr, "rax", "rdx", 0, 0);
        for (index, byte) in opcode.iter().enumerate() {
            self.assembler.mov_imm32(temp, *byte);
            self.assembler.mov_store8(ptr, index as i64, temp);
        }
        self.assembler.mov_reg_reg(temp, "r9");
        self.assembler.imul_imm(temp, temp, -8);
        self.assembler.mov_store32(ptr, 3, temp);
        self.assembler.add_imm("rdx", 7);
    }

    /// `node_alloc`: the counter at nodes[0..8] is one load and one store behind
    /// the slice guard, and the old count is the answer.
    fn emit_node_alloc(&mut self, parameters: &[crate::syntax::Parameter],
                       homes: &[(i64, &str)]) {
        let nodes = parameters[0].slot;
        let trap = self.fresh("nalloc.trap");
        let done = self.fresh("nalloc.done");
        self.load_slot(nodes, "rcx", homes);
        self.load_slot(nodes + 1, "rdx", homes);
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.mov_load("rax", "rcx");
        self.assembler.lea_imm("r9", "rax", 1);
        self.assembler.mov_store_reg("rcx", "r9");
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
    }

    /// `node_set`: two checked 8-byte stores at 8 + id * 16 (ADR-628): the value
    /// word and a meta word packing kind (8 bits), first (28-bit signed) and next
    /// (28-bit signed); each store keeps the library's own index check and the id
    /// returns.
    fn emit_node_set(&mut self, parameters: &[crate::syntax::Parameter],
                     homes: &[(i64, &str)]) {
        let b = parameters[0].slot;
        let id = parameters[1].slot;
        let kind = parameters[2].slot;
        let value = parameters[3].slot;
        let first = parameters[4].slot;
        let next = parameters[5].slot;
        let trap = self.fresh("nset.trap");
        let done = self.fresh("nset.done");
        self.load_slot(b, "rsi", homes);
        self.load_slot(b + 1, "rdx", homes);
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.sub_imm("rdx", 8);
        self.load_slot(id, "r9", homes);
        self.assembler.shift_imm(4, "r9", 4);
        self.assembler.add_imm("r9", 8);
        self.assembler.mov_reg_reg("rax", "r9");
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("a", &trap);
        self.load_slot(value, "rcx", homes);
        self.assembler.mov_store_indexed("rsi", "rax", 0, 0, "rcx");
        self.assembler.lea_imm("rax", "r9", 8);
        self.assembler.cmp_reg_reg("rax", "rdx");
        self.assembler.jcc("a", &trap);
        self.load_slot(kind, "rcx", homes);
        self.assembler.arith_imm(4, "rcx", 255);
        self.load_slot(first, "r9", homes);
        self.assembler.shift_imm(4, "r9", 36);
        self.assembler.shift_imm(5, "r9", 28);
        self.assembler.binary(0x09, "rcx", "r9");
        self.load_slot(next, "r9", homes);
        self.assembler.shift_imm(4, "r9", 36);
        self.assembler.binary(0x09, "rcx", "r9");
        self.assembler.mov_store_indexed("rsi", "rax", 0, 0, "rcx");
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&done);
        self.load_slot(id, "rax", homes);
    }

    /// `node_field`: the counter guard (a negative id answers zero without
    /// touching the buffer, as the source's short-circuit does), then the packed
    /// 16-byte record: value at 8 + id * 16, meta at 8 + id * 16 + 8.
    fn emit_node_field(&mut self, parameters: &[crate::syntax::Parameter],
                       homes: &[(i64, &str)]) {
        let b = parameters[0].slot;
        let id = parameters[1].slot;
        let which = parameters[2].slot;
        let bad = self.fresh("nfield.bad");
        let trap = self.fresh("nfield.trap");
        let kind = self.fresh("nfield.kind");
        let value = self.fresh("nfield.value");
        let first = self.fresh("nfield.first");
        let next = self.fresh("nfield.next");
        let done = self.fresh("nfield.done");
        self.load_slot(id, "rax", homes);
        self.assembler.test("rax");
        self.assembler.jcc("s", &bad);
        self.load_slot(b, "rcx", homes);
        self.load_slot(b + 1, "rdx", homes);
        self.assembler.cmp_imm("rdx", 8);
        self.assembler.jcc("b", &trap);
        self.assembler.mov_load("r8", "rcx");
        self.assembler.cmp_reg_reg("rax", "r8");
        self.assembler.jcc("ge", &bad);
        self.assembler.shift_imm(4, "rax", 4);
        self.assembler.add_imm("rax", 8);
        self.assembler.mov_reg_reg("r8", "rax");
        self.assembler.add_imm("r8", 8);
        self.assembler.sub_imm("rdx", 8);
        self.assembler.cmp_reg_reg("r8", "rdx");
        self.assembler.jcc("a", &trap);
        self.assembler.mov_load_indexed("r8", "rcx", "rax", 0, 8);
        self.load_slot(which, "r9", homes);
        self.assembler.cmp_imm("r9", 0);
        self.assembler.jcc("e", &kind);
        self.assembler.cmp_imm("r9", 1);
        self.assembler.jcc("e", &value);
        self.assembler.cmp_imm("r9", 2);
        self.assembler.jcc("e", &first);
        self.assembler.cmp_imm("r9", 3);
        self.assembler.jcc("e", &next);
        self.assembler.xor_zero("rax");
        self.assembler.jmp(&done);
        self.assembler.label(&kind);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.arith_imm(4, "rax", 255);
        self.assembler.jmp(&done);
        self.assembler.label(&value);
        self.assembler.mov_load_indexed("rax", "rcx", "rax", 0, 0);
        self.assembler.jmp(&done);
        self.assembler.label(&first);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.shift_imm(4, "rax", 28);
        self.assembler.shift_imm(7, "rax", 36);
        self.assembler.jmp(&done);
        self.assembler.label(&next);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.shift_imm(7, "rax", 36);
        self.assembler.jmp(&done);
        self.assembler.label(&trap);
        self.emit_arena_trap();
        self.assembler.label(&bad);
        self.assembler.xor_zero("rax");
        self.assembler.label(&done);
    }

    /// `name_hash` (djb2 times 33) in a tight loop (ADR-624): one zero-extending
    /// load and one wrapping multiply per byte, no per-byte length or bounds work
    /// (the index can never leave the slice), same arithmetic.
    fn emit_name_hash(&mut self, parameters: &[crate::syntax::Parameter],
                      homes: &[(i64, &str)]) {
        let text = parameters[0].slot;
        let again = self.fresh("hash.loop");
        let done = self.fresh("hash.done");
        self.load_slot(text, "rsi", homes);
        self.load_slot(text + 1, "rdx", homes);
        self.assembler.mov_imm64("rax", 5381);
        self.assembler.xor_zero("r8");
        self.assembler.label(&again);
        self.assembler.cmp_reg_reg("r8", "rdx");
        self.assembler.jcc("ge", &done);
        self.assembler.movzx_load8_sib("rcx", "rsi", "r8");
        self.assembler.imul_imm("rax", "rax", 33);
        self.assembler.binary(0x01, "rax", "rcx");
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&again);
        self.assembler.label(&done);
    }

    /// `word_at_pack` in four instructions (ADR-625): offset and length out of
    /// the 64-bit pack, the library's `offset + length > len` fallback, then the
    /// data pointer plus the offset. The slice returns in rax/rdx.
    fn emit_word_at_pack(&mut self, parameters: &[crate::syntax::Parameter],
                         homes: &[(i64, &str)]) {
        let text = parameters[0].slot;
        let packed = parameters[1].slot;
        let empty = self.fresh("watp.empty");
        let done = self.fresh("watp.done");
        self.load_slot(text, "rax", homes);
        self.load_slot(text + 1, "r10", homes);
        self.load_slot(packed, "rcx", homes);
        self.assembler.mov_reg_reg("rdx", "rcx");
        self.assembler.shift_imm(5, "rdx", 32);
        self.assembler.mov_reg_reg("r9", "rcx");
        self.assembler.shift_imm(4, "r9", 32);
        self.assembler.shift_imm(5, "r9", 32);
        self.assembler.lea_imm("r11", "rdx", 0);
        self.assembler.binary(0x01, "r11", "r9");
        self.assembler.cmp_reg_reg("r11", "r10");
        self.assembler.jcc("a", &empty);
        self.assembler.binary(0x01, "rax", "rdx");
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.jmp(&done);
        self.assembler.label(&empty);
        self.assembler.xor_zero("rdx");
        self.assembler.label(&done);
    }

    /// `buf_reserve` natively (ADR-627): the library grows its buffer one
    /// zero byte at a time through `buf_push`, which is a per-byte call - 687,216
    /// of them for the library's token buffer, and the single largest cost left
    /// in `tokens_new`. Here the common case (the capacity already covers the
    /// size, which `buf_new(size)` guarantees) is one `rep stosb`, and the grow
    /// case keeps `buf_push`'s own doubling-and-copy loop exactly, including
    /// its arena trap.
    fn emit_buf_reserve(&mut self, parameters: &[crate::syntax::Parameter],
                        homes: &[(i64, &str)]) {
        let b = parameters[0].slot;
        let size = parameters[1].slot;
        let check = self.fresh("bres.check");
        let grow = self.fresh("bres.grow");
        let alloc = self.fresh("bres.alloc");
        let in_place = self.fresh("bres.inplace");
        let done = self.fresh("bres.done");
        // data r10, len r11, cap r8, size r9; scratch rcx (length or address),
        // rax (the zero byte, then the new base).
        self.load_slot(b, "r10", homes);
        self.load_slot(b + 1, "r11", homes);
        self.load_slot(b + 2, "r8", homes);
        self.load_slot(size, "r9", homes);
        self.assembler.cmp_reg_reg("r9", "r11");
        self.assembler.jcc("be", &done);
        self.assembler.cmp_reg_reg("r9", "r8");
        self.assembler.jcc("a", &grow);
        // The capacity covers the size: zero [len, size) with one fill.
        self.assembler.push("rdi");
        self.depth += 8;
        self.assembler.mov_reg_reg("rdi", "r10");
        self.assembler.binary(0x01, "rdi", "r11");
        self.assembler.mov_reg_reg("rcx", "r9");
        self.assembler.binary(0x29, "rcx", "r11");
        self.assembler.xor_zero("rax");
        self.assembler.rep_stosb();
        self.assembler.pop("rdi");
        self.depth -= 8;
        self.assembler.mov_reg_reg("r11", "r9");
        self.assembler.jmp(&done);
        // One buf_push(0) per iteration, doubling the run on growth.
        self.assembler.label(&grow);
        self.assembler.label(&check);
        self.assembler.cmp_reg_reg("r11", "r9");
        self.assembler.jcc("ge", &done);
        self.assembler.cmp_reg_reg("r11", "r8");
        self.assembler.jcc("b", &in_place);
        self.assembler.mov_imm32("rcx", 8);
        self.assembler.test("r8");
        self.assembler.jcc("e", &alloc);
        self.assembler.lea_scale("rcx", "r8", "r8", 0, 0);
        self.assembler.label(&alloc);
        self.assembler.mov_reg_reg("r8", "rcx");
        self.emit_arena_bump();
        self.assembler.push("rdi");
        self.assembler.push("rsi");
        self.depth += 16;
        self.assembler.mov_reg_reg("rsi", "r10");
        self.assembler.mov_reg_reg("rdi", "rax");
        self.assembler.mov_reg_reg("rcx", "r11");
        self.assembler.rep_movsb();
        self.assembler.pop("rsi");
        self.assembler.pop("rdi");
        self.depth -= 16;
        self.assembler.mov_reg_reg("r10", "rax");
        self.assembler.label(&in_place);
        self.assembler.lea_scale("rcx", "r10", "r11", 0, 0);
        self.assembler.xor_zero("rax");
        self.assembler.mov_store8("rcx", 0, "rax");
        self.assembler.add_imm("r11", 1);
        self.assembler.jmp(&check);
        self.assembler.label(&done);
        self.assembler.mov_reg_reg("rax", "r10");
        self.assembler.mov_reg_reg("rdx", "r11");
    }

    /// `tokenize` in one native pass (ADR-629): the same scanner as the native
    /// `token_at` and `token_count`, but each token's record is written in place
    /// as it is found, so the general-body loop, its seven-arm match, the
    /// per-token `token_at` call and the `token_record` call all disappear. The
    /// records are the library's exact 8-byte packing - kind in the top four
    /// bits, the low sixty payload (a word/bytes/float pack is offset << 32 |
    /// length, bytes' length excluded its quotes) - then eight kind-5 padding
    /// records, and the answer is the record count including them, exactly the
    /// library's return. rdi (the count) and rsi (the token data) are pushed
    /// because either can be a live home; no calls are made, so rsp alignment
    /// never matters.
    fn emit_tokenize(&mut self, parameters: &[crate::syntax::Parameter],
                     homes: &[(i64, &str)]) {
        let text = parameters[0].slot;
        let tokens = parameters[1].slot;
        let scan = self.fresh("tz.scan");
        let space = self.fresh("tz.space");
        let blank = self.fresh("tz.blank");
        let after_space = self.fresh("tz.afterspace");
        let no_comment = self.fresh("tz.nocomment");
        let newline = self.fresh("tz.nl");
        let end_token = self.fresh("tz.end");
        let not_digit = self.fresh("tz.notdigit");
        let num_loop = self.fresh("tz.numloop");
        let num_done = self.fresh("tz.numdone");
        let f_dot = self.fresh("tz.fdot");
        let f_digits = self.fresh("tz.fdigits");
        let f_after = self.fresh("tz.fafter");
        let f_exp = self.fresh("tz.fexp");
        let f_sign = self.fresh("tz.fsign");
        let f_digits_final = self.fresh("tz.fdigitsfinal");
        let e_check = self.fresh("tz.echeck");
        let e_form = self.fresh("tz.eform");
        let e_sign = self.fresh("tz.esign");
        let e_maybe = self.fresh("tz.emaybe");
        let e_yes = self.fresh("tz.eyes");
        let not_quote = self.fresh("tz.notquote");
        let str_loop = self.fresh("tz.strloop");
        let str_esc = self.fresh("tz.stresc");
        let str_close = self.fresh("tz.strclose");
        let str_stop = self.fresh("tz.strstop");
        let not_bquote = self.fresh("tz.notbquote");
        let b_loop = self.fresh("tz.bloop");
        let b_esc = self.fresh("tz.besc");
        let b_close = self.fresh("tz.bclose");
        let b_stop = self.fresh("tz.bstop");
        let word_upper = self.fresh("tz.wordupper");
        let word_start = self.fresh("tz.wordstart");
        let word_advance = self.fresh("tz.wordadvance");
        let word_loop = self.fresh("tz.wordloop");
        let tail_upper = self.fresh("tz.tailupper");
        let tail_digit = self.fresh("tz.taildigit");
        let ops = self.fresh("tz.ops");
        let op_eq = self.fresh("tz.opeq");
        let op_bang = self.fresh("tz.opbang");
        let op_lt = self.fresh("tz.oplt");
        let op_gt = self.fresh("tz.opgt");
        let op_and = self.fresh("tz.opand");
        let op_or = self.fresh("tz.opor");
        let op_dot = self.fresh("tz.opdot");
        let op_dotdot = self.fresh("tz.opdotdot");
        let op_common = self.fresh("tz.opcommon");
        let code2 = self.fresh("tz.code2");
        let code4 = self.fresh("tz.code4");
        let code5 = self.fresh("tz.code5");
        let code8 = self.fresh("tz.code8");
        let code9 = self.fresh("tz.code9");
        let code12 = self.fresh("tz.code12");
        let punct = self.fresh("tz.punct");
        let num_store = self.fresh("tz.numstore");
        let float_store = self.fresh("tz.floatstore");
        let str_emit = self.fresh("tz.stremit");
        let b_emit = self.fresh("tz.bemit");
        let word_store = self.fresh("tz.wordstore");
        let code1 = self.fresh("tz.code1");
        let pad = self.fresh("tz.pad");
        let done = self.fresh("tz.done");
        // data rcx, size r10, pos r8; token data rsi, count rdi, byte r11,
        // address rdx, run scratch r9/rax; the token buffer length sits on the
        // stack for the rare side-entry writes.
        self.load_slot(text, "rcx", homes);
        self.load_slot(text + 1, "r10", homes);
        self.load_slot(tokens, "rsi", homes);
        self.load_slot(tokens + 1, "rax", homes);
        self.assembler.push("rdi");
        self.assembler.push("rax");
        self.assembler.xor_zero("rdi");
        self.assembler.xor_zero("r8");
        self.assembler.label(&scan);
        self.assembler.label(&space);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &after_space);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 32);
        self.assembler.jcc("e", &blank);
        self.assembler.cmp_imm("r11", 9);
        self.assembler.jcc("e", &blank);
        self.assembler.cmp_imm("r11", 10);
        self.assembler.jcc("e", &blank);
        self.assembler.cmp_imm("r11", 13);
        self.assembler.jcc("e", &blank);
        self.assembler.jmp(&after_space);
        self.assembler.label(&blank);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&space);
        self.assembler.label(&after_space);
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &no_comment);
        self.assembler.cmp_imm("r11", 47);
        self.assembler.jcc("ne", &no_comment);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 47);
        self.assembler.jcc("ne", &no_comment);
        self.assembler.label(&newline);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &scan);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 10);
        self.assembler.jcc("e", &scan);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&newline);
        self.assembler.label(&no_comment);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &end_token);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &not_digit);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &not_digit);
        // A number: rax keeps its start, r9 the value.
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.xor_zero("r9");
        self.assembler.label(&num_loop);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &num_done);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &num_done);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &num_done);
        self.assembler.imul_imm("r9", "r9", 10);
        self.assembler.mov_reg_reg("rdx", "r11");
        self.assembler.sub_imm("rdx", 48);
        self.assembler.binary(0x01, "r9", "rdx");
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&num_loop);
        self.assembler.label(&num_done);
        // A float: '.' digit, or an exponent with a digit or a sign and a digit.
        self.assembler.lea_imm("r11", "r8", 1);
        self.assembler.cmp_reg_reg("r11", "r10");
        self.assembler.jcc("ge", &e_check);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 46);
        self.assembler.jcc("ne", &e_check);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &e_check);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &e_check);
        self.assembler.jmp(&f_dot);
        self.assembler.label(&e_check);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 101);
        self.assembler.jcc("e", &e_form);
        self.assembler.cmp_imm("r11", 69);
        self.assembler.jcc("ne", &num_store);
        self.assembler.label(&e_form);
        self.assembler.lea_imm("r11", "r8", 1);
        self.assembler.cmp_reg_reg("r11", "r10");
        self.assembler.jcc("ge", &num_store);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &e_sign);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("be", &e_yes);
        self.assembler.label(&e_sign);
        self.assembler.cmp_imm("r11", 43);
        self.assembler.jcc("e", &e_maybe);
        self.assembler.cmp_imm("r11", 45);
        self.assembler.jcc("ne", &num_store);
        self.assembler.label(&e_maybe);
        self.assembler.lea_imm("r11", "r8", 2);
        self.assembler.cmp_reg_reg("r11", "r10");
        self.assembler.jcc("ge", &num_store);
        self.assembler.mov_load8_zx("r11", "rdx", 2);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &num_store);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &num_store);
        self.assembler.label(&e_yes);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits);
        self.assembler.label(&f_dot);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits);
        self.assembler.label(&f_digits);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &f_after);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &f_after);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &f_after);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits);
        self.assembler.label(&f_after);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &float_store);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 101);
        self.assembler.jcc("e", &f_exp);
        self.assembler.cmp_imm("r11", 69);
        self.assembler.jcc("ne", &float_store);
        self.assembler.label(&f_exp);
        self.assembler.add_imm("r8", 1);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &float_store);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 43);
        self.assembler.jcc("e", &f_sign);
        self.assembler.cmp_imm("r11", 45);
        self.assembler.jcc("ne", &f_digits_final);
        self.assembler.label(&f_sign);
        self.assembler.add_imm("r8", 1);
        self.assembler.label(&f_digits_final);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &float_store);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &float_store);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &float_store);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits_final);
        self.assembler.label(&float_store);
        // A float record: pack = offset << 32 | length, start in rax.
        self.assembler.mov_reg_reg("r11", "rax");
        self.assembler.shift_imm(4, "r11", 32);
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.binary(0x01, "r11", "rdx");
        self.emit_token_write(7, "r11");
        self.assembler.jmp(&scan);
        self.assembler.label(&num_store);
        self.emit_token_write(1, "r9");
        self.assembler.jmp(&scan);
        self.assembler.label(&not_digit);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("ne", &not_quote);
        self.assembler.lea_imm("rax", "r8", 1);
        self.assembler.mov_reg_reg("r9", "rax");
        self.assembler.label(&str_loop);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &str_stop);
        self.assembler.lea_scale("rdx", "rcx", "r9", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 92);
        self.assembler.jcc("e", &str_esc);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("e", &str_close);
        self.assembler.add_imm("r9", 1);
        self.assembler.jmp(&str_loop);
        self.assembler.label(&str_esc);
        self.assembler.add_imm("r9", 2);
        self.assembler.jmp(&str_loop);
        // Bytes record: lit_start in rax, lit_end in r9 (closed) or size - 1.
        self.assembler.label(&str_close);
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.jmp(&str_emit);
        self.assembler.label(&str_stop);
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.sub_imm("rdx", 1);
        self.assembler.label(&str_emit);
        self.assembler.lea_imm("r8", "rdx", 1);
        self.assembler.mov_reg_reg("r11", "rax");
        self.assembler.shift_imm(4, "r11", 32);
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.binary(0x01, "r11", "rdx");
        self.emit_token_write(6, "r11");
        self.assembler.jmp(&scan);
        self.assembler.label(&not_quote);
        self.assembler.cmp_imm("r11", 98);
        self.assembler.jcc("ne", &not_bquote);
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &not_bquote);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("ne", &not_bquote);
        self.assembler.lea_imm("rax", "r8", 2);
        self.assembler.mov_reg_reg("r9", "rax");
        self.assembler.label(&b_loop);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &b_stop);
        self.assembler.lea_scale("rdx", "rcx", "r9", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 92);
        self.assembler.jcc("e", &b_esc);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("e", &b_close);
        self.assembler.add_imm("r9", 1);
        self.assembler.jmp(&b_loop);
        self.assembler.label(&b_esc);
        self.assembler.add_imm("r9", 2);
        self.assembler.jmp(&b_loop);
        self.assembler.label(&b_close);
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.jmp(&b_emit);
        self.assembler.label(&b_stop);
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.sub_imm("rdx", 1);
        self.assembler.label(&b_emit);
        self.assembler.lea_imm("r8", "rdx", 1);
        self.assembler.mov_reg_reg("r11", "rax");
        self.assembler.shift_imm(4, "r11", 32);
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.binary(0x01, "r11", "rdx");
        self.emit_token_write(6, "r11");
        self.assembler.jmp(&scan);
        self.assembler.label(&not_bquote);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 95);
        self.assembler.jcc("e", &word_start);
        self.assembler.cmp_imm("r11", 97);
        self.assembler.jcc("b", &word_upper);
        self.assembler.cmp_imm("r11", 122);
        self.assembler.jcc("be", &word_start);
        self.assembler.label(&word_upper);
        self.assembler.cmp_imm("r11", 65);
        self.assembler.jcc("b", &ops);
        self.assembler.cmp_imm("r11", 90);
        self.assembler.jcc("a", &ops);
        self.assembler.label(&word_start);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.add_imm("r8", 1);
        self.assembler.label(&word_loop);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &word_store);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 95);
        self.assembler.jcc("e", &word_advance);
        self.assembler.cmp_imm("r11", 97);
        self.assembler.jcc("b", &tail_upper);
        self.assembler.cmp_imm("r11", 122);
        self.assembler.jcc("be", &word_advance);
        self.assembler.label(&tail_upper);
        self.assembler.cmp_imm("r11", 65);
        self.assembler.jcc("b", &tail_digit);
        self.assembler.cmp_imm("r11", 90);
        self.assembler.jcc("be", &word_advance);
        self.assembler.label(&tail_digit);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &word_store);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &word_store);
        self.assembler.label(&word_advance);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&word_loop);
        self.assembler.label(&word_store);
        // A word record: pack = start << 32 | length, start in rax.
        self.assembler.mov_reg_reg("r11", "rax");
        self.assembler.shift_imm(4, "r11", 32);
        self.assembler.mov_reg_reg("rdx", "r8");
        self.assembler.binary(0x29, "rdx", "rax");
        self.assembler.binary(0x01, "r11", "rdx");
        self.emit_token_write(2, "r11");
        self.assembler.jmp(&scan);
        self.assembler.label(&ops);
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &punct);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.mov_load8_zx("r9", "rdx", 1);
        self.assembler.cmp_imm("r11", 45);
        self.assembler.jcc("ne", &op_eq);
        self.assembler.cmp_imm("r9", 62);
        self.assembler.jcc("e", &code1);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_eq);
        self.assembler.cmp_imm("r11", 61);
        self.assembler.jcc("ne", &op_bang);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &code2);
        self.assembler.cmp_imm("r9", 62);
        self.assembler.jcc("e", &code12);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_bang);
        self.assembler.cmp_imm("r11", 33);
        self.assembler.jcc("ne", &op_lt);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("ne", &punct);
        self.assembler.mov_imm32("r9", 3);
        self.assembler.jmp(&op_common);
        self.assembler.label(&op_lt);
        self.assembler.cmp_imm("r11", 60);
        self.assembler.jcc("ne", &op_gt);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &code4);
        self.assembler.cmp_imm("r9", 60);
        self.assembler.jcc("e", &code8);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_gt);
        self.assembler.cmp_imm("r11", 62);
        self.assembler.jcc("ne", &op_and);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &code5);
        self.assembler.cmp_imm("r9", 62);
        self.assembler.jcc("e", &code9);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_and);
        self.assembler.cmp_imm("r11", 38);
        self.assembler.jcc("ne", &op_or);
        self.assembler.cmp_imm("r9", 38);
        self.assembler.jcc("ne", &punct);
        self.assembler.mov_imm32("r9", 6);
        self.assembler.jmp(&op_common);
        self.assembler.label(&op_or);
        self.assembler.cmp_imm("r11", 124);
        self.assembler.jcc("ne", &op_dot);
        self.assembler.cmp_imm("r9", 124);
        self.assembler.jcc("ne", &punct);
        self.assembler.mov_imm32("r9", 7);
        self.assembler.jmp(&op_common);
        self.assembler.label(&op_dot);
        self.assembler.cmp_imm("r11", 46);
        self.assembler.jcc("ne", &punct);
        self.assembler.cmp_imm("r9", 46);
        self.assembler.jcc("ne", &punct);
        self.assembler.lea_imm("r9", "r8", 2);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &op_dotdot);
        self.assembler.mov_load8_zx("r9", "rdx", 2);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("ne", &op_dotdot);
        self.assembler.add_imm("r8", 3);
        self.assembler.mov_imm32("r9", 11);
        self.emit_token_write(4, "r9");
        self.assembler.jmp(&scan);
        self.assembler.label(&op_dotdot);
        self.assembler.add_imm("r8", 2);
        self.assembler.mov_imm32("r9", 10);
        self.emit_token_write(4, "r9");
        self.assembler.jmp(&scan);
        self.assembler.label(&code1);
        self.assembler.mov_imm32("r9", 1);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code2);
        self.assembler.mov_imm32("r9", 2);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code4);
        self.assembler.mov_imm32("r9", 4);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code5);
        self.assembler.mov_imm32("r9", 5);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code8);
        self.assembler.mov_imm32("r9", 8);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code9);
        self.assembler.mov_imm32("r9", 9);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code12);
        self.assembler.mov_imm32("r9", 12);
        self.assembler.jmp(&op_common);
        self.assembler.label(&op_common);
        self.assembler.add_imm("r8", 2);
        self.emit_token_write(4, "r9");
        self.assembler.jmp(&scan);
        self.assembler.label(&punct);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.add_imm("r8", 1);
        self.emit_token_write(3, "r11");
        self.assembler.jmp(&scan);
        self.assembler.label(&end_token);
        self.emit_token_write(5, "r10");
        // Eight kind-5 padding records with a zero payload.
        self.assembler.mov_imm32("r8", 8);
        self.assembler.label(&pad);
        self.assembler.test("r8");
        self.assembler.jcc("e", &done);
        self.assembler.xor_zero("r11");
        self.emit_token_write(5, "r11");
        self.assembler.sub_imm("r8", 1);
        self.assembler.jmp(&pad);
        self.assembler.label(&done);
        self.assembler.mov_reg_reg("rax", "rdi");
        self.assembler.pop("rdx");
        self.assembler.pop("rdi");
    }

    /// Write one 4-byte token record at rdi * 4. Inline: the kind in the low
    /// three bits and the 29-bit payload (a word/bytes/float pack carries a
    /// 20-bit source offset and a 9-bit span). A wide number/end size or span
    /// keeps its full 60-bit pack in an 8-byte side entry written downward from
    /// the end of the token buffer, with the entry cursor in the last word; the
    /// record is kind 0 with the end-relative distance times eight. Clobbers
    /// rax, rdx, r9 and r11; never touches r8 (position) or r10 (text size) and
    /// advances rdi (the count).
    fn emit_token_write(&mut self, kind: i64, value: &str) {
        let wide = self.fresh("tw.wide");
        let done = self.fresh("tw.done");
        self.assembler.mov_reg_reg("rax", value);
        if kind == 1 || kind == 5 {
            self.assembler.cmp_imm("rax", 536870912);
            self.assembler.jcc("ge", &wide);
        } else if kind == 2 || kind == 6 || kind == 7 {
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.shift_imm(5, "rdx", 32);
            self.assembler.cmp_imm("rdx", 1048576);
            self.assembler.jcc("ge", &wide);
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.shift_imm(4, "rdx", 32);
            self.assembler.shift_imm(5, "rdx", 32);
            self.assembler.cmp_imm("rdx", 512);
            self.assembler.jcc("ge", &wide);
        }
        if kind == 2 || kind == 6 || kind == 7 {
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.shift_imm(5, "rdx", 32);
            self.assembler.shift_imm(4, "rdx", 12);
            self.assembler.mov_reg_reg("r11", "rax");
            self.assembler.shift_imm(4, "r11", 32);
            self.assembler.shift_imm(5, "r11", 32);
            self.assembler.shift_imm(4, "r11", 3);
            self.assembler.binary(0x09, "rdx", "r11");
            self.assembler.add_imm("rdx", kind);
        } else {
            self.assembler.mov_reg_reg("rdx", "rax");
            self.assembler.shift_imm(4, "rdx", 3);
            self.assembler.add_imm("rdx", kind);
        }
        self.assembler.lea_scale("r11", "rsi", "rdi", 2, 0);
        self.assembler.mov_store32("r11", 0, "rdx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.jmp(&done);
        self.assembler.label(&wide);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(4, "rdx", 4);
        self.assembler.shift_imm(5, "rdx", 4);
        self.assembler.mov_imm64("r11", (kind as i64) << 60);
        self.assembler.binary(0x09, "rdx", "r11");
        self.assembler.mov_load_rsp_disp(0, "r11");
        self.assembler.binary(0x01, "r11", "rsi");
        self.assembler.lea_imm("r11", "r11", -8);
        self.assembler.mov_load("rax", "r11");
        self.assembler.lea_imm("r9", "rax", 1);
        self.assembler.mov_store_reg("r11", "r9");
        self.assembler.shift_imm(4, "r9", 3);
        self.assembler.binary(0x29, "r11", "r9");
        self.assembler.mov_store_reg("r11", "rdx");
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(4, "rdx", 6);
        self.assembler.add_imm("rdx", 128);
        self.assembler.lea_scale("r11", "rsi", "rdi", 2, 0);
        self.assembler.mov_store32("r11", 0, "rdx");
        self.assembler.add_imm("rdi", 1);
        self.assembler.label(&done);
    }

    /// `token_count` as a skip-only scanner (ADR-627): the same decision tree
    /// as the native `token_at`, but it never computes a value, never builds a
    /// Token and never writes a record - it only moves to the next token's
    /// start. `tokens_new` sizes the record buffer with this pass, so every
    /// compile pays it once; the count includes the End token, exactly as the
    /// library's loop counts it.
    fn emit_token_count(&mut self, parameters: &[crate::syntax::Parameter],
                        homes: &[(i64, &str)]) {
        let text = parameters[0].slot;
        let scan = self.fresh("tc.scan");
        let space = self.fresh("tc.space");
        let blank = self.fresh("tc.blank");
        let after_space = self.fresh("tc.afterspace");
        let no_comment = self.fresh("tc.nocomment");
        let newline = self.fresh("tc.nl");
        let end_token = self.fresh("tc.end");
        let not_digit = self.fresh("tc.notdigit");
        let num_loop = self.fresh("tc.numloop");
        let num_done = self.fresh("tc.numdone");
        let f_dot = self.fresh("tc.fdot");
        let f_digits = self.fresh("tc.fdigits");
        let f_after = self.fresh("tc.fafter");
        let f_exp = self.fresh("tc.fexp");
        let f_sign = self.fresh("tc.fsign");
        let f_digits_final = self.fresh("tc.fdigitsfinal");
        let e_check = self.fresh("tc.echeck");
        let e_form = self.fresh("tc.eform");
        let e_sign = self.fresh("tc.esign");
        let e_maybe = self.fresh("tc.emaybe");
        let e_yes = self.fresh("tc.eyes");
        let not_quote = self.fresh("tc.notquote");
        let str_loop = self.fresh("tc.strloop");
        let str_esc = self.fresh("tc.stresc");
        let str_close = self.fresh("tc.strclose");
        let str_done = self.fresh("tc.strdone");
        let not_bquote = self.fresh("tc.notbquote");
        let b_loop = self.fresh("tc.bloop");
        let b_esc = self.fresh("tc.besc");
        let b_close = self.fresh("tc.bclose");
        let b_done = self.fresh("tc.bdone");
        let word_upper = self.fresh("tc.wordupper");
        let word_start = self.fresh("tc.wordstart");
        let word_advance = self.fresh("tc.wordadvance");
        let word_loop = self.fresh("tc.wordloop");
        let tail_upper = self.fresh("tc.tailupper");
        let tail_digit = self.fresh("tc.taildigit");
        let ops = self.fresh("tc.ops");
        let op_eq = self.fresh("tc.opeq");
        let op_bang = self.fresh("tc.opbang");
        let op_lt = self.fresh("tc.oplt");
        let op_gt = self.fresh("tc.opgt");
        let op_and = self.fresh("tc.opand");
        let op_or = self.fresh("tc.opor");
        let op_dot = self.fresh("tc.opdot");
        let op_dotdot = self.fresh("tc.opdotdot");
        let op_two = self.fresh("tc.optwo");
        let punct = self.fresh("tc.punct");
        let token_done = self.fresh("tc.tokendone");
        let number_done = self.fresh("tc.numberdone");
        let float_done = self.fresh("tc.floatdone");
        let wide_inc = self.fresh("tc.wideinc");
        let str_check = self.fresh("tc.strcheck");
        let b_check = self.fresh("tc.bcheck");
        let word_check = self.fresh("tc.wordcheck");
        let word_check_shared = self.fresh("tc.wordcheckshared");
        let end_count = self.fresh("tc.endcount");
        // data rcx, size r10, pos r8, count rax, wide count rsi, token start
        // rdi; scratch rdx (byte address), r11 (byte), r9 (value / cursor).
        // The stack keeps the saved rdi and one scratch cell for the number
        // value, which the float decision would otherwise clobber.
        self.load_slot(text, "rcx", homes);
        self.load_slot(text + 1, "r10", homes);
        self.assembler.push("rdi");
        self.assembler.sub_rsp(8);
        self.assembler.xor_zero("r8");
        self.assembler.xor_zero("rax");
        self.assembler.xor_zero("rsi");
        self.assembler.label(&scan);
        self.assembler.label(&space);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &after_space);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 32);
        self.assembler.jcc("e", &blank);
        self.assembler.cmp_imm("r11", 9);
        self.assembler.jcc("e", &blank);
        self.assembler.cmp_imm("r11", 10);
        self.assembler.jcc("e", &blank);
        self.assembler.cmp_imm("r11", 13);
        self.assembler.jcc("e", &blank);
        self.assembler.jmp(&after_space);
        self.assembler.label(&blank);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&space);
        self.assembler.label(&after_space);
        // A `//` comment: both bytes slash, then run to the newline.
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &no_comment);
        self.assembler.cmp_imm("r11", 47);
        self.assembler.jcc("ne", &no_comment);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 47);
        self.assembler.jcc("ne", &no_comment);
        self.assembler.label(&newline);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &scan);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 10);
        self.assembler.jcc("e", &scan);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&newline);
        self.assembler.label(&no_comment);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &end_token);
        self.assembler.mov_reg_reg("rdi", "r8");
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &not_digit);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &not_digit);
        self.assembler.mov_reg_reg("r9", "r11");
        self.assembler.sub_imm("r9", 48);
        self.assembler.label(&num_loop);
        self.assembler.add_imm("r8", 1);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &num_done);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &num_done);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &num_done);
        self.assembler.imul_imm("r9", "r9", 10);
        self.assembler.mov_reg_reg("rdx", "r11");
        self.assembler.sub_imm("rdx", 48);
        self.assembler.binary(0x01, "r9", "rdx");
        self.assembler.jmp(&num_loop);
        self.assembler.label(&num_done);
        self.assembler.mov_store_rsp_disp(0, "r9");
        // The dot form needs a digit after the dot; the exponent form needs a
        // digit after the mark, or a sign and then a digit.
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &e_check);
        self.assembler.cmp_imm("r11", 46);
        self.assembler.jcc("ne", &e_check);
        self.assembler.mov_load8_zx("r9", "rdx", 1);
        self.assembler.cmp_imm("r9", 48);
        self.assembler.jcc("b", &e_check);
        self.assembler.cmp_imm("r9", 57);
        self.assembler.jcc("a", &e_check);
        self.assembler.label(&f_dot);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits);
        self.assembler.label(&e_check);
        self.assembler.cmp_imm("r11", 101);
        self.assembler.jcc("e", &e_form);
        self.assembler.cmp_imm("r11", 69);
        self.assembler.jcc("ne", &number_done);
        self.assembler.label(&e_form);
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &number_done);
        self.assembler.mov_load8_zx("r9", "rdx", 1);
        self.assembler.cmp_imm("r9", 48);
        self.assembler.jcc("b", &e_sign);
        self.assembler.cmp_imm("r9", 57);
        self.assembler.jcc("be", &e_yes);
        self.assembler.label(&e_sign);
        self.assembler.cmp_imm("r9", 43);
        self.assembler.jcc("e", &e_maybe);
        self.assembler.cmp_imm("r9", 45);
        self.assembler.jcc("ne", &number_done);
        self.assembler.label(&e_maybe);
        self.assembler.lea_imm("r9", "r8", 2);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &number_done);
        self.assembler.mov_load8_zx("r9", "rdx", 2);
        self.assembler.cmp_imm("r9", 48);
        self.assembler.jcc("b", &number_done);
        self.assembler.cmp_imm("r9", 57);
        self.assembler.jcc("a", &number_done);
        self.assembler.label(&e_yes);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits);
        self.assembler.label(&f_digits);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &f_after);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &f_after);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &f_after);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits);
        self.assembler.label(&f_after);
        // One more exponent after the run, as the library checks.
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &float_done);
        self.assembler.cmp_imm("r11", 101);
        self.assembler.jcc("e", &f_exp);
        self.assembler.cmp_imm("r11", 69);
        self.assembler.jcc("ne", &float_done);
        self.assembler.label(&f_exp);
        self.assembler.add_imm("r8", 1);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &float_done);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 43);
        self.assembler.jcc("e", &f_sign);
        self.assembler.cmp_imm("r11", 45);
        self.assembler.jcc("ne", &f_digits_final);
        self.assembler.label(&f_sign);
        self.assembler.add_imm("r8", 1);
        self.assembler.label(&f_digits_final);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &float_done);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &float_done);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &float_done);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits_final);
        self.assembler.label(&not_digit);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("ne", &not_quote);
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.label(&str_loop);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &str_done);
        self.assembler.lea_scale("rdx", "rcx", "r9", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 92);
        self.assembler.jcc("e", &str_esc);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("e", &str_close);
        self.assembler.add_imm("r9", 1);
        self.assembler.jmp(&str_loop);
        self.assembler.label(&str_esc);
        self.assembler.add_imm("r9", 2);
        self.assembler.jmp(&str_loop);
        self.assembler.label(&str_close);
        self.assembler.add_imm("r9", 1);
        self.assembler.label(&str_done);
        // Closed: one past the quote; unclosed: the scan cursor itself.
        self.assembler.mov_reg_reg("r8", "r9");
        self.assembler.jmp(&str_check);
        self.assembler.label(&not_quote);
        self.assembler.cmp_imm("r11", 98);
        self.assembler.jcc("ne", &not_bquote);
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &not_bquote);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("ne", &not_bquote);
        self.assembler.lea_imm("r9", "r8", 2);
        self.assembler.label(&b_loop);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &b_done);
        self.assembler.lea_scale("rdx", "rcx", "r9", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 92);
        self.assembler.jcc("e", &b_esc);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("e", &b_close);
        self.assembler.add_imm("r9", 1);
        self.assembler.jmp(&b_loop);
        self.assembler.label(&b_esc);
        self.assembler.add_imm("r9", 2);
        self.assembler.jmp(&b_loop);
        self.assembler.label(&b_close);
        self.assembler.add_imm("r9", 1);
        self.assembler.label(&b_done);
        self.assembler.mov_reg_reg("r8", "r9");
        self.assembler.jmp(&b_check);
        self.assembler.label(&not_bquote);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 95);
        self.assembler.jcc("e", &word_start);
        self.assembler.cmp_imm("r11", 97);
        self.assembler.jcc("b", &word_upper);
        self.assembler.cmp_imm("r11", 122);
        self.assembler.jcc("be", &word_start);
        self.assembler.label(&word_upper);
        self.assembler.cmp_imm("r11", 65);
        self.assembler.jcc("b", &ops);
        self.assembler.cmp_imm("r11", 90);
        self.assembler.jcc("a", &ops);
        self.assembler.label(&word_start);
        self.assembler.add_imm("r8", 1);
        self.assembler.label(&word_loop);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &word_check);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 95);
        self.assembler.jcc("e", &word_advance);
        self.assembler.cmp_imm("r11", 97);
        self.assembler.jcc("b", &tail_upper);
        self.assembler.cmp_imm("r11", 122);
        self.assembler.jcc("be", &word_advance);
        self.assembler.label(&tail_upper);
        self.assembler.cmp_imm("r11", 65);
        self.assembler.jcc("b", &tail_digit);
        self.assembler.cmp_imm("r11", 90);
        self.assembler.jcc("be", &word_advance);
        self.assembler.label(&tail_digit);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &word_check);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &word_check);
        self.assembler.label(&word_advance);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&word_loop);
        self.assembler.label(&ops);
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &punct);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.mov_load8_zx("r9", "rdx", 1);
        self.assembler.cmp_imm("r11", 45);
        self.assembler.jcc("ne", &op_eq);
        self.assembler.cmp_imm("r9", 62);
        self.assembler.jcc("e", &op_two);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_eq);
        self.assembler.cmp_imm("r11", 61);
        self.assembler.jcc("ne", &op_bang);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &op_two);
        self.assembler.cmp_imm("r9", 62);
        self.assembler.jcc("e", &op_two);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_bang);
        self.assembler.cmp_imm("r11", 33);
        self.assembler.jcc("ne", &op_lt);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &op_two);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_lt);
        self.assembler.cmp_imm("r11", 60);
        self.assembler.jcc("ne", &op_gt);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &op_two);
        self.assembler.cmp_imm("r9", 60);
        self.assembler.jcc("e", &op_two);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_gt);
        self.assembler.cmp_imm("r11", 62);
        self.assembler.jcc("ne", &op_and);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &op_two);
        self.assembler.cmp_imm("r9", 62);
        self.assembler.jcc("e", &op_two);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_and);
        self.assembler.cmp_imm("r11", 38);
        self.assembler.jcc("ne", &op_or);
        self.assembler.cmp_imm("r9", 38);
        self.assembler.jcc("e", &op_two);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_or);
        self.assembler.cmp_imm("r11", 124);
        self.assembler.jcc("ne", &op_dot);
        self.assembler.cmp_imm("r9", 124);
        self.assembler.jcc("e", &op_two);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_dot);
        self.assembler.cmp_imm("r11", 46);
        self.assembler.jcc("ne", &punct);
        self.assembler.cmp_imm("r9", 46);
        self.assembler.jcc("ne", &punct);
        self.assembler.lea_imm("r9", "r8", 2);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &op_dotdot);
        self.assembler.mov_load8_zx("r9", "rdx", 2);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("ne", &op_dotdot);
        self.assembler.add_imm("r8", 3);
        self.assembler.jmp(&token_done);
        self.assembler.label(&op_dotdot);
        self.assembler.add_imm("r8", 2);
        self.assembler.jmp(&token_done);
        self.assembler.label(&op_two);
        self.assembler.add_imm("r8", 2);
        self.assembler.jmp(&token_done);
        self.assembler.label(&punct);
        self.assembler.add_imm("r8", 1);
        self.assembler.label(&token_done);
        self.assembler.add_imm("rax", 1);
        self.assembler.jmp(&scan);
        self.assembler.label(&wide_inc);
        self.assembler.add_imm("rsi", 1);
        self.assembler.jmp(&token_done);
        self.assembler.label(&number_done);
        self.assembler.mov_load_rsp_disp(0, "r9");
        self.assembler.cmp_imm("r9", 536870912);
        self.assembler.jcc("l", &token_done);
        self.assembler.jmp(&wide_inc);
        self.assembler.label(&float_done);
        self.assembler.mov_reg_reg("r9", "r8");
        self.assembler.binary(0x29, "r9", "rdi");
        self.assembler.cmp_imm("rdi", 1048576);
        self.assembler.jcc("ge", &wide_inc);
        self.assembler.cmp_imm("r9", 512);
        self.assembler.jcc("l", &token_done);
        self.assembler.jmp(&wide_inc);
        self.assembler.label(&str_check);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.add_imm("rdx", 1);
        self.assembler.mov_reg_reg("r11", "r8");
        self.assembler.sub_imm("r11", 1);
        self.assembler.binary(0x29, "r11", "rdx");
        self.assembler.shift_imm(4, "rdx", 32);
        self.assembler.binary(0x01, "rdx", "r11");
        self.assembler.jmp(&word_check_shared);
        self.assembler.label(&b_check);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.add_imm("rdx", 2);
        self.assembler.mov_reg_reg("r11", "r8");
        self.assembler.sub_imm("r11", 1);
        self.assembler.binary(0x29, "r11", "rdx");
        self.assembler.shift_imm(4, "rdx", 32);
        self.assembler.binary(0x01, "rdx", "r11");
        self.assembler.jmp(&word_check_shared);
        self.assembler.label(&word_check);
        self.assembler.mov_reg_reg("rdx", "rdi");
        self.assembler.shift_imm(4, "rdx", 32);
        self.assembler.mov_reg_reg("r11", "r8");
        self.assembler.binary(0x29, "r11", "rdi");
        self.assembler.binary(0x01, "rdx", "r11");
        self.assembler.label(&word_check_shared);
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.shift_imm(5, "r9", 32);
        self.assembler.cmp_imm("r9", 1048576);
        self.assembler.jcc("ge", &wide_inc);
        self.assembler.mov_reg_reg("r9", "rdx");
        self.assembler.shift_imm(4, "r9", 32);
        self.assembler.shift_imm(5, "r9", 32);
        self.assembler.cmp_imm("r9", 512);
        self.assembler.jcc("ge", &wide_inc);
        self.assembler.jmp(&token_done);
        self.assembler.label(&end_token);
        self.assembler.cmp_imm("r10", 536870912);
        self.assembler.jcc("l", &end_count);
        self.assembler.add_imm("rsi", 1);
        self.assembler.label(&end_count);
        self.assembler.add_imm("rax", 1);
        self.assembler.shift_imm(4, "rax", 32);
        self.assembler.binary(0x01, "rax", "rsi");
        self.assembler.add_rsp(8);
        self.assembler.pop("rdi");
    }

    /// `token_at` natively (ADR-625): both tokenizing passes call it once per
    /// token, so the whole scanner - whitespace and comment skipping, the
    /// digit/float decision, both literal forms, the word run, the two-byte
    /// operator table and the punctuation fallback - runs without a frame or
    /// slot traffic. It answers in the Token enum's three return words: the tag
    /// in rax, the first payload word in rdx, the second in r8, exactly as the
    /// general body's return would.
    fn emit_token_at(&mut self, parameters: &[crate::syntax::Parameter],
                     homes: &[(i64, &str)]) {
        let text = parameters[0].slot;
        let start = parameters[1].slot;
        let scan = self.fresh("tat.scan");
        let space = self.fresh("tat.space");
        let blank = self.fresh("tat.blank");
        let after_space = self.fresh("tat.afterspace");
        let no_comment = self.fresh("tat.nocomment");
        let newline = self.fresh("tat.nl");
        let end_token = self.fresh("tat.end");
        let not_digit = self.fresh("tat.notdigit");
        let num_loop = self.fresh("tat.numloop");
        let num_done = self.fresh("tat.numdone");
        let num_ret = self.fresh("tat.numret");
        let e_check = self.fresh("tat.echeck");
        let e_form = self.fresh("tat.eform");
        let e_sign = self.fresh("tat.esign");
        let e_maybe = self.fresh("tat.emaybe");
        let f_dot = self.fresh("tat.fdot");
        let f_e = self.fresh("tat.fe");
        let f_digits = self.fresh("tat.fdigits");
        let f_after = self.fresh("tat.fafter");
        let f_exp = self.fresh("tat.fexp");
        let f_sign = self.fresh("tat.fsign");
        let f_digits2 = self.fresh("tat.fdigits2");
        let f_sign2 = self.fresh("tat.fsign2");
        let f_ret = self.fresh("tat.fret");
        let not_quote = self.fresh("tat.notquote");
        let str_loop = self.fresh("tat.strloop");
        let str_esc = self.fresh("tat.stresc");
        let str_close = self.fresh("tat.strclose");
        let not_bquote = self.fresh("tat.notbquote");
        let b_loop = self.fresh("tat.bloop");
        let b_esc = self.fresh("tat.besc");
        let str_stop = self.fresh("tat.strstop");
        let b_stop = self.fresh("tat.bstop");
        let b_close = self.fresh("tat.bclose");
        let word_upper = self.fresh("tat.wordupper");
        let word_start = self.fresh("tat.wordstart");
        let word_loop = self.fresh("tat.wordloop");
        let tail_upper = self.fresh("tat.tailupper");
        let tail_digit = self.fresh("tat.taildigit");
        let word_ret = self.fresh("tat.wordret");
        let ops = self.fresh("tat.ops");
        let op_eq = self.fresh("tat.opeq");
        let op_bang = self.fresh("tat.opbang");
        let op_lt = self.fresh("tat.oplt");
        let op_gt = self.fresh("tat.opgt");
        let op_and = self.fresh("tat.opand");
        let op_or = self.fresh("tat.opor");
        let op_dot = self.fresh("tat.opdot");
        let op_dotdot = self.fresh("tat.opdotdot");
        let op_common = self.fresh("tat.opcommon");
        let code2 = self.fresh("tat.code2");
        let code4 = self.fresh("tat.code4");
        let code5 = self.fresh("tat.code5");
        let code8 = self.fresh("tat.code8");
        let code9 = self.fresh("tat.code9");
        let code12 = self.fresh("tat.code12");
        let punct = self.fresh("tat.punct");
        let ret = self.fresh("tat.ret");
        // data rcx, size r10, pos r8; scratch rdx (the byte address), r11 (the
        // byte), r9 (value or scan cursor), rax (start of a run).
        self.load_slot(text, "rcx", homes);
        self.load_slot(text + 1, "r10", homes);
        self.load_slot(start, "r8", homes);
        self.assembler.label(&scan);
        self.assembler.label(&space);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &after_space);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 32);
        self.assembler.jcc("e", &blank);
        self.assembler.cmp_imm("r11", 9);
        self.assembler.jcc("e", &blank);
        self.assembler.cmp_imm("r11", 10);
        self.assembler.jcc("e", &blank);
        self.assembler.cmp_imm("r11", 13);
        self.assembler.jcc("e", &blank);
        self.assembler.jmp(&after_space);
        self.assembler.label(&blank);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&space);
        self.assembler.label(&after_space);
        // A `//` comment: pos + 1 < size and both bytes slash (r11 and rdx are
        // current only when the space loop settled on a non-space byte).
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &no_comment);
        self.assembler.cmp_imm("r11", 47);
        self.assembler.jcc("ne", &no_comment);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 47);
        self.assembler.jcc("ne", &no_comment);
        self.assembler.label(&newline);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &scan);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 10);
        self.assembler.jcc("e", &scan);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&newline);
        self.assembler.label(&no_comment);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &end_token);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &not_digit);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &not_digit);
        // A number: rax keeps its start, r9 the value (`value * 10` wraps).
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.xor_zero("r9");
        self.assembler.label(&num_loop);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &num_done);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &num_done);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &num_done);
        self.assembler.imul_imm("r9", "r9", 10);
        self.assembler.mov_reg_reg("rdx", "r11");
        self.assembler.sub_imm("rdx", 48);
        self.assembler.binary(0x01, "r9", "rdx");
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&num_loop);
        self.assembler.label(&num_done);
        // A float: '.' digit, or an exponent with a digit or a sign and a digit.
        self.assembler.lea_imm("r11", "r8", 1);
        self.assembler.cmp_reg_reg("r11", "r10");
        self.assembler.jcc("ge", &e_check);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 46);
        self.assembler.jcc("ne", &e_check);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &e_check);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &e_check);
        self.assembler.jmp(&f_dot);
        self.assembler.label(&e_check);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &num_ret);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 101);
        self.assembler.jcc("e", &e_form);
        self.assembler.cmp_imm("r11", 69);
        self.assembler.jcc("ne", &num_ret);
        self.assembler.label(&e_form);
        self.assembler.lea_imm("r11", "r8", 1);
        self.assembler.cmp_reg_reg("r11", "r10");
        self.assembler.jcc("ge", &num_ret);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &e_sign);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("be", &f_e);
        self.assembler.label(&e_sign);
        self.assembler.cmp_imm("r11", 43);
        self.assembler.jcc("e", &e_maybe);
        self.assembler.cmp_imm("r11", 45);
        self.assembler.jcc("ne", &num_ret);
        self.assembler.label(&e_maybe);
        self.assembler.lea_imm("r11", "r8", 2);
        self.assembler.cmp_reg_reg("r11", "r10");
        self.assembler.jcc("ge", &num_ret);
        self.assembler.mov_load8_zx("r11", "rdx", 2);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &num_ret);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &num_ret);
        self.assembler.label(&f_dot);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits);
        self.assembler.label(&f_e);
        self.assembler.add_imm("r8", 1);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &f_digits);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 43);
        self.assembler.jcc("e", &f_sign);
        self.assembler.cmp_imm("r11", 45);
        self.assembler.jcc("ne", &f_digits);
        self.assembler.label(&f_sign);
        self.assembler.add_imm("r8", 1);
        self.assembler.label(&f_digits);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &f_after);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &f_after);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &f_after);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits);
        self.assembler.label(&f_after);
        // The library checks one more exponent after the first digit run.
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &f_ret);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 101);
        self.assembler.jcc("e", &f_exp);
        self.assembler.cmp_imm("r11", 69);
        self.assembler.jcc("ne", &f_ret);
        self.assembler.label(&f_exp);
        self.assembler.add_imm("r8", 1);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &f_digits2);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 43);
        self.assembler.jcc("e", &f_sign2);
        self.assembler.cmp_imm("r11", 45);
        self.assembler.jcc("ne", &f_digits2);
        self.assembler.label(&f_sign2);
        self.assembler.add_imm("r8", 1);
        self.assembler.label(&f_digits2);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &f_ret);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &f_ret);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &f_ret);
        self.assembler.add_imm("r8", 1);
        self.assembler.jmp(&f_digits2);
        self.assembler.label(&f_ret);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.shift_imm(4, "rdx", 32);
        self.assembler.mov_reg_reg("r9", "r8");
        self.assembler.binary(0x29, "r9", "rax");
        self.assembler.binary(0x01, "rdx", "r9");
        self.assembler.mov_imm32("rax", 6);
        self.assembler.jmp(&ret);
        self.assembler.label(&num_ret);
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.xor_zero("rax");
        self.assembler.jmp(&ret);
        self.assembler.label(&not_digit);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("ne", &not_quote);
        // A string: scan from pos + 1, a backslash skips its escapee.
        self.assembler.lea_imm("rax", "r8", 1);
        self.assembler.mov_reg_reg("r9", "rax");
        self.assembler.label(&str_loop);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &str_stop);
        self.assembler.lea_scale("rdx", "rcx", "r9", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 92);
        self.assembler.jcc("e", &str_esc);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("e", &str_close);
        self.assembler.add_imm("r9", 1);
        self.assembler.jmp(&str_loop);
        self.assembler.label(&str_esc);
        self.assembler.add_imm("r9", 2);
        self.assembler.jmp(&str_loop);
        self.assembler.label(&str_close);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.mov_reg_reg("r8", "r9");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&ret);
        self.assembler.label(&str_stop);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.mov_reg_reg("r8", "r9");
        self.assembler.sub_imm("r8", 1);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&ret);
        self.assembler.label(&not_quote);
        self.assembler.cmp_imm("r11", 98);
        self.assembler.jcc("ne", &not_bquote);
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &not_bquote);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 1);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("ne", &not_bquote);
        self.assembler.lea_imm("rax", "r8", 2);
        self.assembler.mov_reg_reg("r9", "rax");
        self.assembler.label(&b_loop);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &b_stop);
        self.assembler.lea_scale("rdx", "rcx", "r9", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 92);
        self.assembler.jcc("e", &b_esc);
        self.assembler.cmp_imm("r11", 34);
        self.assembler.jcc("e", &b_close);
        self.assembler.add_imm("r9", 1);
        self.assembler.jmp(&b_loop);
        self.assembler.label(&b_esc);
        self.assembler.add_imm("r9", 2);
        self.assembler.jmp(&b_loop);
        // Closed: lit_end is the quote's index; unclosed: the last byte.
        self.assembler.label(&b_close);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.mov_reg_reg("r8", "r9");
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&ret);
        self.assembler.label(&b_stop);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.mov_reg_reg("r8", "r9");
        self.assembler.sub_imm("r8", 1);
        self.assembler.mov_imm32("rax", 1);
        self.assembler.jmp(&ret);
        self.assembler.label(&not_bquote);
        // A word: a letter or underscore, then letters, digits and underscores.
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 95);
        self.assembler.jcc("e", &word_start);
        self.assembler.cmp_imm("r11", 97);
        self.assembler.jcc("b", &word_upper);
        self.assembler.cmp_imm("r11", 122);
        self.assembler.jcc("be", &word_start);
        self.assembler.label(&word_upper);
        self.assembler.cmp_imm("r11", 65);
        self.assembler.jcc("b", &ops);
        self.assembler.cmp_imm("r11", 90);
        self.assembler.jcc("a", &ops);
        self.assembler.label(&word_start);
        self.assembler.mov_reg_reg("rax", "r8");
        self.assembler.label(&word_loop);
        self.assembler.add_imm("r8", 1);
        self.assembler.cmp_reg_reg("r8", "r10");
        self.assembler.jcc("ge", &word_ret);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.cmp_imm("r11", 95);
        self.assembler.jcc("e", &word_loop);
        self.assembler.cmp_imm("r11", 97);
        self.assembler.jcc("b", &tail_upper);
        self.assembler.cmp_imm("r11", 122);
        self.assembler.jcc("be", &word_loop);
        self.assembler.label(&tail_upper);
        self.assembler.cmp_imm("r11", 65);
        self.assembler.jcc("b", &tail_digit);
        self.assembler.cmp_imm("r11", 90);
        self.assembler.jcc("be", &word_loop);
        self.assembler.label(&tail_digit);
        self.assembler.cmp_imm("r11", 48);
        self.assembler.jcc("b", &word_ret);
        self.assembler.cmp_imm("r11", 57);
        self.assembler.jcc("a", &word_ret);
        self.assembler.jmp(&word_loop);
        self.assembler.label(&word_ret);
        self.assembler.mov_reg_reg("rdx", "rax");
        self.assembler.binary(0x29, "r8", "rax");
        self.assembler.mov_imm32("rax", 2);
        self.assembler.jmp(&ret);
        self.assembler.label(&ops);
        self.assembler.lea_imm("r9", "r8", 1);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &punct);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.mov_load8_zx("r9", "rdx", 1);
        self.assembler.cmp_imm("r11", 45);
        self.assembler.jcc("ne", &op_eq);
        self.assembler.cmp_imm("r9", 62);
        self.assembler.jcc("ne", &punct);
        self.assembler.mov_imm32("r9", 1);
        self.assembler.jmp(&op_common);
        self.assembler.label(&op_eq);
        self.assembler.cmp_imm("r11", 61);
        self.assembler.jcc("ne", &op_bang);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &code2);
        self.assembler.cmp_imm("r9", 62);
        self.assembler.jcc("e", &code12);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_bang);
        self.assembler.cmp_imm("r11", 33);
        self.assembler.jcc("ne", &op_lt);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("ne", &punct);
        self.assembler.mov_imm32("r9", 3);
        self.assembler.jmp(&op_common);
        self.assembler.label(&op_lt);
        self.assembler.cmp_imm("r11", 60);
        self.assembler.jcc("ne", &op_gt);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &code4);
        self.assembler.cmp_imm("r9", 60);
        self.assembler.jcc("e", &code8);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_gt);
        self.assembler.cmp_imm("r11", 62);
        self.assembler.jcc("ne", &op_and);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("e", &code5);
        self.assembler.cmp_imm("r9", 62);
        self.assembler.jcc("e", &code9);
        self.assembler.jmp(&punct);
        self.assembler.label(&op_and);
        self.assembler.cmp_imm("r11", 38);
        self.assembler.jcc("ne", &op_or);
        self.assembler.cmp_imm("r9", 38);
        self.assembler.jcc("ne", &punct);
        self.assembler.mov_imm32("r9", 6);
        self.assembler.jmp(&op_common);
        self.assembler.label(&op_or);
        self.assembler.cmp_imm("r11", 124);
        self.assembler.jcc("ne", &op_dot);
        self.assembler.cmp_imm("r9", 124);
        self.assembler.jcc("ne", &punct);
        self.assembler.mov_imm32("r9", 7);
        self.assembler.jmp(&op_common);
        self.assembler.label(&op_dot);
        self.assembler.cmp_imm("r11", 46);
        self.assembler.jcc("ne", &punct);
        self.assembler.cmp_imm("r9", 46);
        self.assembler.jcc("ne", &punct);
        self.assembler.lea_imm("r9", "r8", 2);
        self.assembler.cmp_reg_reg("r9", "r10");
        self.assembler.jcc("ge", &op_dotdot);
        self.assembler.mov_load8_zx("r9", "rdx", 2);
        self.assembler.cmp_imm("r9", 61);
        self.assembler.jcc("ne", &op_dotdot);
        self.assembler.add_imm("r8", 3);
        self.assembler.mov_imm32("rdx", 11);
        self.assembler.mov_imm32("rax", 4);
        self.assembler.jmp(&ret);
        self.assembler.label(&op_dotdot);
        self.assembler.add_imm("r8", 2);
        self.assembler.mov_imm32("rdx", 10);
        self.assembler.mov_imm32("rax", 4);
        self.assembler.jmp(&ret);
        self.assembler.label(&code2);
        self.assembler.mov_imm32("r9", 2);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code4);
        self.assembler.mov_imm32("r9", 4);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code5);
        self.assembler.mov_imm32("r9", 5);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code8);
        self.assembler.mov_imm32("r9", 8);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code9);
        self.assembler.mov_imm32("r9", 9);
        self.assembler.jmp(&op_common);
        self.assembler.label(&code12);
        self.assembler.mov_imm32("r9", 12);
        self.assembler.jmp(&op_common);
        self.assembler.label(&op_common);
        self.assembler.mov_reg_reg("rdx", "r9");
        self.assembler.add_imm("r8", 2);
        self.assembler.mov_imm32("rax", 4);
        self.assembler.jmp(&ret);
        self.assembler.label(&end_token);
        self.assembler.mov_imm32("rax", 5);
        self.assembler.mov_reg_reg("rdx", "r10");
        self.assembler.xor_zero("r8");
        self.assembler.jmp(&ret);
        self.assembler.label(&punct);
        self.assembler.lea_scale("rdx", "rcx", "r8", 0, 0);
        self.assembler.mov_load8_zx("r11", "rdx", 0);
        self.assembler.mov_reg_reg("rdx", "r11");
        self.assembler.add_imm("r8", 1);
        self.assembler.mov_imm32("rax", 3);
        self.assembler.jmp(&ret);
        self.assembler.label(&ret);
    }

    /// One call argument: a local array name lowers to its element-0 address
    /// (the reference an `[N]i64` parameter receives); everything else lowers
    /// to its value, which for a reference parameter already is the pointer.
    fn emit_call_argument(&mut self, argument: &Expr, homes: &[(i64, &str)]) {
        if let Expr::Name { name, slot, .. } =
            crate::optimize::peel_parens(Some(argument)).unwrap()
        {
            // A constant table argument passes its `.rodata` address (ADR-397).
            if self.const_first.allows(name.as_ref())
                && self.const_tables.contains_key(name.as_ref()) {
                let label = self.table_label(name);
                self.assembler.lea_rip("rax", &label);
                return;
            }
            if let Some((base, size)) =
                self.arrays.iter().find(|(b, _)| *b == *slot)
            {
                self.assembler.lea_rbp(
                    "rax", crate::codegen::array_element_base(*base, *size as i64));
                return;
            }
        }
        self.emit_expression(argument, homes);
    }

    /// Emit the entry stub, every function, then the runtime helpers.
    /// Generate only the data needed to size a linked image.
    pub fn generate_size(mut self, program: &'a Program) -> Artifact {
        self.size_only = true;
        self.generate(program)
    }

    pub fn generate(mut self, program: &'a Program) -> Artifact {
        self.assembler.size_only = self.size_only;
        let hint = program.functions.len().max(1);
        self.assembler.reserve(hint * 48, hint * 88, hint * 2300);
        self.functions = &program.functions;
        self.function_index = program.functions.iter().enumerate()
            .map(|(index, function)| (function.name.as_ref(), index))
            .collect();
        self.function_labels = program.functions.iter().map(|function| {
            let mut label = String::with_capacity(function.name.len() + 3);
            label.push_str("fn.");
            label.push_str(function.name.as_ref());
            std::rc::Rc::from(label)
        }).collect();
        for declared in &program.consts {
            if let Some(size) = declared.array_size {
                let width = match declared.type_name.as_str() { "u8" => 1, "u32" => 4, _ => 8 };
                self.const_tables.insert(declared.name.to_string(), (size, width));
                self.const_first.insert(&declared.name);
                let label = self.table_label(&declared.name);
                if let crate::syntax::Expr::ArrayLiteral { elements, .. } = &declared.value {
                    let mut bytes = Vec::with_capacity(elements.len() * width as usize);
                    for element in elements {
                        let value = match element {
                            crate::syntax::Expr::IntLiteral { value, .. } => *value as i64,
                            _ => 0,
                        };
                        match width {
                            1 => bytes.push(value as u8),
                            4 => bytes.extend_from_slice(&(value as u32).to_le_bytes()),
                            _ => bytes.extend_from_slice(&value.to_le_bytes()),
                        }
                    }
                    self.rodata.add(&label, &bytes);
                }
            }
        }
        self.enum_slots = program.enums.iter()
            .map(|declared| {
                let payload = declared.variants.iter().map(|variant| variant.payload.len()).max().unwrap_or(0);
                (declared.name.to_string(), 1 + payload)
            })
            .collect();
        for declared in &program.enums {
            self.enum_first.insert(&declared.name);
        }
        // The library's `Token`: Number, Bytes, Word, Punct, Operator, End,
        // Float, the two-word payloads exactly as the library declares them.
        self.library_token_enum = program.enums.iter().any(|declared| {
            declared.name.as_ref() == "Token"
                && declared.variants.len() == 7
                && declared.variants.iter().map(|variant| variant.name.as_ref()).collect::<Vec<_>>()
                    == ["Number", "Bytes", "Word", "Punct", "Operator", "End", "Float"]
                && declared.variants.iter().map(|variant| variant.payload.len()).collect::<Vec<_>>()
                    == [2usize, 2, 2, 2, 2, 1, 2]
        });
        self.struct_slots = program.structs.iter()
            .map(|declared| (declared.name.to_string(), declared.fields.len()))
            .collect();
        // `Buf` is built in and has no AST declaration (ADR-399).
        self.struct_slots.insert("Buf".to_string(), 3);
        self.struct_slots.insert("Map".to_string(), 4);
        for declared in &program.structs {
            self.struct_first.insert(&declared.name);
        }
        self.struct_first.insert("Buf");
        self.struct_first.insert("Map");
        self.externs = program.externs.iter().map(|declared| (declared.name.to_string(), ())).collect();
        for declared in &program.externs {
            self.extern_first.insert(&declared.name);
        }
        self.extern_dlls = program.externs.iter()
            .map(|declared| (declared.name.to_string(),
                             declared.dll.clone().unwrap_or_else(|| crate::image::IMPORT_DLL.to_string())))
            .collect();
        self.pure_functions = pure_functions(&program.functions);
        self.emit_entry();
        for (index, function) in program.functions.iter().enumerate() {
            let function_name = std::rc::Rc::clone(&self.function_labels[index]);
            self.emit_function(function, function_name);
        }
        let needs_arena = uses_arena(program);
        emit_runtime(&mut self.assembler, &mut self.rodata, &mut self.writable, needs_arena, self.target);
        // linked_size only asks whether the entry is a .text label, so on the
        // check path collecting thousands of label keys into a tree is waste.
        let text_labels = if self.size_only {
            let mut found = FastMap::default();
            if self.assembler.labels.contains_key(ENTRY_LABEL) {
                found.insert(std::rc::Rc::from(ENTRY_LABEL), 0);
            }
            found
        } else {
            self.assembler.labels
        };
        let text_label_order = self.assembler.label_order;
        let writable_size = self.writable.len();
        Artifact {
            text: if self.size_only { Vec::new() } else { self.assembler.code },
            text_size: if self.size_only { Some(self.assembler.code_len) } else { None },
            text_labels,
            text_label_order,
            fixups: self.assembler.fixups,
            rodata: self.rodata,
            entry: ENTRY_LABEL.to_string(),
            imports: {
                let mut imports: Vec<crate::image::Import> = crate::image::IMPORTS
                    .iter().map(|name| crate::image::Import::kernel32(name)).collect();
                for declared in program.externs.iter() {
                    let dll = declared.dll.as_deref().unwrap_or(crate::image::IMPORT_DLL);
                    let import_name = declared.name.rsplit("::").next().unwrap_or("");
                    if !imports.iter().any(|import| import.name == import_name
                        && import.dll.eq_ignore_ascii_case(dll)) {
                        imports.push(crate::image::Import::new(dll, import_name));
                    }
                }
                for (dll, name) in self.builtin_imports {
                    if !imports.iter().any(|import| import.name == name
                        && import.dll.eq_ignore_ascii_case(dll)) {
                        imports.push(crate::image::Import::new(dll, name));
                    }
                }
                imports
            },
            writable: self.writable.data,
            writable_size,
            writable_labels: self.writable.labels,
        }
    }
}

impl<'a> Default for CodeGenerator<'a> {
    fn default() -> Self {
        Self::new()
    }
}
