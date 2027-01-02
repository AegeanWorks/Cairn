//! Optimiser core: constant folding and provably safe algebraic identities.
//!
//! A rewrite happens only when the result is identical to what the machine code would compute,
//! including wrapping arithmetic, arithmetic right shift and the divide-by-zero trap. `print` is
//! an effect, so no rewrite may drop or duplicate a call. The structural passes (algebraic
//! simplification, copy propagation and loop rewrites) are added after this core.

use crate::diagnostics::Span;
use crate::image::{FastMap, SlotSet, SmallMap};
use crate::syntax::{Block, Expr, Program, Stmt, Op};
use std::borrow::Cow;

/// The smallest i64, as an exact integer.
pub const INT64_MIN: i128 = -9_223_372_036_854_775_808;
/// The largest i64, as an exact integer.
pub const INT64_MAX: i128 = 9_223_372_036_854_775_807;
const MASK64: i128 = (1i128 << 64) - 1;

/// Reduce an exact integer to the i64 value the machine would hold.
pub fn wrap(value: i128) -> i128 {
    let masked = value & MASK64;
    if masked > INT64_MAX {
        masked - (1i128 << 64)
    } else {
        masked
    }
}

/// Signed division truncating toward zero, the way `idiv` does.
pub fn truncate_division(left: i128, right: i128) -> i128 {
    let quotient = left.abs() / right.abs();
    if (left < 0) == (right < 0) {
        quotient
    } else {
        -quotient
    }
}

/// The literal value of an expression, or None when it is not a constant.
pub fn constant(expression: Option<&Expr>) -> Option<i128> {
    match expression {
        Some(Expr::IntLiteral { value, .. }) => Some(*value),
        _ => None,
    }
}

/// Peel parenthesised expressions.
pub fn peel_parens(mut expression: Option<&Expr>) -> Option<&Expr> {
    while let Some(Expr::Parens { inner, .. }) = expression {
        expression = Some(inner);
    }
    expression
}

fn comparison(op: &str, left: i128, right: i128) -> Option<i128> {
    match op {
        "==" => Some((left == right) as i128),
        "!=" => Some((left != right) as i128),
        "<" => Some((left < right) as i128),
        "<=" => Some((left <= right) as i128),
        ">" => Some((left > right) as i128),
        ">=" => Some((left >= right) as i128),
        _ => None,
    }
}

/// The folded value of `left op right`, or None when folding would change behaviour.
pub fn fold_constant(op: &str, left: i128, right: i128) -> Option<i128> {
    if let Some(value) = comparison(op, left, right) {
        return Some(value);
    }
    match op {
        "/" | "%" => {
            if right == 0 || (left == INT64_MIN && right == -1) {
                return None;
            }
            let quotient = truncate_division(left, right);
            Some(if op == "/" { quotient } else { left - quotient * right })
        }
        "+" => Some(wrap(left + right)),
        "-" => Some(wrap(left - right)),
        "*" => Some(wrap(left * right)),
        "&" => Some(wrap(left & right)),
        "|" => Some(wrap(left | right)),
        "^" => Some(wrap(left ^ right)),
        "<<" => Some(wrap(left << (right & 63))),
        ">>" => Some(wrap(left >> (right & 63))),
        "&&" => Some((left != 0 && right != 0) as i128),
        "||" => Some((left != 0 || right != 0) as i128),
        _ => None,
    }
}

/// The folded value of a unary operator, or None when it must stay dynamic.
pub fn fold_unary(op: &str, value: i128) -> Option<i128> {
    match op {
        "-" => Some(wrap(-value)),
        "~" => Some(wrap(!value)),
        "!" => Some((value == 0) as i128),
        _ => None,
    }
}

/// Whether evaluating `expression` can run a call, and therefore an effect.
///
/// A name in `inline_builtins` lowers inline and never runs a callee (ADR-115).
pub fn has_call(expression: Option<&Expr>, inline_builtins: &[&str]) -> bool {
    match expression {
        None => false,
        Some(Expr::Call { name, arguments, .. }) if inline_builtins.contains(&&**name) => {
            arguments.iter().any(|argument| has_call(Some(argument), inline_builtins))
        }
        Some(Expr::Call { .. }) => true,
        Some(Expr::Parens { inner, .. }) | Some(Expr::Unary { operand: inner, .. }) => {
            has_call(Some(inner), inline_builtins)
        }
        Some(Expr::Binary {children, ..}) => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            has_call(Some(left), inline_builtins) || has_call(Some(right), inline_builtins)
        }
        Some(Expr::Index { operand, index, .. }) => {
            has_call(Some(operand), inline_builtins) || has_call(Some(index), inline_builtins)
        }
        Some(Expr::ArrayLiteral { elements, .. }) => {
            elements.iter().any(|element| has_call(Some(element), inline_builtins))
        }
        Some(Expr::ArrayFill { value, .. }) => has_call(Some(value), inline_builtins),
        Some(_) => false,
    }
}

/// Whether an element load sits anywhere under one expression tree.
pub fn contains_index(expression: &Expr) -> bool {
    match expression {
            Expr::Index { .. } => true,
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => contains_index(inner),
        Expr::Binary {children, ..} => { let crate::syntax::ExprPair { left: left, right: right } = &**children; contains_index(left) || contains_index(right) },
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            arguments.iter().any(contains_index)
        }
        Expr::ArrayFill { value, .. } => contains_index(value),
        _ => false,
    }
}

/// Whether evaluating `expression` can trap on `/` or `%`.
pub fn may_trap(expression: Option<&Expr>) -> bool {
    match expression {
        None => false,
        Some(Expr::Binary { op, children, .. })
            if { let crate::syntax::ExprPair { left, right } = &**children; op == "/" || op == "%" } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            let left_value = constant(Some(left));
            let right_value = constant(Some(right));
            if let Some(right_value) = right_value {
                if right_value != 0
                    && !(right_value == -1 && (left_value.is_none() || left_value == Some(INT64_MIN)))
                {
                    return may_trap(Some(left)) || may_trap(Some(right));
                }
            }
            true
        }
        Some(Expr::Binary {children, ..}) => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            may_trap(Some(left)) || may_trap(Some(right))
        }
        Some(Expr::Parens { inner, .. }) | Some(Expr::Unary { operand: inner, .. }) => {
            may_trap(Some(inner))
        }
        Some(Expr::Call { arguments, .. }) | Some(Expr::ArrayLiteral { elements: arguments, .. }) => {
            arguments.iter().any(|argument| may_trap(Some(argument)))
        }
        Some(Expr::ArrayFill { value, .. }) => may_trap(Some(value)),
        Some(Expr::Index { operand, index, .. }) => {
            may_trap(Some(operand)) || may_trap(Some(index))
        }
        Some(_) => false,
    }
}

/// Splice a branch selected by folding into its parent, since Cairn has one flat scope.
pub fn flatten(statements: Vec<Stmt>) -> Vec<Stmt> {
    let mut flattened = Vec::new();
    for statement in statements {
        push_flattened(statement, &mut flattened);
    }
    flattened
}

/// Move one statement into `out`, splicing a nested block's statements in place.
fn push_flattened(statement: Stmt, out: &mut Vec<Stmt>) {
    if let Stmt::Block(block) = statement {
        for inner in block.statements {
            push_flattened(inner, out);
        }
    } else {
        out.push(statement);
    }
}

/// Drop statements after one that cannot fall through: `return`, `break`, `continue`.
pub fn reachable(mut statements: Vec<Stmt>) -> Vec<Stmt> {
    let end = statements
        .iter()
        .position(|statement| matches!(statement, Stmt::Return { .. } | Stmt::Break { .. } | Stmt::Continue { .. }))
        .map(|index| index + 1)
        .unwrap_or(statements.len());
    statements.truncate(end);
    statements
}

/// Where each operator has a neutral right operand, and (separately) a neutral left operand.
fn right_neutral(op: &str) -> Option<i128> {
    match op {
        "+" | "-" | "|" | "^" | "<<" | ">>" => Some(0),
        "*" => Some(1),
        _ => None,
    }
}

fn left_neutral(op: &str) -> Option<i128> {
    match op {
        "+" | "|" | "^" => Some(0),
        "*" => Some(1),
        _ => None,
    }
}

/// One folding pass, rewriting expressions and returning replacement nodes.
#[derive(Debug, Default)]
pub struct Optimizer {
    pub folded: usize,
}

impl Optimizer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold every function body in a program.
    pub fn fold_program(&mut self, program: &Program) -> Program {
        let mut result = program.clone();
        self.fold_program_mut(&mut result);
        result
    }

    /// Fold in place, without the clone fold_program keeps to preserve its input.
    /// The fold helpers consume owned nodes so untouched fields are moved, not cloned.
    pub fn fold_program_mut(&mut self, program: &mut Program) {
        for function in &mut program.functions {
            if !block_needs_fold(&function.body) {
                continue;
            }
            function.body = self.block(&function.body);
        }
    }

    fn block(&mut self, block: &Block) -> Block {
        let mut flattened = Vec::with_capacity(block.statements.len());
        for statement in &block.statements {
            push_flattened(self.statement(statement), &mut flattened);
        }
        let total = flattened.len();
        let kept = reachable(flattened);
        self.folded += total - kept.len();
        Block { span: block.span, statements: kept }
    }

    fn statement(&mut self, statement: &Stmt) -> Stmt {
        match statement {
            Stmt::Let { name, mutable, value, slot, array_size, span, type_name } => Stmt::Let {
                span: *span, name: name.clone(), mutable: *mutable,
                value: self.expression(value), slot: *slot, array_size: *array_size,
                type_name: type_name.clone(),
            },
            Stmt::Assign { name, value, slot, index, field, temp_slot, array_size, float, elem_size, aggregate, span } => Stmt::Assign {
                span: *span, name: name.clone(), value: self.expression(value), slot: *slot,
                index: index.as_deref().map(|index| Box::new(self.expression(index))),
                field: field.as_deref().map(|field| Box::new(self.expression(field))),
                temp_slot: *temp_slot, array_size: *array_size, float: *float, elem_size: *elem_size, aggregate: *aggregate,
            },
            Stmt::Return { span, value } => Stmt::Return { span: *span, value: self.expression(value) },
            Stmt::ExprStmt { span, expression } => Stmt::ExprStmt {
                span: *span,
                expression: self.expression(expression),
            },
            Stmt::If { span, condition, then_block, else_block } => {
                let folded_condition = self.expression(condition);
                let then = self.block(then_block);
                let otherwise = else_block.as_ref().map(|block| self.block(block));
                self.choose_branch(*span, folded_condition, then, otherwise)
            }
            Stmt::While { span, condition, body, countdown } => {
                let folded_condition = self.expression(condition);
                if constant(Some(&folded_condition)) == Some(0) {
                    self.folded += 1;
                    return Stmt::Block(Block { span: *span, statements: Vec::new() });
                }
                Stmt::While {
                    span: *span,
                    condition: folded_condition,
                    body: self.block(body),
                    countdown: *countdown,
                }
            }
            Stmt::Block(block) => Stmt::Block(self.block(block)),
            other => other.clone(),
        }
    }

    fn choose_branch(&mut self, span: crate::diagnostics::Span, condition: Expr,
                     then_block: Block, else_block: Option<Block>) -> Stmt {
        match constant(Some(&condition)) {
            None => Stmt::If { span, condition, then_block, else_block: else_block.map(Box::new) },
            Some(value) => {
                self.folded += 1;
                if value != 0 {
                    Stmt::Block(then_block)
                } else {
                    Stmt::Block(else_block.unwrap_or(Block { span, statements: Vec::new() }))
                }
            }
        }
    }

    fn expression(&mut self, expression: &Expr) -> Expr {
        match expression {
            Expr::Parens { span, inner } => {
                let folded = self.expression(inner);
                if let Expr::IntLiteral { .. } = folded {
                    self.folded += 1;
                    folded
                } else {
                    Expr::Parens { span: *span, inner: Box::new(folded) }
                }
            }
            Expr::Unary { span, op, operand } => {
                let folded = self.expression(operand);
                self.fold_unary_node(*span, op, folded)
            }
            Expr::Binary {span, op, children} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
                let folded_left = self.expression(left);
                let folded_right = self.expression(right);
                self.fold_binary_node(*span, op, folded_left, folded_right)
            }
            Expr::Call { span, name, arguments } => {
                let args: Vec<Expr> = arguments.iter().map(|argument| self.expression(argument)).collect();
                let folded = self.fold_string_builtin(*span, name, &args);
                match folded {
                    Some(value) => {
                        self.folded += 1;
                        Expr::IntLiteral { span: *span, value }
                    }
                    None => Expr::Call { span: *span, name: name.clone(), arguments: args },
                }
            }
            Expr::FLit { span, value } => Expr::FLit { span: *span, value: *value },
            Expr::FBinary { span, op, children } => {
                let crate::syntax::ExprPair { left, right } = &**children;
                Expr::FBinary { span: *span, op: op.clone(),
                    children: Box::new(crate::syntax::ExprPair {
                        left: self.expression(left), right: self.expression(right) }) }
            }
            Expr::Cast { span, inner, to_float, from_float, to_str, to_width } => Expr::Cast {
                span: *span, inner: Box::new(self.expression(inner)), to_float: *to_float, from_float: *from_float, to_str: *to_str, to_width: *to_width,
            },
            other => other.clone(),
        }
    }

    fn fold_string_builtin(&self, _span: crate::diagnostics::Span, name: &str,
                           arguments: &[Expr]) -> Option<i128> {
        if name != "str_len" && name != "str_byte" {
            return None;
        }
        let Expr::StrLiteral { text, .. } = arguments.first()? else {
            return None;
        };
        let length = text.chars().count() as i128;
        if name == "str_len" {
            return Some(length);
        }
        if arguments.len() != 2 {
            return None;
        }
        let Expr::IntLiteral { value: position, .. } = &arguments[1] else {
            return None;
        };
        if *position < 0 || *position == length {
            return Some(-1);
        }
        if *position > 0 && *position < length {
            return text.chars().nth(*position as usize).map(|ch| ch as i128);
        }
        if *position == 0 {
            return text.chars().next().map(|ch| ch as i128).or(Some(-1));
        }
        None
    }

    fn fold_unary_node(&mut self, span: crate::diagnostics::Span, op: &str,
                       operand: Expr) -> Expr {
        let value = constant(Some(&operand));
        let folded = value.and_then(|value| fold_unary(op, value));
        match folded {
            Some(value) => {
                self.folded += 1;
                Expr::IntLiteral { span, value }
            }
            None => Expr::Unary { span, op: Op::new(op), operand: Box::new(operand) },
        }
    }

    fn fold_binary_node(&mut self, span: crate::diagnostics::Span, op: &str,
                        left: Expr, right: Expr) -> Expr {
        let left_value = constant(Some(&left));
        let right_value = constant(Some(&right));
        if let (Some(left_value), Some(right_value)) = (left_value, right_value) {
            if let Some(folded) = fold_constant(op, left_value, right_value) {
                self.folded += 1;
                return Expr::IntLiteral { span, value: folded };
            }
            return Expr::Binary {span, op: Op::new(op), children: Box::new(crate::syntax::ExprPair { left: left, right: right })};
        }
        self.identity(span, op, left, right, left_value, right_value)
    }

    fn identity(&mut self, span: crate::diagnostics::Span, op: &str, left: Expr, right: Expr,
                left_value: Option<i128>, right_value: Option<i128>) -> Expr {
        if left_value.is_some() && right_value.is_some() {
            return Expr::Binary {span, op: Op::new(op), children: Box::new(crate::syntax::ExprPair { left: left, right: right })};
        }
        if let Some(value) = right_value {
            if right_neutral(op) == Some(value) {
                self.folded += 1;
                return left;
            }
        }
        if let Some(value) = left_value {
            if left_neutral(op) == Some(value) {
                self.folded += 1;
                return right;
            }
        }
        if (op == "*" || op == "&") && (right_value == Some(0) || left_value == Some(0)) {
            let (dropped, kept) = if right_value == Some(0) {
                (&right, &left)
            } else {
                (&left, &right)
            };
            if !has_call(Some(dropped), &[]) && !has_call(Some(kept), &[])
                && !may_trap(Some(dropped)) && !may_trap(Some(kept))
            {
                self.folded += 1;
                return Expr::IntLiteral { span, value: 0 };
            }
        }
        Expr::Binary {span, op: Op::new(op), children: Box::new(crate::syntax::ExprPair { left: left, right: right })}
    }
}

/// Fold a program with a fresh optimizer.
pub fn fold(program: &Program) -> Program {
    Optimizer::new().fold_program(program)
}

/// True when this expression holds anything the fold's rules could rewrite.
///
/// The scan allocates nothing and is deliberately an over-approximation: an
/// occasional needless rebuild costs time but changes nothing, while a `false`
/// answer must guarantee that folding would reproduce the tree unchanged, which
/// lets `fold_program_mut` skip the rebuild altogether.
fn expression_needs_fold(expression: &Expr) -> bool {
    match expression {
            Expr::Parens { inner, .. } => {
            matches!(peel_parens(Some(inner)).unwrap(), Expr::IntLiteral { .. })
                || expression_needs_fold(inner)
        }
        Expr::Unary { operand, .. } => {
            matches!(peel_parens(Some(operand)).unwrap(), Expr::IntLiteral { .. })
                || expression_needs_fold(operand)
        }
        Expr::Binary {op, children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            let left_value = constant(peel_parens(Some(left)));
            let right_value = constant(peel_parens(Some(right)));
            let neutral = right_value.map_or(false, |value| right_neutral(op) == Some(value))
                || left_value.map_or(false, |value| left_neutral(op) == Some(value));
            let annihilated = (op == "*" || op == "&")
                && (left_value == Some(0) || right_value == Some(0));
            if (left_value.is_some() && right_value.is_some()) || neutral || annihilated {
                return true;
            }
            expression_needs_fold(left) || expression_needs_fold(right)
        }
        Expr::Call { name, arguments, .. } => {
            let literal_string = arguments.first()
                .is_some_and(|first| matches!(first, Expr::StrLiteral { .. }));
            ((name == "str_len" || name == "str_byte") && literal_string)
                || arguments.iter().any(expression_needs_fold)
        }
        _ => false,
    }
}

/// True when a block holds anything the fold could rewrite, including the
/// flattening of a nested block and the statements a `return`, `break` or
/// `continue` makes unreachable.
fn block_needs_fold(block: &Block) -> bool {
    let mut terminated = false;
    for statement in &block.statements {
        if terminated {
            return true;
        }
        match statement {
        Stmt::Match { scrutinee, arms, .. } => {
            if expression_needs_fold(scrutinee) { return true; }
            if arms.iter().any(|arm| block_needs_fold(&arm.body)) { return true; }
        }
            Stmt::Let { value, .. } | Stmt::Return { value, .. }
            | Stmt::ExprStmt { expression: value, .. } => {
                if expression_needs_fold(value) {
                    return true;
                }
            }
            Stmt::Assign { value, index, .. } => {
                if expression_needs_fold(value)
                    || index.as_deref().is_some_and(expression_needs_fold)
                {
                    return true;
                }
            }
            Stmt::If { condition, then_block, else_block, .. } => {
                if constant(peel_parens(Some(condition))).is_some()
                    || expression_needs_fold(condition)
                    || block_needs_fold(then_block)
                    || else_block.as_deref().is_some_and(block_needs_fold)
                {
                    return true;
                }
            }
            Stmt::While { condition, body, .. } => {
                if constant(peel_parens(Some(condition))).is_some()
                    || expression_needs_fold(condition)
                    || block_needs_fold(body)
                {
                    return true;
                }
            }
            Stmt::Block(_) => return true,
            Stmt::Break { .. } | Stmt::Continue { .. } => terminated = true,
            Stmt::For { .. } => {}
        }
    }
    false
}

/// Lower every `for` into a mutable `let` plus a `while`; runs before any folding.
///
/// Innermost loops lower first, so a `continue` in a nested `for` was already bound to the inner
/// increment before the outer rewrite looks at the block.
pub fn lower_for_loops(program: &Program) -> Program {
    let mut result = program.clone();
    lower_for_loops_mut(&mut result);
    result
}

/// Lower `for` loops to `while` in place, without the clone `lower_for_loops` needs.
pub fn lower_for_loops_mut(program: &mut Program) {
    for function in &mut program.functions {
        lower_block(&mut function.body);
    }
}

/// True when a block or anything nested in it holds a `for` loop.
fn contains_for(block: &Block) -> bool {
    block.statements.iter().any(|statement| match statement {
        Stmt::For { .. } => true,
        Stmt::If { then_block, else_block, .. } => {
            contains_for(then_block) || else_block.as_deref().map_or(false, contains_for)
        }
        Stmt::While { body, .. } | Stmt::Block(body) => contains_for(body),
        _ => false,
    })
}

fn lower_block(block: &mut Block) {
    if !contains_for(block) {
        return;
    }
    let mut lowered = Vec::new();
    for statement in std::mem::take(&mut block.statements) {
        match statement {
            Stmt::For { span, name, start, end, inclusive, mut body, slot } => {
                lower_block(&mut body);
                rewrite_continues(&mut body, &name, slot);
                let increment = increment(&name, slot, span);
                body.statements.push(increment);
                lowered.extend(for_to_while(span, &name, slot, *start, *end, inclusive, body));
            }
            Stmt::If { condition, then_block, else_block, span } => {
                let mut then_block = then_block;
                let mut else_block = else_block;
                lower_block(&mut then_block);
                if let Some(otherwise) = else_block.as_mut() {
                    lower_block(otherwise);
                }
                lowered.push(Stmt::If { span, condition, then_block, else_block });
            }
            Stmt::While { span, condition, mut body, countdown } => {
                lower_block(&mut body);
                lowered.push(Stmt::While { span, condition, body, countdown });
            }
            Stmt::Block(mut inner) => {
                lower_block(&mut inner);
                lowered.push(Stmt::Block(inner));
            }
            other => lowered.push(other),
        }
    }
    block.statements = lowered;
}

fn for_to_while(span: crate::diagnostics::Span, name: &str, slot: i64, start: Expr,
                end: Expr, inclusive: bool, body: Block) -> Vec<Stmt> {
    let op = if inclusive { "<=" } else { "<" };
    let condition_span = Span::join(start.span(), end.span());
    let condition = Expr::Binary {span: condition_span,
        op: Op::new(op),
        children: Box::new(crate::syntax::ExprPair { left: Expr::Name { span: start.span(), name: Cow::Owned(name.to_string()), slot }, right: end })};
    let initialiser = Stmt::Let {
        span,
        name: Cow::Owned(name.to_string()),
        mutable: true,
        value: start,
        slot,
        array_size: None,
        type_name: "i64".to_string(),
    };
    vec![initialiser, Stmt::While { span, condition, body, countdown: false }]
}

fn increment(name: &str, slot: i64, span: crate::diagnostics::Span) -> Stmt {
    Stmt::Assign {
        span,
        name: Cow::Owned(name.to_string()),
        value: Expr::Binary {span,
            op: Op::lit("+"),
            children: Box::new(crate::syntax::ExprPair { left: Expr::Name { span, name: Cow::Owned(name.to_string()), slot }, right: Expr::IntLiteral { span, value: 1 } })},
        slot,
        index: None,

        field: None,
        temp_slot: None,
        array_size: None,
        float: false,
        elem_size: 8,
        aggregate: 0,
    }
}

/// Add every slot an expression reads to `acc`.
fn read_slots(expression: &Expr, acc: &mut SlotSet) {
    match expression {
        Expr::Field { operand, .. } => read_slots(operand, acc),
        Expr::StructLiteral { arguments, .. } | Expr::EnumLiteral { arguments, .. } => {
            for argument in arguments { read_slots(argument, acc); }
        }
            Expr::Name { slot, .. } => {
            acc.insert(*slot);
        }
        Expr::Unary { operand, .. } | Expr::Parens { inner: operand, .. } => {
            read_slots(operand, acc);
        }
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            read_slots(left, acc);
            read_slots(right, acc);
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            for argument in arguments {
                read_slots(argument, acc);
            }
        }
        Expr::ArrayFill { value, .. } => read_slots(value, acc),
        Expr::Index { operand, index, .. } => {
            if let Expr::Name { slot, .. } = operand.as_ref() {
                acc.insert(*slot);
            }
            read_slots(index, acc);
        }
        Expr::FBinary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            read_slots(left, acc);
            read_slots(right, acc);
        }
        Expr::Cast { inner, .. } => read_slots(inner, acc),
        Expr::Try { inner, .. } => read_slots(inner, acc),
        // A function value reads the pointer slot and every argument (ADR-737).
        Expr::FnRef { .. } => {}
        Expr::IndirectCall { slot, arguments, .. } => {
            acc.insert(*slot);
            for argument in arguments { read_slots(argument, acc); }
        }
        Expr::IntLiteral { .. } | Expr::StrLiteral { .. } | Expr::FLit { .. } => {}
    }
}

/// Whether a statement or expression reads or writes the variable in `slot`.
fn mentions_slot_expr(expression: &Expr, slot: i64) -> bool {
    match expression {
        Expr::Field { operand, .. } => mentions_slot_expr(operand, slot),
        Expr::StructLiteral { arguments, .. } | Expr::EnumLiteral { arguments, .. } =>
            arguments.iter().any(|argument| mentions_slot_expr(argument, slot)),
            Expr::Name { slot: found, .. } => *found == slot,
        Expr::Unary { operand, .. } | Expr::Parens { inner: operand, .. } => {
            mentions_slot_expr(operand, slot)
        }
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            mentions_slot_expr(left, slot) || mentions_slot_expr(right, slot)
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            arguments.iter().any(|argument| mentions_slot_expr(argument, slot))
        }
        Expr::ArrayFill { value, .. } => mentions_slot_expr(value, slot),
        Expr::Index { operand, index, .. } => {
            mentions_slot_expr(operand, slot) || mentions_slot_expr(index, slot)
        }
        Expr::FBinary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            mentions_slot_expr(left, slot) || mentions_slot_expr(right, slot)
        }
        Expr::Cast { inner, .. } => mentions_slot_expr(inner, slot),
        Expr::Try { inner, .. } => mentions_slot_expr(inner, slot),
        Expr::FnRef { .. } => false,
        Expr::IndirectCall { slot: pointer, arguments, .. } => {
            *pointer == slot || arguments.iter().any(|argument| mentions_slot_expr(argument, slot))
        }
        Expr::IntLiteral { .. } | Expr::StrLiteral { .. } | Expr::FLit { .. } => false,
    }
}

fn mentions_slot_block(block: &Block, slot: i64) -> bool {
    block.statements.iter().any(|statement| mentions_slot_stmt(statement, slot))
}

fn mentions_slot_stmt(statement: &Stmt, slot: i64) -> bool {
    match statement {
        Stmt::Match { scrutinee, arms, .. } => {
            mentions_slot_expr(scrutinee, slot)
                || arms.iter().any(|arm| mentions_slot_block(&arm.body, slot))
        }
        Stmt::Let { value, slot: found, .. } | Stmt::Assign { value, slot: found, .. } => {
            *found == slot || mentions_slot_expr(value, slot)
        }
        Stmt::If { condition, then_block, else_block, .. } => {
            mentions_slot_expr(condition, slot)
                || mentions_slot_block(then_block, slot)
                || else_block.as_ref().map_or(false, |block| mentions_slot_block(block, slot))
        }
        Stmt::While { condition, body, .. } => {
            mentions_slot_expr(condition, slot) || mentions_slot_block(body, slot)
        }
        Stmt::Block(block) => mentions_slot_block(block, slot),
        Stmt::Return { value, .. } | Stmt::ExprStmt { expression: value, .. } => {
            mentions_slot_expr(value, slot)
        }
        Stmt::For { start, end, body, .. } => {
            mentions_slot_expr(start, slot)
                || mentions_slot_expr(end, slot)
                || mentions_slot_block(body, slot)
        }
        Stmt::Break { .. } | Stmt::Continue { .. } => false,
    }
}

fn count_reads_expr(expression: &Expr, slot: i64) -> usize {
    match expression {
        Expr::Field { operand, .. } => count_reads_expr(operand, slot),
        Expr::StructLiteral { arguments, .. } | Expr::EnumLiteral { arguments, .. } =>
            arguments.iter().map(|argument| count_reads_expr(argument, slot)).sum(),
            Expr::Name { slot: found, .. } => usize::from(*found == slot),
        Expr::Unary { operand, .. } | Expr::Parens { inner: operand, .. } => {
            count_reads_expr(operand, slot)
        }
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            count_reads_expr(left, slot) + count_reads_expr(right, slot)
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            arguments.iter().map(|argument| count_reads_expr(argument, slot)).sum()
        }
        Expr::ArrayFill { value, count, .. } => count * count_reads_expr(value, slot),
        Expr::Index { operand, index, .. } => {
            count_reads_expr(operand, slot) + count_reads_expr(index, slot)
        }
        Expr::FBinary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            count_reads_expr(left, slot) + count_reads_expr(right, slot)
        }
        Expr::Cast { inner, .. } => count_reads_expr(inner, slot),
        Expr::Try { inner, .. } => count_reads_expr(inner, slot),
        Expr::FnRef { .. } => 0,
        Expr::IndirectCall { slot: pointer, arguments, .. } => {
            usize::from(*pointer == slot)
                + arguments.iter().map(|argument| count_reads_expr(argument, slot)).sum::<usize>()
        }
        Expr::IntLiteral { .. } | Expr::StrLiteral { .. } | Expr::FLit { .. } => 0,
    }
}

fn count_reads_block(block: &Block, slot: i64) -> usize {
    block.statements.iter().map(|statement| count_reads_stmt(statement, slot)).sum()
}

fn count_reads_stmt(statement: &Stmt, slot: i64) -> usize {
    match statement {
        Stmt::Match { scrutinee, arms, .. } => {
            count_reads_expr(scrutinee, slot)
                + arms.iter().map(|arm| count_reads_block(&arm.body, slot)).sum::<usize>()
        }
        Stmt::Let { value, .. } | Stmt::Return { value, .. }
        | Stmt::ExprStmt { expression: value, .. } => count_reads_expr(value, slot),
        Stmt::Assign { value, index, .. } => {
            count_reads_expr(value, slot)
                + index.as_ref().map_or(0, |index| count_reads_expr(index, slot))
        }
        Stmt::If { condition, then_block, else_block, .. } => {
            count_reads_expr(condition, slot)
                + count_reads_block(then_block, slot)
                + else_block.as_ref().map_or(0, |block| count_reads_block(block, slot))
        }
        Stmt::While { condition, body, .. } => {
            count_reads_expr(condition, slot) + count_reads_block(body, slot)
        }
        Stmt::Block(block) => count_reads_block(block, slot),
        Stmt::For { start, end, body, .. } => {
            count_reads_expr(start, slot)
                + count_reads_expr(end, slot)
                + count_reads_block(body, slot)
        }
        Stmt::Break { .. } | Stmt::Continue { .. } => 0,
    }
}

/// Read counts indexed by slot, saturating at two because the only consumer
/// asks whether a slot was read exactly once. Out-of-range slots keep a map.
struct ReadCounts {
    slots: Vec<u8>,
    other: SmallMap<i64, usize>,
}

impl ReadCounts {
    fn new(slot_limit: usize) -> Self {
        Self { slots: vec![0; slot_limit], other: SmallMap::new() }
    }

    fn bump(&mut self, slot: i64) {
        if slot >= 0 && (slot as usize) < self.slots.len() {
            let entry = &mut self.slots[slot as usize];
            *entry = (*entry + 1).min(2);
        } else if let Some(entry) = self.other.get_mut(&slot) {
            *entry += 1;
        } else {
            self.other.insert(slot, 1);
        }
    }

    /// Both rewrite passes require a slot read exactly once; if none exists the
    /// whole function is provably a no-op and the two walks can be skipped.
    fn has_single_read(&self) -> bool {
        self.slots.iter().any(|&count| count == 1) || self.other.values().any(|&count| count == 1)
    }

    fn get(&self, slot: i64) -> Option<usize> {
        if slot >= 0 && (slot as usize) < self.slots.len() {
            Some(self.slots[slot as usize] as usize)
        } else {
            self.other.get(&slot).copied()
        }
    }
}

/// Tally every name read in a block in one walk, so a pass that asks "is this slot
/// read exactly once" does not rescan the whole function once per statement.
fn add_read_counts_expr(expression: &Expr, counts: &mut ReadCounts) {
    match expression {
        Expr::Field { operand, .. } => add_read_counts_expr(operand, counts),
        Expr::StructLiteral { arguments, .. } | Expr::EnumLiteral { arguments, .. } => {
            for argument in arguments { add_read_counts_expr(argument, counts); }
        }
            Expr::Name { slot, .. } => counts.bump(*slot),
        Expr::Unary { operand, .. } | Expr::Parens { inner: operand, .. } => {
            add_read_counts_expr(operand, counts)
        }
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            add_read_counts_expr(left, counts);
            add_read_counts_expr(right, counts);
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            for argument in arguments {
                add_read_counts_expr(argument, counts);
            }
        }
        Expr::ArrayFill { value, count, .. } => {
            // Read counts saturate at two, and every consumer only tests == 1.
            // A large literal fill has no slot reads, so repeating the walk
            // tens of thousands of times cannot change any answer.
            for _ in 0..(*count).min(2) { add_read_counts_expr(value, counts); }
        }
        Expr::Index { operand, index, .. } => {
            add_read_counts_expr(operand, counts);
            add_read_counts_expr(index, counts);
        }
        Expr::FBinary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            add_read_counts_expr(left, counts);
            add_read_counts_expr(right, counts);
        }
        Expr::Cast { inner, .. } => add_read_counts_expr(inner, counts),
        Expr::Try { inner, .. } => add_read_counts_expr(inner, counts),
        Expr::FnRef { .. } => {}
        Expr::IndirectCall { slot: pointer, arguments, .. } => {
            counts.bump(*pointer);
            for argument in arguments { add_read_counts_expr(argument, counts); }
        }
        Expr::IntLiteral { .. } | Expr::StrLiteral { .. } | Expr::FLit { .. } => {}
    }
}

fn add_read_counts_stmt(statement: &Stmt, counts: &mut ReadCounts) {
    match statement {
        Stmt::Match { scrutinee, arms, .. } => {
            add_read_counts_expr(scrutinee, counts);
            for arm in arms { add_read_counts_block(&arm.body, counts); }
        }
        Stmt::Let { value, .. } | Stmt::Return { value, .. }
        | Stmt::ExprStmt { expression: value, .. } => add_read_counts_expr(value, counts),
        Stmt::Assign { value, index, .. } => {
            add_read_counts_expr(value, counts);
            if let Some(index) = index {
                add_read_counts_expr(index, counts);
            }
        }
        Stmt::If { condition, then_block, else_block, .. } => {
            add_read_counts_expr(condition, counts);
            add_read_counts_block(then_block, counts);
            if let Some(otherwise) = else_block {
                add_read_counts_block(otherwise, counts);
            }
        }
        Stmt::While { condition, body, .. } => {
            add_read_counts_expr(condition, counts);
            add_read_counts_block(body, counts);
        }
        Stmt::Block(block) => add_read_counts_block(block, counts),
        Stmt::For { start, end, body, .. } => {
            add_read_counts_expr(start, counts);
            add_read_counts_expr(end, counts);
            add_read_counts_block(body, counts);
        }
        Stmt::Break { .. } | Stmt::Continue { .. } => {}
    }
}

fn add_read_counts_block(block: &Block, counts: &mut ReadCounts) {
    for statement in &block.statements {
        add_read_counts_stmt(statement, counts);
    }
}

/// How many times each slot is read in the block, exactly as `count_reads_block` totals.
fn read_counts_block(block: &Block, slot_limit: usize) -> ReadCounts {
    let mut counts = ReadCounts::new(slot_limit);
    add_read_counts_block(block, &mut counts);
    counts
}

/// Apply copy propagation: replace `x = t` with t's definition when the copy is t's only read,
/// and forward-substitute a pure definition into its single later use.
pub fn apply_copy_propagation(program: &mut Program) -> usize {
    let mut propagated = 0;
    for _ in 0..64 {
        let counts: Vec<ReadCounts> = program.functions.iter()
            .map(|f| read_counts_block(&f.body, f.slots))
            .collect();
        let mut changed = false;
        for (function, reads) in program.functions.iter_mut().zip(counts.iter()) {
            if !reads.has_single_read() {
                continue;
            }
            if propagate_once(reads, &mut function.body) {
                changed = true;
                propagated += 1;
            } else if substitute_once(reads, &mut function.body) {
                changed = true;
                propagated += 1;
            }
        }
        if !changed {
            break;
        }
    }
    propagated
}

fn propagate_once(reads: &ReadCounts, block: &mut Block) -> bool {
    for index in 0..block.statements.len() {
        // One mutable match drives both the in-place recursion into nested
        // bodies and the copy-shape test. A child mutates only when it reports
        // a change, so a no-op pass leaves the tree byte-identical without
        // cloning a single nested statement.
        let candidate = match &mut block.statements[index] {
            Stmt::If { then_block, else_block, .. } => {
                if propagate_once(reads, then_block)
                    || else_block.as_mut().map_or(false, |body| propagate_once(reads, body))
                {
                    return true;
                }
                continue;
            }
            Stmt::While { body, .. } => {
                if propagate_once(reads, body) { return true; }
                continue;
            }
            Stmt::Block(inner) => {
                if propagate_once(reads, inner) { return true; }
                continue;
            }
            Stmt::Let { value, slot, .. }
                if !has_call(Some(value), &[]) && !may_trap(Some(value))
                    && !matches!(peel_parens(Some(value)).unwrap(),
                        Expr::ArrayLiteral { .. } | Expr::ArrayFill { .. })
                    && !mentions_slot_expr(value, *slot)
                    && reads.get(*slot).unwrap_or(0) == 1 =>
            {
                let mut operands = SlotSet::new();
                read_slots(value, &mut operands);
                Some((value.clone(), *slot, operands))
            }
            _ => None,
        };
        let Some((definition, slot, operands)) = candidate else { continue };
        let mut target = None;
        let mut blocked = false;
        for cursor in index + 1..block.statements.len() {
            let current = &block.statements[cursor];
            let copy = match current {
                Stmt::Assign { value, slot: destination, .. }
                | Stmt::Let { value, slot: destination, .. } => {
                    matches!(value, Expr::Name { slot: found, .. }
                             if *found == slot && *destination != slot)
                }
                _ => false,
            };
            if copy {
                if target.is_some() {
                    blocked = true;
                    break;
                }
                target = Some(cursor);
                continue;
            }
            if mentions_slot_stmt(current, slot) {
                blocked = true;
                break;
            }
            if target.is_none() && operands.any(|operand| {
                mentions_slot_stmt(current, operand)
            }) {
                blocked = true;
                break;
            }
        }
        if blocked {
            continue;
        }
        if let Some(cursor) = target {
            match &mut block.statements[cursor] {
                Stmt::Assign { value, .. } | Stmt::Let { value, .. } => {
                    *value = definition;
                }
                _ => unreachable!(),
            }
            block.statements.remove(index);
            return true;
        }
    }
    false
}

/// Forward-substitute a pure definition into its single later use and drop the 'let'.
///
/// This is the shape a bit-builtin benchmark takes: 'let v = <arithmetic>; total = f(v)'.
/// Keeping the 'let' costs a register round trip because the code generator must park the
/// value in v's home and then copy it back to rax for the builtin. The substitution is only
/// made when the value has no call, no trap, no array read and no self-reference, the slot
/// is read exactly once in the whole function, that read is a plain statement of this same
/// block, and nothing between writes any slot the value reads.
fn substitute_once(reads: &ReadCounts, block: &mut Block) -> bool {
    for index in 0..block.statements.len() {
        let candidate = match &mut block.statements[index] {
            Stmt::If { then_block, else_block, .. } => {
                if substitute_once(reads, then_block)
                    || else_block.as_mut().map_or(false, |body| substitute_once(reads, body))
                {
                    return true;
                }
                continue;
            }
            Stmt::While { body, .. } => {
                if substitute_once(reads, body) { return true; }
                continue;
            }
            Stmt::Block(inner) => {
                if substitute_once(reads, inner) { return true; }
                continue;
            }
            Stmt::Let { value, slot, .. } => {
                let peel = peel_parens(Some(value)).unwrap();
                // An array binding must stay a binding: its value lowered
                // into an expression position would emit nothing, and the
                // call argument that reads it would receive nothing.
                let substitutable = !matches!(peel, Expr::Name { .. } | Expr::IntLiteral { .. }
                    | Expr::ArrayLiteral { .. } | Expr::ArrayFill { .. }
                    | Expr::StructLiteral { .. } | Expr::EnumLiteral { .. })
                    && !has_call(Some(value), &[])
                    && !may_trap(Some(value))
                    && !contains_index(value)
                    && !mentions_slot_expr(value, *slot);
                if substitutable && reads.get(*slot).unwrap_or(0) == 1 {
                    let mut operands = SlotSet::new();
                    read_slots(value, &mut operands);
                    Some((value.clone(), *slot, operands))
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some((definition, slot, operands)) = candidate else { continue };
        let mut use_at = None;
        let mut blocked = false;
        for cursor in index + 1..block.statements.len() {
            let current = &block.statements[cursor];
            let reads = count_reads_stmt(current, slot);
            if reads > 0 {
                let plain = matches!(current, Stmt::Let { .. } | Stmt::Assign { .. }
                    | Stmt::Return { .. } | Stmt::ExprStmt { .. });
                if plain && reads == 1 {
                    use_at = Some(cursor);
                } else {
                    blocked = true;
                }
                break;
            }
            if mentions_slot_stmt(current, slot)
                || operands.any(|operand| {
                    writes_slot(std::slice::from_ref(current), operand)
                })
            {
                blocked = true;
                break;
            }
        }
        if blocked {
            continue;
        }
        let Some(cursor) = use_at else { continue };
        match &mut block.statements[cursor] {
            Stmt::Let { value, .. } | Stmt::Return { value, .. }
            | Stmt::ExprStmt { expression: value, .. } => {
                replace_slot_expr(value, slot, &definition);
            }
            Stmt::Assign { value, index, .. } => {
                replace_slot_expr(value, slot, &definition);
                if let Some(index) = index {
                    replace_slot_expr(index, slot, &definition);
                }
            }
            _ => unreachable!(),
        }
        block.statements.remove(index);
        return true;
    }
    false
}

/// Replace every read of `slot` inside `expression` with `replacement`.
fn replace_slot_expr(expression: &mut Expr, slot: i64, replacement: &Expr) {
    // A function-value binding read as the pointer of an indirect call
    // (ADR-737): a named function turns the indirect call into a direct one;
    // a binding-to-binding copy rewrites the slot reference.
    if let Expr::IndirectCall { slot: pointer, .. } = expression {
        if *pointer == slot {
            match peel_parens(Some(replacement)).unwrap() {
                Expr::FnRef { name, .. } => {
                    let name = name.clone();
                    let at = expression.span();
                    let taken = std::mem::replace(
                        expression, Expr::IntLiteral { span: at, value: 0 });
                    if let Expr::IndirectCall { span, arguments, .. } = taken {
                        *expression = Expr::Call { span, name, arguments };
                    }
                    return;
                }
                Expr::Name { slot: replacement_slot, .. } => {
                    *pointer = *replacement_slot;
                }
                _ => {}
            }
        }
    }
    match expression {
        Expr::Field { operand, .. } => replace_slot_expr(operand, slot, replacement),
        Expr::StructLiteral { arguments, .. } | Expr::EnumLiteral { arguments, .. } => {
            for argument in arguments.iter_mut() { replace_slot_expr(argument, slot, replacement); }
        }
            Expr::Name { slot: found, .. } if *found == slot => *expression = replacement.clone(),
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
            replace_slot_expr(inner, slot, replacement);
        }
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &mut **children;
            replace_slot_expr(left, slot, replacement);
            replace_slot_expr(right, slot, replacement);
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            for argument in arguments {
                replace_slot_expr(argument, slot, replacement);
            }
        }
        Expr::ArrayFill { value, .. } => replace_slot_expr(value, slot, replacement),
        Expr::Index { operand, index, .. } => {
            replace_slot_expr(operand, slot, replacement);
            replace_slot_expr(index, slot, replacement);
        }
        Expr::FBinary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &mut **children;
            replace_slot_expr(left, slot, replacement);
            replace_slot_expr(right, slot, replacement);
        }
        Expr::Cast { inner, .. } => replace_slot_expr(inner, slot, replacement),
        Expr::Try { inner, .. } => replace_slot_expr(inner, slot, replacement),
        Expr::FnRef { .. } => {}
        Expr::IndirectCall { slot: pointer, arguments, .. } => {
            if *pointer == slot {
                if let Expr::Name { slot: replacement_slot, .. } = replacement {
                    *pointer = *replacement_slot;
                }
            }
            for argument in arguments.iter_mut() {
                replace_slot_expr(argument, slot, replacement);
            }
        }
        Expr::IntLiteral { .. } | Expr::StrLiteral { .. } | Expr::Name { .. }
        | Expr::FLit { .. } => {}
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Signature {
    Int(i128),
    Slot(i64),
    Str(String),
    Unary(Op, Box<Signature>),
    Bin(Op, Box<Signature>, Box<Signature>),
    Call(Cow<'static, str>, Vec<Signature>),
    Other(Span),
}

fn signature(expression: &Expr) -> Signature {
    match peel_parens(Some(expression)).unwrap() {
        Expr::IntLiteral { value, .. } => Signature::Int(*value),
        Expr::Name { slot, .. } => Signature::Slot(*slot),
        Expr::StrLiteral { text, .. } => Signature::Str(text.clone()),
        Expr::Unary { op, operand, .. } => {
            Signature::Unary(op.clone(), Box::new(signature(operand)))
        }
        Expr::Binary {op, children, ..} => { let crate::syntax::ExprPair { left: left, right: right } = &**children; Signature::Bin(
            op.clone(),
            Box::new(signature(left)),
            Box::new(signature(right)),
        ) },
        Expr::Call { name, arguments, .. } => {
            Signature::Call(name.clone(), arguments.iter().map(signature).collect())
        }
        other => Signature::Other(other.span()),
    }
}

#[derive(Debug, Clone)]
struct Term<'a> {
    sign: i128,
    constant: Option<i128>,
    expression: Option<&'a Expr>,
    span: Span,
}

fn product_term<'a>(expression: &'a Expr, sign: i128) -> Vec<Term<'a>> {
    let span = expression.span();
    let peeled = peel_parens(Some(expression)).unwrap();
    if let Expr::Unary { op, operand, .. } = peeled {
        if op == "-" {
            return product_term(operand, wrap(-sign));
        }
    }
    if let Expr::IntLiteral { value, .. } = peeled {
        return vec![Term { sign: wrap(sign * value), constant: Some(*value), expression: None, span }];
    }
    if let Expr::Binary {op, children, ..} = peeled {
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if op == "*" {
            let left = peel_parens(Some(left)).unwrap();
            let right = peel_parens(Some(right)).unwrap();
            let literal = match (left, right) {
                (Expr::IntLiteral { value, .. }, other)
                    if !matches!(other, Expr::IntLiteral { .. }) => Some((*value, other)),
                (other, Expr::IntLiteral { value, .. })
                    if !matches!(other, Expr::IntLiteral { .. }) => Some((*value, other)),
                _ => None,
            };
            if let Some((literal, base)) = literal {
                return chain_terms(base, wrap(sign * literal))
                    .into_iter()
                    .map(|term| Term { span, ..term })
                    .collect();
            }
        }
    }
    vec![Term { sign, constant: None, expression: Some(peeled), span }]
}

fn chain_terms<'a>(expression: &'a Expr, sign: i128) -> Vec<Term<'a>> {
    let peeled = peel_parens(Some(expression)).unwrap();
    if let Expr::Binary {op, children, ..} = peeled {
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if op == "+" || op == "-" {
            let right_sign = if op == "+" { sign } else { wrap(-sign) };
            let mut terms = chain_terms(left, sign);
            terms.extend(chain_terms(right, right_sign));
            return terms;
        }
    }
    product_term(peeled, sign)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ChainKey {
    Const,
    Effect(Span),
    Shape(Signature),
}

/// Whether an add-chain of exactly two atomic, unequal operands can contain no
/// like terms, so 'collect_chain' could only build its tables and return None.
/// A pair of distinct names, distinct literals, or a name and a literal can
/// never merge; every other shape takes the full path.
fn distinct_atoms(left: &Expr, right: &Expr) -> bool {
    let left = peel_parens(Some(left)).unwrap();
    let right = peel_parens(Some(right)).unwrap();
    match (left, right) {
        (Expr::Name { slot: a, .. }, Expr::Name { slot: b, .. }) => a != b,
        (Expr::IntLiteral { value: a, .. }, Expr::IntLiteral { value: b, .. }) => a != b,
        (Expr::StrLiteral { text: a, .. }, Expr::StrLiteral { text: b, .. }) => a != b,
        (Expr::Name { .. }, Expr::IntLiteral { .. })
        | (Expr::IntLiteral { .. }, Expr::Name { .. })
        | (Expr::Name { .. }, Expr::StrLiteral { .. })
        | (Expr::StrLiteral { .. }, Expr::Name { .. })
        | (Expr::IntLiteral { .. }, Expr::StrLiteral { .. })
        | (Expr::StrLiteral { .. }, Expr::IntLiteral { .. }) => true,
        _ => false,
    }
}

fn collect_chain(expression: &Expr) -> Option<Expr> {
    match expression {
            Expr::Binary { op, .. } if op == "+" || op == "-" => {}
        _ => return None,
    }
    let mut table: Vec<(ChainKey, i128, Option<&Expr>, Span, usize)> = Vec::new();
    for term in chain_terms(expression, 1) {
        let key = if let Some(value) = term.constant {
            if value == 0 {
                continue;
            }
            ChainKey::Const
        } else if has_call(term.expression, &[]) {
            ChainKey::Effect(term.expression.unwrap().span())
        } else {
            ChainKey::Shape(signature(term.expression.unwrap()))
        };
        let position = match table.iter().position(|entry| entry.0 == key) {
            Some(position) => position,
            None => {
                table.push((key, 0, term.expression, term.span, 0));
                table.len() - 1
            }
        };
        let entry = &mut table[position];
        entry.1 = wrap(entry.1 + term.sign);
        entry.4 += 1;
    }
    if !table.iter().any(|entry| entry.0 != ChainKey::Const && entry.4 >= 2) {
        return None;
    }
    let span = expression.span();
    let mut rebuilt: Option<Expr> = None;
    for (key, sign_total, base, term_span, _) in table {
        let node = if key == ChainKey::Const {
            if sign_total == 0 {
                continue;
            }
            Expr::IntLiteral { span: term_span, value: sign_total }
        } else if sign_total == 0 {
            let base = base.unwrap();
            if has_call(Some(base), &[]) || may_trap(Some(base)) {
                Expr::Binary {span: term_span,
                    op: Op::lit("*"),
                    children: Box::new(crate::syntax::ExprPair { left: Expr::IntLiteral { span: term_span, value: 0 }, right: base.clone() })}
            } else {
                continue;
            }
        } else if sign_total == 1 {
            base.unwrap().clone()
        } else {
            Expr::Binary {span: term_span,
                op: Op::lit("*"),
                children: Box::new(crate::syntax::ExprPair { left: base.unwrap().clone(), right: Expr::IntLiteral { span: term_span, value: sign_total } })}
        };
        rebuilt = Some(match rebuilt {
            None => node,
            Some(previous) => Expr::Binary {span,
                op: Op::lit("+"),
                children: Box::new(crate::syntax::ExprPair { left: previous, right: node })},
        });
    }
    Some(rebuilt.unwrap_or(Expr::IntLiteral { span, value: 0 }))
}

/// Expand constant coefficients over add-chains and collect like terms, in place.
fn algebraic_expression_in_place(expression: &mut Expr) -> bool {
    match expression {
        Expr::Field { operand, .. } => algebraic_expression_in_place(operand),
        Expr::StructLiteral { .. } | Expr::EnumLiteral { .. } => false,
            Expr::IntLiteral { .. } | Expr::Name { .. } | Expr::StrLiteral { .. }
        | Expr::ArrayLiteral { .. } | Expr::ArrayFill { .. } | Expr::Index { .. } => false,
        Expr::FLit { .. } | Expr::FBinary { .. } => false,
        Expr::Cast { inner, to_float, .. } => *to_float && algebraic_expression_in_place(inner),
        Expr::Try { .. } => false,
        Expr::FnRef { .. } => false,
        Expr::IndirectCall { .. } => false,
        Expr::Parens { inner, .. } => algebraic_expression_in_place(inner),
        Expr::Unary { operand, .. } => algebraic_expression_in_place(operand),
        Expr::Call { arguments, .. } => {
            let mut changed = false;
            for argument in arguments {
                changed |= algebraic_expression_in_place(argument);
            }
            changed
        }
        Expr::Binary {op, children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &mut **children;
            let mut changed = algebraic_expression_in_place(left);
            changed |= algebraic_expression_in_place(right);
            if op == "+" || op == "-" {
                if !distinct_atoms(left, right) {
                    if let Some(collected) = collect_chain(expression) {
                        *expression = collected;
                        return true;
                    }
                }
            }
            changed
        }
    }
}

/// Expand constant coefficients over add-chains and collect like terms.
pub fn apply_algebraic_simplification(program: &mut Program) -> usize {
    let mut changed = 0;
    for function in &mut program.functions {
        changed += algebraic_block(&mut function.body);
    }
    changed
}

fn algebraic_block(block: &mut Block) -> usize {
    let mut changed = 0;
    for statement in &mut block.statements {
        match statement {
        Stmt::Match { scrutinee, arms, .. } => {
            if algebraic_expression_in_place(scrutinee) { changed += 1; }
            for arm in arms { changed += algebraic_block(&mut arm.body); }
        }
            Stmt::Let { value, .. } | Stmt::Assign { value, .. } | Stmt::Return { value, .. }
            | Stmt::ExprStmt { expression: value, .. } => {
                if algebraic_expression_in_place(value) {
                    changed += 1;
                }
            }
            Stmt::If { condition, then_block, else_block, .. } => {
                if algebraic_expression_in_place(condition) {
                    changed += 1;
                }
                changed += algebraic_block(then_block);
                if let Some(otherwise) = else_block {
                    changed += algebraic_block(otherwise);
                }
            }
            Stmt::While { condition, body, .. } => {
                if algebraic_expression_in_place(condition) {
                    changed += 1;
                }
                changed += algebraic_block(body);
            }
            Stmt::Block(inner) => changed += algebraic_block(inner),
            Stmt::For { start, end, body, .. } => {
                if algebraic_expression_in_place(start) {
                    changed += 1;
                }
                if algebraic_expression_in_place(end) {
                    changed += 1;
                }
                changed += algebraic_block(body);
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
        }
    }
    changed
}

fn contains_break_or_continue(block: &Block) -> bool {
    block.statements.iter().any(|statement| match statement {
        Stmt::Break { .. } | Stmt::Continue { .. } => true,
        Stmt::If { then_block, else_block, .. } => {
            contains_break_or_continue(then_block)
                || else_block.as_deref().map_or(false, contains_break_or_continue)
        }
        Stmt::While { body, .. } | Stmt::Block(body) => contains_break_or_continue(body),
        _ => false,
    })
}

/// Remove the first `slot = slot + 1` found under a statement list.
fn remove_increment(statements: &mut Vec<Stmt>, slot: i64) -> bool {
    for index in 0..statements.len() {
        let is_increment = match &statements[index] {
            Stmt::Assign { slot: found, value, .. } if *found == slot => {
                let peeled = peel_parens(Some(value)).unwrap();
                matches!(peeled, Expr::Binary { op, children, .. }
                    if { let crate::syntax::ExprPair { left, right } = &**children;
                         op == "+"
                         && matches!(peel_parens(Some(left)).unwrap(), Expr::Name { slot: found, .. } if *found == slot)
                         && matches!(peel_parens(Some(right)).unwrap(), Expr::IntLiteral { value, .. } if *value == 1) })
            }
            _ => false,
        };
        if is_increment {
            statements.remove(index);
            return true;
        }
        let nested = match &mut statements[index] {
            Stmt::If { then_block, else_block, .. } => {
                remove_increment(&mut then_block.statements, slot)
                    || else_block.as_mut().map_or(false, |block| remove_increment(&mut block.statements, slot))
            }
            Stmt::While { body, .. } | Stmt::Block(body) => {
                remove_increment(&mut body.statements, slot)
            }
            _ => false,
        };
        if nested {
            return true;
        }
    }
    false
}

/// Rewrite one `while v < C` as a countdown latch, or refuse.
/// True when any statement after the loop in this block, or in any enclosing block,
/// mentions `slot`. The enclosing slices are passed outermost first.
fn mentions_in_trailing(later: &[Stmt], outer: &[&[Stmt]], slot: i64) -> bool {
    later.iter().any(|statement| mentions_slot_stmt(statement, slot))
        || outer.iter().any(|slice| {
            slice.iter().any(|statement| mentions_slot_stmt(statement, slot))
        })
}

/// Rewrite one `while v < C` as a countdown latch, or refuse.
fn try_countdown_latch(statement: &Stmt, init: &Stmt, count: i128,
                       later: &[Stmt], outer: &[&[Stmt]]) -> Option<(Stmt, Stmt)> {
    let Stmt::While { span, condition, body, countdown } = statement else {
        return None;
    };
    let binary = peel_parens(Some(condition)).unwrap();
    let (left, right) = match binary {
        Expr::Binary { op, children, .. }
            if { let crate::syntax::ExprPair { left, right } = &**children; op == "<" } =>
        {
            let crate::syntax::ExprPair { left, right } = &**children;
            (left, right)
        },
        _ => return None,
    };
    let counter = peel_parens(Some(left)).unwrap();
    let slot = match counter {
        Expr::Name { slot, .. } if *slot >= 0 => *slot,
        _ => return None,
    };
    if body.statements.is_empty() || *countdown || contains_break_or_continue(body)
        || count_reads_block(body, slot) != 1
        || mentions_in_trailing(later, outer, slot)
    {
        return None;
    }
    let mut new_body = body.clone();
    if !remove_increment(&mut new_body.statements, slot) {
        return None;
    }
    let right_span = right.span();
    let new_condition = Expr::Binary {span: condition.span(),
        op: Op::lit(">"),
        children: Box::new(crate::syntax::ExprPair { left: counter.clone(), right: Expr::IntLiteral { span: right_span, value: 0 } })};
    let new_while = Stmt::While {
        span: *span,
        condition: new_condition,
        body: new_body,
        countdown: true,
    };
    let mut new_init = init.clone();
    if let Stmt::Let { value, .. } | Stmt::Assign { value, .. } = &mut new_init {
        let init_span = value.span();
        *value = Expr::IntLiteral { span: init_span, value: count };
    } else {
        return None;
    }
    Some((new_while, new_init))
}

/// Recurse into a nested block with the enclosing statements as its trailing context.
fn countdown_nested(block: &mut Block, later: &[Stmt], outer: &[&[Stmt]],
                    parameters: &SlotSet, changed: &mut usize) {
    let mut nested: Vec<&[Stmt]> = Vec::with_capacity(outer.len() + 1);
    nested.extend_from_slice(outer);
    nested.push(later);
    countdown_block(block, &nested, parameters, changed);
}

/// Convert `while v < C` loops with a dead counter into countdown latches.
///
/// The scan keeps a map of literal writes so `while i < 10` can be recognized, and it
/// needs to know whether the counter is mentioned after the loop. That question is asked
/// only of candidate loops, so the suffix is read in place through `split_at_mut`
/// instead of being cloned for every statement; on a 4,000-statement body that removes
/// the quadratic copy that once dominated compile time.
fn countdown_block(block: &mut Block, outer: &[&[Stmt]], parameters: &SlotSet,
                   changed: &mut usize) {
    let mut literal_writes: SmallMap<i64, (usize, i128)> = SmallMap::new();
    for index in 0..block.statements.len() {
        let (head, tail) = block.statements.split_at_mut(index);
        let (current, later) = tail.split_first_mut().expect("index is in range");
        let later: &[Stmt] = later;
        match current {
            Stmt::Match { arms, .. } => {
                for arm in arms { countdown_block(&mut arm.body, outer, parameters, changed); }
            }
            Stmt::Let { value, slot, .. } | Stmt::Assign { value, slot, .. } => {
                match constant(Some(value)) {
                    None => {
                        literal_writes.remove(slot);
                    }
                    Some(literal) => {
                        literal_writes.insert(*slot, (index, literal));
                    }
                }
            }
            Stmt::If { then_block, else_block, .. } => {
                countdown_nested(then_block, later, outer, parameters, changed);
                if let Some(otherwise) = else_block {
                    countdown_nested(otherwise, later, outer, parameters, changed);
                }
                literal_writes.retain(|&slot, _| {
                    !mentions_slot_block(then_block, slot)
                        && !else_block.as_ref().map_or(false, |block| mentions_slot_block(block, slot))
                });
            }
            Stmt::Block(inner) => {
                countdown_nested(inner, later, outer, parameters, changed);
                literal_writes.retain(|&slot, _| !mentions_slot_block(inner, slot));
            }
            Stmt::While { body, .. } => {
                countdown_nested(body, later, outer, parameters, changed);
                let mut body_slots = Vec::new();
                if let Stmt::While { body, condition, .. } = &*current {
                    body_slots = literal_writes
                        .into_iter()
                        .map(|(slot, _)| *slot)
                        .filter(|slot| mentions_slot_block(body, *slot))
                        .collect();
                    if let Expr::Binary {op, children, ..} = peel_parens(Some(condition)).unwrap() {
                        let crate::syntax::ExprPair { left: left, .. } = &**children;
                        if op == "<" {
                            if let Expr::Name { slot, .. } = peel_parens(Some(left)).unwrap() {
                                if !parameters.contains(slot) {
                                    if let Some((init_index, initial)) = literal_writes.get(slot).copied() {
                                        if let Some(bound) = constant(Some(
                                            match peel_parens(Some(condition)).unwrap() {
                                                Expr::Binary {children, ..} => { let crate::syntax::ExprPair { right: right, .. } = &**children; right },
                                                _ => unreachable!(),
                                            })) {
                                            let count = wrap(bound - initial);
                                            if let Some((new_while, new_init)) = try_countdown_latch(
                                                current, &head[init_index], count, later, outer,
                                            ) {
                                                *current = new_while;
                                                head[init_index] = new_init;
                                                *changed += 1;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                for slot in body_slots {
                    literal_writes.remove(&slot);
                }
            }
            Stmt::For { .. } | Stmt::Return { .. } | Stmt::ExprStmt { .. }
            | Stmt::Break { .. } | Stmt::Continue { .. } => {}
        }
    }
}

/// Convert `while v < C` loops with a dead counter into countdown latches.
pub fn apply_countdown_latches(program: &mut Program) -> usize {
    let mut changed = 0;
    for function in &mut program.functions {
        let parameters: SlotSet = function.parameters.iter().map(|p| p.slot).collect();
        countdown_block(&mut function.body, &[], &parameters, &mut changed);
    }
    changed
}

const DUPLICATED_BODY_STATEMENTS: usize = 10;
// The shortest bodies are copied eight times; they are the decoder-bound loops whose
// per-iteration test is the largest single instruction the body pays.
const OCT_BODY_STATEMENTS: usize = 3;
const OCT_MIN_BOUND: i128 = 16;
// A body short enough to copy four times without making the loop unwieldy.
const QUAD_BODY_STATEMENTS: usize = 5;
// Below this bound the extra copies' tail would do most of the work anyway.
const QUAD_MIN_BOUND: i128 = 8;
// Builtins the generator lowers inline; duplicating them costs only the instructions.
const DUPLICATED_BODY_BUILTINS: &[&str] = &["clz", "ctz", "bswap", "rotl", "mulhi"];

/// Duplicate a counted loop body so several iterations share one test.
///
/// `while i < N { BODY }`, where BODY ends in `i = i + 1` and nothing else writes i,
/// becomes `while i < N-F+1 { BODY x F }` followed by the original loop. The wide loop
/// only runs when F full iterations are still owed, so its F copies are exactly the
/// next F iterations; the tail can then run at most F-1 times. Both loops test a live
/// value, so a bound that is never reached still spins exactly as before. Negated and
/// inclusive bounds are rewritten to the same `i < N'` form, and nothing about the
/// body's order or effects changes, which the twin gate checks byte for byte. F is
/// eight for the shortest bodies, four for the next longest, and two otherwise, so a
/// throughput-bound loop pays one test per eight, four or two iterations.
pub fn apply_counted_loop_duplication(program: &mut Program) -> usize {
    let mut duplicated = 0;
    for function in &mut program.functions {
        duplicated += duplicate_counted_once(&mut function.body, &mut function.slots);
    }
    duplicated
}

/// The literal a slot holds on entry to the statement at `index`, when the last write
/// before it in the same block is a plain literal.
fn last_literal_write_before(block: &Block, index: usize, slot: i64) -> Option<i128> {
    for cursor in (0..index).rev() {
        let statement = &block.statements[cursor];
        if !writes_slot(std::slice::from_ref(statement), slot) {
            continue;
        }
        return match statement {

            Stmt::Let { slot: found, value, .. }
            | Stmt::Assign { slot: found, value, index: None, .. } if *found == slot => {
                constant(Some(value))
            }
            _ => None,
        };
    }
    None
}

/// True for the right operand `k` of `counter >> k`.
fn is_shift_by(expression: &Expr, counter: i64, shift: u8) -> bool {
    match expression {
            Expr::Binary {op, children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
            op == ">>"
                && matches!(peel_parens(Some(left)).unwrap(),
                            Expr::Name { slot, .. } if *slot == counter)
                && matches!(peel_parens(Some(right)).unwrap(),
                            Expr::IntLiteral { value, .. } if *value == shift as i128)
        }
        _ => false,
    }
}

fn count_group_shift_expr(expression: &Expr, counter: i64, shift: u8) -> usize {
    let peeled = peel_parens(Some(expression)).unwrap();
    if is_shift_by(peeled, counter, shift) {
        return 1;
    }
    match peeled {
        Expr::Unary { operand, .. } => count_group_shift_expr(operand, counter, shift),
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            count_group_shift_expr(left, counter, shift)
                + count_group_shift_expr(right, counter, shift)
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            arguments.iter()
                .map(|argument| count_group_shift_expr(argument, counter, shift))
                .sum()
        }
        Expr::ArrayFill { value, count, .. } => count * count_group_shift_expr(value, counter, shift),
        Expr::Index { operand, index, .. } => {
            count_group_shift_expr(operand, counter, shift)
                + count_group_shift_expr(index, counter, shift)
        }
        _ => 0,
    }
}

fn count_group_shift_stmt(statement: &Stmt, counter: i64, shift: u8) -> usize {
    match statement {
        Stmt::Let { value, .. } | Stmt::Return { value, .. }
        | Stmt::ExprStmt { expression: value, .. } => {
            count_group_shift_expr(value, counter, shift)
        }
        Stmt::Assign { value, index, .. } => {
            count_group_shift_expr(value, counter, shift)
                + index.as_ref().map_or(0, |index| count_group_shift_expr(index, counter, shift))
        }
        Stmt::If { condition, then_block, else_block, .. } => {
            count_group_shift_expr(condition, counter, shift)
                + then_block.statements.iter()
                    .map(|inner| count_group_shift_stmt(inner, counter, shift)).sum::<usize>()
                + else_block.as_ref().map_or(0, |block| {
                    block.statements.iter()
                        .map(|inner| count_group_shift_stmt(inner, counter, shift)).sum::<usize>()
                })
        }
        Stmt::Block(block) => block.statements.iter()
            .map(|inner| count_group_shift_stmt(inner, counter, shift)).sum(),
        _ => 0,
    }
}

fn replace_group_shift_expr(expression: &mut Expr, counter: i64, shift: u8,
                            name: &str, slot: i64) -> usize {
    if is_shift_by(expression, counter, shift) {
        *expression = Expr::Name { span: expression.span(), name: Cow::Owned(name.to_string()), slot };
        return 1;
    }
    match expression {
            Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
            replace_group_shift_expr(inner, counter, shift, name, slot)
        }
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &mut **children;
            replace_group_shift_expr(left, counter, shift, name, slot)
                + replace_group_shift_expr(right, counter, shift, name, slot)
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            arguments.iter_mut()
                .map(|argument| replace_group_shift_expr(argument, counter, shift, name, slot))
                .sum()
        }
        Expr::ArrayFill { value, .. } => {
            replace_group_shift_expr(value, counter, shift, name, slot)
        }
        Expr::Index { index, .. } => {
            replace_group_shift_expr(index, counter, shift, name, slot)
        }
        _ => 0,
    }
}

fn replace_group_shift_stmt(statement: &mut Stmt, counter: i64, shift: u8,
                            name: &str, slot: i64) -> usize {
    match statement {
        Stmt::Let { value, .. } | Stmt::Return { value, .. }
        | Stmt::ExprStmt { expression: value, .. } => {
            replace_group_shift_expr(value, counter, shift, name, slot)
        }
        Stmt::Assign { value, index, .. } => {
            replace_group_shift_expr(value, counter, shift, name, slot)
                + index.as_mut().map_or(0, |index| {
                    replace_group_shift_expr(index, counter, shift, name, slot)
                })
        }
        Stmt::If { condition, then_block, else_block, .. } => {
            replace_group_shift_expr(condition, counter, shift, name, slot)
                + then_block.statements.iter_mut()
                    .map(|inner| replace_group_shift_stmt(inner, counter, shift, name, slot))
                    .sum::<usize>()
                + else_block.as_mut().map_or(0, |block| {
                    block.statements.iter_mut()
                        .map(|inner| replace_group_shift_stmt(inner, counter, shift, name, slot))
                        .sum::<usize>()
                })
        }
        Stmt::Block(block) => block.statements.iter_mut()
            .map(|inner| replace_group_shift_stmt(inner, counter, shift, name, slot)).sum(),
        _ => 0,
    }
}

/// Share `counter >> k` across one duplicated group when the group cannot cross a
/// `2^k` boundary.
///
/// The wide loop copies F consecutive iterations, so a group runs the counter from
/// `s` to `s + F - 1`, and groups start at every value congruent to the entry literal
/// modulo F. When the entry literal is a multiple of F and `2^k >= F`, every group
/// start is a multiple of F below `2^k`, so a group can reach at most `2^k - 1` and
/// never crosses a block: every `counter >> k` in the group has the same value, and
/// one shift at the group's start answers for all copies. The shift is pure, so
/// computing it unconditionally cannot trap or reorder anything.
fn share_group_shifts(statements: &mut Vec<Stmt>, factor: usize, counter: i64,
                      counter_name: &str, start: i128, span: Span, slots: &mut usize) -> usize {
    if factor == 0 || start.rem_euclid(factor as i128) != 0 {
        return 0;
    }
    let mut plans = Vec::new();
    for shift in 1..=62u8 {
        if (1i128 << shift) < factor as i128 {
            continue;
        }
        let count: usize = statements.iter()
            .map(|statement| count_group_shift_stmt(statement, counter, shift))
            .sum();
        if count < 2 {
            continue;
        }
        let slot = *slots as i64;
        *slots += 1;
        let name = Cow::Owned(format!("__group_shift_{}", slot));
        for statement in statements.iter_mut() {
            replace_group_shift_stmt(statement, counter, shift, &name, slot);
        }
        plans.push(Stmt::Let {
            span,
            name,
            mutable: false,
            value: Expr::Binary {span,
                op: Op::lit(">>"),
                children: Box::new(crate::syntax::ExprPair { left: Expr::Name {
                    span, name: Cow::Owned(counter_name.to_string()), slot: counter,
                }, right: Expr::IntLiteral { span, value: shift as i128 } })},
            slot,
            array_size: None,
            type_name: "i64".to_string(),
        });
    }
    let shared = plans.len();
    for (offset, plan) in plans.into_iter().enumerate() {
        statements.insert(offset, plan);
    }
    shared
}

fn duplicate_counted_once(block: &mut Block, slots: &mut usize) -> usize {
    for index in 0..block.statements.len() {
        match &mut block.statements[index] {
            Stmt::If { then_block, else_block, .. } => {
                let found = duplicate_counted_once(then_block, slots);
                if found > 0 {
                    return found;
                }
                if let Some(otherwise) = else_block {
                    let found = duplicate_counted_once(otherwise, slots);
                    if found > 0 {
                        return found;
                    }
                }
            }
            Stmt::While { body, .. } => {
                let found = duplicate_counted_once(body, slots);
                if found > 0 {
                    return found;
                }
            }
            Stmt::Block(inner) => {
                let found = duplicate_counted_once(inner, slots);
                if found > 0 {
                    return found;
                }
            }
            _ => {}
        }
    }
    for index in 0..block.statements.len() {
        let Stmt::While { condition, body, span, countdown } = &block.statements[index] else {
            continue;
        };
        let Some((counter, counter_name, bound, inclusive)) = counted_loop_shape(condition) else {
            continue;
        };
        if !is_duplicable_body(body, counter) {
            continue;
        }
        let factor: i128 = if body.statements.len() <= OCT_BODY_STATEMENTS
            && bound >= OCT_MIN_BOUND
        {
            8
        } else if body.statements.len() <= QUAD_BODY_STATEMENTS
            && bound >= QUAD_MIN_BOUND
        {
            4
        } else {
            2
        };
        let wide_bound = bound - factor + 1 + i128::from(inclusive);
        let wide_condition = Expr::Binary {span: condition.span(),
            op: Op::lit("<"),
            children: Box::new(crate::syntax::ExprPair { left: Expr::Name {
                span: condition.span(),
                name: Cow::Owned(counter_name.to_string()),
                slot: counter,
            }, right: Expr::IntLiteral { span: condition.span(), value: wide_bound } })};
        let mut widened = Vec::with_capacity(body.statements.len() * factor as usize);
        for _ in 0..factor {
            widened.extend(body.statements.iter().cloned());
        }
        elide_pair_masks(&mut widened);
        if let Some(start) = last_literal_write_before(block, index, counter) {
            share_group_shifts(&mut widened, factor as usize, counter, counter_name,
                               start, *span, slots);
        }
        let wide = Stmt::While {
            span: *span,
            condition: wide_condition,
            body: Block { span: body.span, statements: widened },
            countdown: *countdown,
        };
        let tail = block.statements[index].clone();
        block.statements[index] = wide;
        block.statements.insert(index + 1, tail);
        return 1;
    }
    0
}

/// The slot, mask and other addend of `s = (s + other) & mask`.
fn masked_accumulator_update(statement: &Stmt) -> Option<(i64, i128, &Expr)> {
    let Stmt::Assign { slot, value, index: None, .. } = statement else { return None };
    let Expr::Binary {op, children, ..} = peel_parens(Some(value))? else { return None };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "&" {
        return None;
    }
    let Expr::IntLiteral { value: mask, .. } = peel_parens(Some(right))? else { return None };
    let Expr::Binary {op: add, children, ..} =
        peel_parens(Some(left))? else { return None };
        let crate::syntax::ExprPair { left: accumulator, right: other } = &**children;
    if add != "+" {
        return None;
    }
    let Expr::Name { slot: accumulator_slot, .. } = peel_parens(Some(accumulator))? else {
        return None;
    };
    if accumulator_slot != slot {
        return None;
    }
    Some((*slot, *mask, other))
}

/// True for `2^k - 1`, the masks whose low bits survive an unmasked add.
fn is_low_bits_mask(mask: i128) -> bool {
    0 <= mask && mask <= i128::from(i64::MAX) && (mask & (mask + 1)) == 0
}

/// Drop the first of two consecutive `s = (s + x) & M` updates in a doubled loop body.
///
/// When M is `2^k - 1`, `((s + a) & M + b) & M` and `(s + a + b) & M` agree in every
/// bit the second mask keeps, because nothing above bit k can carry down. The first
/// mask therefore disappears once no statement between the two updates reads `s` and
/// the second update's `b` does not itself read `s`; a `b` that reads `s` would observe
/// the unmasked high bits. `a` may read `s`, since both forms read the value before the
/// first update. Only the duplicated wide body is rewritten; its one-shot tail keeps
/// its single mask.
fn elide_pair_masks(statements: &mut [Stmt]) -> usize {
    let mut elided = 0;
    for index in 0..statements.len() {
        let Some((slot, mask, _)) = masked_accumulator_update(&statements[index]) else {
            continue;
        };
        if !is_low_bits_mask(mask) {
            continue;
        }
        for cursor in index + 1..statements.len() {
            if writes_slot(std::slice::from_ref(&statements[cursor]), slot) {
                if let Some((next_slot, next_mask, other)) =
                    masked_accumulator_update(&statements[cursor])
                {
                    if next_slot == slot && next_mask == mask
                        && count_reads_expr(other, slot) == 0
                    {
                        if let Stmt::Assign { value, .. } = &mut statements[index] {
                            let Expr::Binary {children, ..} = value else { unreachable!() };
                                let crate::syntax::ExprPair { left: left, .. } = &mut **children;
                            *value = (*left).clone();
                            elided += 1;
                        }
                    }
                }
                break;
            }
            if count_reads_stmt(&statements[cursor], slot) > 0 {
                break;
            }
        }
    }
    elided
}

/// `while i < N` or `while i <= N` with a literal bound, as the counter and its bound.
fn counted_loop_shape(condition: &Expr) -> Option<(i64, &str, i128, bool)> {
    let Expr::Binary {op, children, ..} = peel_parens(Some(condition)).unwrap() else {
        return None;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "<" && op != "<=" {
        return None;
    }
    let Expr::Name { name, slot, .. } = peel_parens(Some(left)).unwrap() else {
        return None;
    };
    let Expr::IntLiteral { value, .. } = peel_parens(Some(right)).unwrap() else {
        return None;
    };
    if op == "<" && *value == i128::MIN {
        return None;
    }
    Some((*slot, &*name, *value, op == "<="))
}

/// True when the body can be executed twice in a row without changing meaning: every
/// statement is straight-line, nothing jumps out of the loop, there is no inner loop to
/// multiply, and the only write to the counter is the final `+ 1`.
fn is_duplicable_body(body: &Block, counter: i64) -> bool {
    if body.statements.is_empty() || body.statements.len() > DUPLICATED_BODY_STATEMENTS {
        return false;
    }
    let Some(last) = body.statements.last() else {
        return false;
    };
    if !matches!(counter_step(last, counter), Some(Step::Add(1))) {
        return false;
    }
    if writes_slot(&body.statements[..body.statements.len() - 1], counter) {
        return false;
    }
    body.statements.iter().all(duplicable_statement)
}

fn duplicable_statement(statement: &Stmt) -> bool {
    match statement {
        Stmt::Match { .. } => false,
        // A float element store duplicates safely: the per-copy counter
        // chaining advances the store's index like any other read, and the
        // float-pair rotation then pairs the copies for the generator's
        // packed fusion. An integer element store stays alone - its shapes
        // feed the array-fill helper, which the copies would break.
        Stmt::Assign { index: Some(_), float: true, .. } => true,
        Stmt::Assign { index: Some(_), .. } => false,
        Stmt::Let { value, .. } | Stmt::Assign { value, .. } => {
            !has_call(Some(value), DUPLICATED_BODY_BUILTINS)
        }
        Stmt::ExprStmt { .. } => false,
        Stmt::If { condition, then_block, else_block, .. } => {
            !has_call(Some(condition), DUPLICATED_BODY_BUILTINS)
                && then_block.statements.iter().all(duplicable_statement)
                && else_block.as_ref().map_or(true, |block| {
                    block.statements.iter().all(duplicable_statement)
                })
        }
        Stmt::Block(inner) => inner.statements.iter().all(duplicable_statement),
        Stmt::While { .. } | Stmt::For { .. } | Stmt::Break { .. }
        | Stmt::Continue { .. } | Stmt::Return { .. } => false,
    }
}

const UNROLL_TRIP_LIMIT: usize = 16;
const UNROLL_BODY_STATEMENTS: usize = 8;

#[derive(Debug, Clone, Copy)]
enum Step {
    Add(i128),
    Mul(i128),
    Shl(i128),
}

impl Step {
    fn apply(self, current: i128) -> i128 {
        match self {
            Step::Add(value) => wrap(current + value),
            Step::Mul(value) => wrap(current * value),
            Step::Shl(value) => wrap(current << (value & 63)),
        }
    }
}

fn counter_step(statement: &Stmt, slot: i64) -> Option<Step> {
    let Stmt::Assign { slot: found, value, index: None, .. } = statement else {
        return None;
    };
    if *found != slot {
        return None;
    }
    let Expr::Binary {op, children, ..} = peel_parens(Some(value)).unwrap() else {
        return None;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    let Expr::Name { slot: left_slot, .. } = peel_parens(Some(left)).unwrap() else {
        return None;
    };
    if *left_slot != slot {
        return None;
    }
    let Expr::IntLiteral { value: constant, .. } = peel_parens(Some(right)).unwrap() else {
        return None;
    };
    match op.as_str() {
        "+" => Some(Step::Add(*constant)),
        "*" => Some(Step::Mul(*constant)),
        "<<" => Some(Step::Shl(*constant)),
        _ => None,
    }
}

fn counter_bound(expression: &Expr) -> Option<(i128, bool)> {
    let Expr::Binary {op, children, ..} = peel_parens(Some(expression)).unwrap() else {
        return None;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "<" && op != "<=" {
        return None;
    }
    if !matches!(peel_parens(Some(left)).unwrap(), Expr::Name { .. }) {
        return None;
    }
    let Expr::IntLiteral { value, .. } = peel_parens(Some(right)).unwrap() else {
        return None;
    };
    Some((*value, op == "<="))
}

fn writes_slot(statements: &[Stmt], slot: i64) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::Assign { slot: found, .. } | Stmt::Let { slot: found, .. } => *found == slot,
        Stmt::If { then_block, else_block, .. } => {
            writes_slot(&then_block.statements, slot)
                || else_block.as_ref().map_or(false, |block| writes_slot(&block.statements, slot))
        }
        Stmt::While { body, .. } => writes_slot(&body.statements, slot),
        _ => false,
    })
}

fn calls_named(expression: &Expr, name: &str) -> bool {
    match expression {
            Expr::Call { name: found, arguments, .. } => {
            found == name || arguments.iter().any(|argument| calls_named(argument, name))
        }
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
            calls_named(inner, name)
        }
        Expr::Binary {children, ..} => { let crate::syntax::ExprPair { left: left, right: right } = &**children; calls_named(left, name) || calls_named(right, name) },
        Expr::Index { operand, index, .. } => {
            calls_named(operand, name) || calls_named(index, name)
        }
        Expr::ArrayLiteral { elements, .. } => elements.iter().any(|element| calls_named(element, name)),
        Expr::ArrayFill { value, .. } => calls_named(value, name),
        _ => false,
    }
}

fn calls_self(statements: &[Stmt], name: &str) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::ExprStmt { expression, .. } => calls_named(expression, name),
        Stmt::Let { value, .. } | Stmt::Return { value, .. } => calls_named(value, name),
        Stmt::Assign { value, index, .. } => {
            calls_named(value, name) || index.as_ref().map_or(false, |index| calls_named(index, name))
        }
        Stmt::If { condition, then_block, else_block, .. } => {
            calls_named(condition, name)
                || calls_self(&then_block.statements, name)
                || else_block.as_ref().map_or(false, |block| calls_self(&block.statements, name))
        }
        Stmt::While { condition, body, .. } => {
            calls_named(condition, name) || calls_self(&body.statements, name)
        }
        _ => false,
    })
}

fn jumps(statements: &[Stmt]) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::Break { .. } | Stmt::Continue { .. } => true,
        Stmt::If { then_block, else_block, .. } => {
            jumps(&then_block.statements)
                || else_block.as_ref().map_or(false, |block| jumps(&block.statements))
        }
        Stmt::While { body, .. } => jumps(&body.statements),
        _ => false,
    })
}

fn clone_with_literal(expression: &Expr, slot: i64, value: i128) -> Expr {
    match expression {
        Expr::Field { span, operand, name, slot: found, width, float, slice } => Expr::Field {
            span: *span, operand: Box::new(clone_with_literal(operand, slot, value)),
            name: name.clone(), slot: *found, width: *width, float: *float, slice: *slice,
        },
        Expr::StructLiteral { span, name, arguments, base_slot } => Expr::StructLiteral {
            span: *span, name: name.clone(), base_slot: *base_slot,
            arguments: arguments.iter().map(|argument| clone_with_literal(argument, slot, value)).collect(),
        },
        Expr::EnumLiteral { span, enum_name, variant, arguments, tag, base_slot } => Expr::EnumLiteral {
            span: *span, enum_name: enum_name.clone(), variant: variant.clone(), tag: *tag,
            base_slot: *base_slot, arguments: arguments.iter()
                .map(|argument| clone_with_literal(argument, slot, value)).collect(),
        },
            Expr::Name { span, name, slot: found } if *found == slot => {
            Expr::IntLiteral { span: *span, value }
        }
        Expr::Name { span, name, slot } => Expr::Name {
            span: *span, name: name.clone(), slot: *slot,
        },
        Expr::IntLiteral { span, value } => Expr::IntLiteral { span: *span, value: *value },
        Expr::StrLiteral { span, text, label, bytes } => Expr::StrLiteral {
            span: *span, text: text.clone(), label: label.clone(), bytes: *bytes,
        },
        Expr::Parens { span, inner } => Expr::Parens {
            span: *span,
            inner: Box::new(clone_with_literal(inner, slot, value)),
        },
        Expr::Try { span, inner } => Expr::Try {
            span: *span,
            inner: Box::new(clone_with_literal(inner, slot, value)),
        },
        // A function value (ADR-737): the reference is static and the call's
        // pointer slot cannot hold an integer literal, so only the arguments
        // recurse.
        Expr::FnRef { span, name } => Expr::FnRef { span: *span, name: name.clone() },
        Expr::IndirectCall { span, slot: pointer, arguments, signature } => Expr::IndirectCall {
            span: *span,
            slot: *pointer,
            arguments: arguments.iter().map(|argument| clone_with_literal(argument, slot, value)).collect(),
            signature: signature.clone(),
        },
        Expr::Unary { span, op, operand } => Expr::Unary {
            span: *span,
            op: op.clone(),
            operand: Box::new(clone_with_literal(operand, slot, value)),
        },
        Expr::Binary {span, op, children} => { let crate::syntax::ExprPair { left: left, right: right } = &**children; Expr::Binary {span: *span,
            op: op.clone(),
            children: Box::new(crate::syntax::ExprPair { left: clone_with_literal(left, slot, value), right: clone_with_literal(right, slot, value) })} },
        Expr::Call { span, name, arguments } => Expr::Call {
            span: *span,
            name: name.clone(),
            arguments: arguments.iter().map(|argument| clone_with_literal(argument, slot, value)).collect(),
        },
        Expr::Index { span, operand, index, slot: base, size, float, width, slice, slice_all } => Expr::Index {
            span: *span,
            operand: Box::new(clone_with_literal(operand, slot, value)),
            index: Box::new(clone_with_literal(index, slot, value)),
            slot: *base,
            size: *size,
            float: *float,
            width: *width,
            slice: *slice, slice_all: *slice_all,
        },
        Expr::ArrayLiteral { span, elements } => Expr::ArrayLiteral {
            span: *span,
            elements: elements.iter().map(|element| clone_with_literal(element, slot, value)).collect(),
        },
        Expr::ArrayFill { span, value: filled, count } => Expr::ArrayFill {
            span: *span,
            value: Box::new(clone_with_literal(filled, slot, value)),
            count: *count,
        },
        Expr::FLit { span, value: fvalue } => Expr::FLit { span: *span, value: *fvalue },
        Expr::FBinary { span, op, children } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            Expr::FBinary {
                span: *span,
                op: op.clone(),
                children: Box::new(crate::syntax::ExprPair {
                    left: clone_with_literal(left, slot, value),
                    right: clone_with_literal(right, slot, value),
                }),
            }
        }
        Expr::Cast { span, inner, to_float, from_float, to_str, to_width } => Expr::Cast {
            span: *span,
            inner: Box::new(clone_with_literal(inner, slot, value)),
            to_float: *to_float, from_float: *from_float, to_str: *to_str, to_width: *to_width,
        },
    }
}

fn clone_statement(statement: &Stmt, slot: i64, value: i128) -> Stmt {
    match statement {
        Stmt::Match { .. } => statement.clone(),
        Stmt::Let { span, name, mutable, value: expr, slot: found, array_size, type_name } =>
            Stmt::Let {
                span: *span, name: name.clone(), mutable: *mutable,
                value: clone_with_literal(expr, slot, value), slot: *found, array_size: *array_size,
                type_name: type_name.clone(),
            },
        Stmt::Assign { span, name, value: expr, slot: found, index, field, temp_slot, array_size, float, elem_size, aggregate } =>
            Stmt::Assign {
                span: *span, name: name.clone(), value: clone_with_literal(expr, slot, value),
                slot: *found,
                index: index.as_deref().map(|index| Box::new(clone_with_literal(index, slot, value))),
                field: field.as_deref().map(|field| Box::new(clone_with_literal(field, slot, value))),
                temp_slot: *temp_slot, array_size: *array_size, float: *float, elem_size: *elem_size, aggregate: *aggregate,
            },
        Stmt::Return { span, value: expr } => Stmt::Return {
            span: *span, value: clone_with_literal(expr, slot, value),
        },
        Stmt::ExprStmt { span, expression } => Stmt::ExprStmt {
            span: *span, expression: clone_with_literal(expression, slot, value),
        },
        Stmt::If { span, condition, then_block, else_block } => Stmt::If {
            span: *span,
            condition: clone_with_literal(condition, slot, value),
            then_block: clone_block(then_block, slot, value),
            else_block: else_block.as_deref().map(|block| Box::new(clone_block(block, slot, value))),
        },
        Stmt::While { span, condition, body, countdown } => Stmt::While {
            span: *span,
            condition: clone_with_literal(condition, slot, value),
            body: clone_block(body, slot, value),
            countdown: *countdown,
        },
        Stmt::Block(block) => Stmt::Block(clone_block(block, slot, value)),
        Stmt::For { .. } | Stmt::Break { .. } | Stmt::Continue { .. } => statement.clone(),
    }
}

fn clone_block(block: &Block, slot: i64, value: i128) -> Block {
    Block {
        span: block.span,
        statements: block.statements.iter()
            .map(|statement| clone_statement(statement, slot, value))
            .collect(),
    }
}

fn unrolled_loop(statement: &Stmt, loop_statement: Option<&Stmt>, function_name: &str)
    -> Option<Vec<Stmt>> {
    let Stmt::While { span: loop_span, condition, body, .. } = loop_statement? else {
        return None;
    };
    if body.statements.is_empty() {
        return None;
    }
    let (Stmt::Let { value, slot, name, .. } | Stmt::Assign { value, slot, name, .. }) = statement else {
        return None;
    };
    let Expr::IntLiteral { value: initial, .. } = peel_parens(Some(value)).unwrap() else {
        return None;
    };
    if body.statements.len() > UNROLL_BODY_STATEMENTS || jumps(&body.statements)
        || !calls_self(&body.statements, function_name)
    {
        return None;
    }
    let step = counter_step(body.statements.last().unwrap(), *slot)?;
    let (limit, inclusive) = counter_bound(condition)?;
    if writes_slot(&body.statements[..body.statements.len() - 1], *slot) {
        return None;
    }
    let mut values = Vec::new();
    let mut current = *initial;
    while if inclusive { current <= limit } else { current < limit } {
        values.push(current);
        if values.len() > UNROLL_TRIP_LIMIT {
            return None;
        }
        current = step.apply(current);
    }
    let mut steps = vec![statement.clone()];
    for counter in values {
        for body_statement in &body.statements[..body.statements.len() - 1] {
            steps.push(clone_statement(body_statement, *slot, counter));
        }
    }
    steps.push(Stmt::Assign {
        span: *loop_span,
        name: name.clone(),
        value: Expr::IntLiteral { span: *loop_span, value: current },
        slot: *slot,
        index: None,

        field: None,
        temp_slot: None,
        array_size: None,
        float: false,
        elem_size: 8,
        aggregate: 0,
    });
    Some(steps)
}

/// Unroll a short constant-trip while into clones with literal counter values.
pub fn apply_constant_loop_unrolling(program: &mut Program) -> usize {
    let mut unrolled = 0;
    for function in &mut program.functions {
        let name = function.name.clone();
        unrolled += unroll_block(&mut function.body, &name);
    }
    unrolled
}

fn unroll_block(block: &mut Block, function_name: &str) -> usize {
    let mut unrolled = 0;
    for statement in &mut block.statements {
        match statement {
            Stmt::If { then_block, else_block, .. } => {
                unrolled += unroll_block(then_block, function_name);
                if let Some(otherwise) = else_block {
                    unrolled += unroll_block(otherwise, function_name);
                }
            }
            Stmt::While { body, .. } => unrolled += unroll_block(body, function_name),
            _ => {}
        }
    }
    let mut statements = Vec::new();
    let original = std::mem::take(&mut block.statements);
    // Rebuilding clones every statement, so skip it when no adjacency in this
    // block can unroll: a literal-seeded binding directly followed by a loop.
    let unrollable = original.windows(2).any(|pair| {
        matches!(&pair[1], Stmt::While { .. })
            && unrolled_loop(&pair[0], Some(&pair[1]), function_name).is_some()
    });
    if !unrollable {
        block.statements = original;
        return unrolled;
    }
    let mut index = 0;
    while index < original.len() {
        let following = original.get(index + 1);
        match unrolled_loop(&original[index], following, function_name) {
            Some(replacement) => {
                statements.extend(replacement);
                index += 2;
                unrolled += 1;
            }
            None => {
                statements.push(original[index].clone());
                index += 1;
            }
        }
    }
    block.statements = statements;
    unrolled
}

/// Unroll a one-bit shift loop by two without changing what it computes.
///
/// `while (x & 1) == 0 { x = x >> 1; }` tests once per shift; testing two low bits at
/// once halves the branches. The original test is kept as an `if` tail, which can run
/// at most once, so an odd value still exits immediately and `x == 0` still spins in the
/// wide loop exactly as the original spun in the narrow one.
pub fn apply_shift_loop_unrolling(program: &mut Program) -> usize {
    let mut unrolled = 0;
    for function in &mut program.functions {
        for _ in 0..64 {
            if !unroll_shift_once(&mut function.body) {
                break;
            }
            unrolled += 1;
        }
    }
    unrolled
}

fn unroll_shift_once(block: &mut Block) -> bool {
    for index in 0..block.statements.len() {
        match &mut block.statements[index] {
            Stmt::If { then_block, else_block, .. } => {
                if unroll_shift_once(then_block) {
                    return true;
                }
                if let Some(otherwise) = else_block {
                    if unroll_shift_once(otherwise) {
                        return true;
                    }
                }
            }
            Stmt::While { body, .. } => {
                if unroll_shift_once(body) {
                    return true;
                }
            }
            Stmt::Block(inner) => {
                if unroll_shift_once(inner) {
                    return true;
                }
            }
            _ => {}
        }
    }
    for index in 0..block.statements.len() {
        let Stmt::While { condition, body, span, countdown } = &block.statements[index] else {
            continue;
        };
        let Some((wide_condition, wide_body, tail_condition, tail_body)) =
            widened_shift_loop(condition, body) else { continue };
        let wide = Stmt::While {
            span: *span, condition: wide_condition, body: wide_body, countdown: *countdown,
        };
        let tail = Stmt::If {
            span: *span, condition: tail_condition, then_block: tail_body, else_block: None,
        };
        block.statements[index] = wide;
        block.statements.insert(index + 1, tail);
        return true;
    }
    false
}

/// Match `(x & 1) == 0` and return the name it tests.
fn shift_test(expression: &Expr) -> Option<&Expr> {
    let Expr::Binary {op, children, ..} =
        peel_parens(Some(expression)).unwrap() else { return None };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "=="
        || !matches!(peel_parens(Some(right)).unwrap(), Expr::IntLiteral { value: 0, .. })
    {
        return None;
    }
    let Expr::Binary {op: and_op, children, ..} =
        peel_parens(Some(left)).unwrap() else { return None };
        let crate::syntax::ExprPair { left: inner_left, right: inner_right } = &**children;
    if and_op != "&"
        || !matches!(peel_parens(Some(inner_right)).unwrap(),
            Expr::IntLiteral { value: 1, .. })
    {
        return None;
    }
    let operand = peel_parens(Some(inner_left)).unwrap();
    matches!(operand, Expr::Name { .. }).then_some(operand)
}

fn shift_test_of(name: &Expr, mask: i128) -> Expr {
    let span = name.span();
    let masked = Expr::Binary {span,
        op: Op::lit("&"),
        children: Box::new(crate::syntax::ExprPair { left: name.clone(), right: Expr::IntLiteral { span, value: mask } })};
    Expr::Binary {span,
        op: Op::lit("=="),
        children: Box::new(crate::syntax::ExprPair { left: Expr::Parens { span, inner: Box::new(masked) }, right: Expr::IntLiteral { span, value: 0 } })}
}

/// Double the step of one `x = x >> 1` or `k = k + 1` assignment, or refuse.
fn widen_shift_assignment(statement: &Stmt, tested: &[&Expr]) -> Option<Stmt> {
    let Stmt::Assign { span, name, value, slot, index: None, temp_slot: None, array_size, .. }
        = statement else { return None };
    let Expr::Binary {span: value_span, op, children, ..} =
        peel_parens(Some(value)).unwrap() else { return None };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if !matches!(peel_parens(Some(right)).unwrap(), Expr::IntLiteral { value: 1, .. }) {
        return None;
    }
    let Expr::Name { slot: read, .. } = peel_parens(Some(left)).unwrap() else { return None };
    if read != slot {
        return None;
    }
    if op == ">>" && !tested.iter().any(|candidate| {
        matches!(candidate, Expr::Name { slot: tested_slot, .. } if tested_slot == slot)
    }) {
        return None;
    }
    if op != ">>" && op != "+" {
        return None;
    }
    Some(Stmt::Assign {
        span: *span,
        name: name.clone(),
        value: Expr::Binary {span: *value_span,
            op: op.clone(),
            children: Box::new(crate::syntax::ExprPair { left: left.clone(), right: Expr::IntLiteral { span: *value_span, value: 2 } })},
        slot: *slot,
        index: None,

        field: None,
        temp_slot: None,
        array_size: *array_size,
        float: false,
        elem_size: 8,
        aggregate: 0,
    })
}

/// The wide form of a shift loop and the one-shot tail that finishes it.
fn widened_shift_loop(condition: &Expr, body: &Block) -> Option<(Expr, Block, Expr, Block)> {
    let peeled = peel_parens(Some(condition)).unwrap();
    let tested: Vec<&Expr> = match peeled {
        Expr::Binary {op, children, ..} if op == "&&" => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            vec![shift_test(left)?, shift_test(right)?]
        }
        _ => vec![shift_test(peeled)?],
    };
    let mut wide_statements = Vec::new();
    let mut shifts = 0;
    for statement in &body.statements {
        let widened = widen_shift_assignment(statement, &tested)?;
        if let Stmt::Assign { value: Expr::Binary { op, .. }, .. } = &widened {
            if op == ">>" {
                shifts += 1;
            }
        }
        wide_statements.push(widened);
    }
    if shifts != tested.len() {
        return None;
    }
    let wide_condition = match tested.as_slice() {
        [one] => shift_test_of(one, 3),
        [first, second] => Expr::Binary {span: peeled.span(),
            op: Op::lit("&&"),
            children: Box::new(crate::syntax::ExprPair { left: shift_test_of(first, 3), right: shift_test_of(second, 3) })},
        _ => return None,
    };
    let wide_body = Block { span: body.span, statements: wide_statements };
    Some((wide_condition, wide_body, peeled.clone(), body.clone()))
}

const INLINE_EXPANSION_NODES: usize = 512;
const INLINE_ROUNDS: usize = 8;

fn node_count(expression: &Expr) -> usize {
    match expression {
        Expr::Field { operand, .. } => 1 + node_count(operand),
        Expr::StructLiteral { arguments, .. } | Expr::EnumLiteral { arguments, .. } =>
            1 + arguments.iter().map(node_count).sum::<usize>(),
            Expr::IntLiteral { .. } | Expr::Name { .. } | Expr::StrLiteral { .. } => 1,
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
            1 + node_count(inner)
        }
        Expr::Binary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            1 + node_count(left) + node_count(right)
            }
            Expr::Index { operand: left, index: right, .. } => {
            1 + node_count(left) + node_count(right)
            }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            1 + arguments.iter().map(node_count).sum::<usize>()
        }
        Expr::ArrayFill { value, count, .. } => 1 + count * node_count(value),
        Expr::FLit { .. } => 1,
        Expr::FBinary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            1 + node_count(left) + node_count(right)
        }
        Expr::Cast { inner, .. } => 1 + node_count(inner),
        Expr::Try { inner, .. } => 1 + node_count(inner),
        Expr::FnRef { .. } => 1,
        Expr::IndirectCall { arguments, .. } => 1 + arguments.iter().map(node_count).sum::<usize>(),
    }
}

type InlineBodies = FastMap<Cow<'static, str>, (Vec<crate::syntax::Parameter>, Expr)>;

fn single_return_bodies(program: &Program) -> InlineBodies {
    let mut bodies = InlineBodies::default();
    // A parameter that carries more than one word (a slice, a struct, an enum)
    // cannot be substituted into a single expression, so such callees are left
    // alone (ADR-391, ADR-394).
    let aggregates: Vec<&str> = program.structs.iter().map(|declared| declared.name.as_ref())
        .chain(program.enums.iter().map(|declared| declared.name.as_ref()))
        // Outcome is predeclared, not declared in the program (ADR-730).
        .chain(std::iter::once("Outcome"))
        .collect();
    for function in &program.functions {
        if aggregates.contains(&function.return_type.as_str()) {
            continue;
        }
        if function.parameters.iter().any(|p| {
            p.type_name.starts_with("[]")
                || aggregates.contains(&p.type_name.as_str())
        }) {
            continue;
        }
        if function.body.statements.len() == 1 {
            if let Stmt::Return { value, .. } = &function.body.statements[0] {
                if node_count(value) <= INLINE_EXPANSION_NODES && !contains_index(value) {
                    bodies.insert(
                        function.name.clone(),
                        (function.parameters.clone(), value.clone()),
                    );
                }
            }
        }
    }
    bodies
}

fn substitute_parameters(expression: &Expr, substitutions: &SmallMap<i64, Expr>) -> Expr {
    match expression {
        Expr::Name { slot, .. } => match substitutions.get(slot) {
            Some(replacement) => replacement.clone(),
            None => expression.clone(),
        },
        Expr::Parens { span, inner } => Expr::Parens {
            span: *span,
            inner: Box::new(substitute_parameters(inner, substitutions)),
        },
        Expr::Unary { span, op, operand } => Expr::Unary {
            span: *span,
            op: op.clone(),
            operand: Box::new(substitute_parameters(operand, substitutions)),
        },
        Expr::Binary {span, op, children} => { let crate::syntax::ExprPair { left: left, right: right } = &**children; Expr::Binary {span: *span,
            op: op.clone(),
            children: Box::new(crate::syntax::ExprPair { left: substitute_parameters(left, substitutions), right: substitute_parameters(right, substitutions) })} },
        Expr::Call { span, name, arguments } => Expr::Call {
            span: *span,
            name: name.clone(),
            arguments: arguments.iter()
                .map(|argument| substitute_parameters(argument, substitutions))
                .collect(),
        },
        Expr::Index { span, operand, index, slot, size, float, width, slice, slice_all } => Expr::Index {
            span: *span,
            float: *float,
            operand: Box::new(substitute_parameters(operand, substitutions)),
            index: Box::new(substitute_parameters(index, substitutions)),
            slot: *slot,
            size: *size,
            width: *width,
            slice: *slice, slice_all: *slice_all,
        },
        Expr::FBinary { span, op, children } => Expr::FBinary { span: *span,
            op: op.clone(),
            children: Box::new(crate::syntax::ExprPair {
                left: substitute_parameters(&children.left, substitutions),
                right: substitute_parameters(&children.right, substitutions) }) },
        Expr::Cast { span, inner, to_float, from_float, to_str, to_width } => Expr::Cast {
            span: *span,
            inner: Box::new(substitute_parameters(inner, substitutions)),
            to_float: *to_float, from_float: *from_float, to_str: *to_str, to_width: *to_width,
        },
        // A function-value parameter read as an indirect call's pointer
        // (ADR-737): a named function becomes a direct call, a function
        // binding rewrites the slot reference.
        Expr::IndirectCall { span, slot: pointer, arguments, signature } => {
            let arguments = arguments.iter()
                .map(|argument| substitute_parameters(argument, substitutions))
                .collect();
            match substitutions.get(pointer) {
                Some(Expr::FnRef { name, .. }) => Expr::Call {
                    span: *span,
                    name: name.clone(),
                    arguments,
                },
                Some(Expr::Name { slot: replacement_slot, .. }) => Expr::IndirectCall {
                    span: *span,
                    slot: *replacement_slot,
                    arguments,
                    signature: signature.clone(),
                },
                _ => Expr::IndirectCall {
                    span: *span,
                    slot: *pointer,
                    arguments,
                    signature: signature.clone(),
                },
            }
        }
        Expr::FnRef { .. } => expression.clone(),
        other => other.clone(),
    }
}

/// Every slot an indirect call uses as its pointer, recursively (ADR-737).
fn indirect_pointer_slots(expression: &Expr, out: &mut Vec<i64>) {
    match expression {
        Expr::IndirectCall { slot, arguments, .. } => {
            out.push(*slot);
            for argument in arguments {
                indirect_pointer_slots(argument, out);
            }
        }
        Expr::Call { arguments, .. }
        | Expr::StructLiteral { arguments, .. }
        | Expr::EnumLiteral { arguments, .. } => {
            for argument in arguments {
                indirect_pointer_slots(argument, out);
            }
        }
        Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. }
        | Expr::Cast { inner, .. } | Expr::Try { inner, .. } => {
            indirect_pointer_slots(inner, out);
        }
        Expr::Field { operand, .. } => indirect_pointer_slots(operand, out),
        Expr::Binary { children, .. } | Expr::FBinary { children, .. } => {
            indirect_pointer_slots(&children.left, out);
            indirect_pointer_slots(&children.right, out);
        }
        Expr::Index { operand, index, .. } => {
            indirect_pointer_slots(operand, out);
            indirect_pointer_slots(index, out);
        }
        Expr::ArrayLiteral { elements, .. } => {
            for element in elements {
                indirect_pointer_slots(element, out);
            }
        }
        Expr::ArrayFill { value, .. } => indirect_pointer_slots(value, out),
        _ => {}
    }
}

fn calls_in(expression: &Expr, found: &mut Vec<Cow<'static, str>>) {
    if let Expr::Call { name, arguments, .. } = expression {
        found.push(name.clone());
        for argument in arguments {
            calls_in(argument, found);
        }
        return;
    }
    match expression {
            Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => calls_in(inner, found),
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            calls_in(left, found);
            calls_in(right, found);
        }
        Expr::Index { operand, index, .. } => {
            calls_in(operand, found);
            calls_in(index, found);
        }
        Expr::ArrayLiteral { elements, .. } => {
            for element in elements {
                calls_in(element, found);
            }
        }
        Expr::ArrayFill { value, .. } => calls_in(value, found),
        _ => {}
    }
}

fn inlined_body(name: &Cow<'static, str>, arguments: &[Expr], bodies: &InlineBodies,
                active: &[Cow<'static, str>]) -> Option<Expr> {
    let (parameters, value) = bodies.get(name)?;
    let mut substitutions = SmallMap::new();
    for (parameter, argument) in parameters.iter().zip(arguments.iter()) {
        let count = count_reads_expr(value, parameter.slot);
        if count == 0 && (has_call(Some(argument), &[]) || may_trap(Some(argument))) {
            return None;
        }
        if count > 1 && has_call(Some(argument), &[]) {
            return None;
        }
        if count > 0 {
            substitutions.insert(parameter.slot, argument.clone());
        }
    }
    if substitutions.is_empty() {
        return None;
    }
    // An indirect call's pointer is a raw slot, not a Name node: when the body
    // calls through a parameter, the argument must itself be a function value
    // (a named function or another function binding) to substitute (ADR-737);
    // anything else refuses the inline so the real call runs.
    let mut pointer_slots = Vec::new();
    indirect_pointer_slots(value, &mut pointer_slots);
    for pointer in &pointer_slots {
        if let Some(replacement) = substitutions.get(pointer) {
            if !matches!(
                peel_parens(Some(replacement)).unwrap(),
                Expr::FnRef { .. } | Expr::Name { .. }
            ) {
                return None;
            }
        }
    }
    let substituted = substitute_parameters(value, &substitutions);
    if node_count(&substituted) > INLINE_EXPANSION_NODES * 2 {
        return None;
    }
    let mut calls = Vec::new();
    calls_in(&substituted, &mut calls);
    if calls.iter().any(|call| bodies.contains_key(call) && active.contains(call)) {
        return None;
    }
    Some(substituted)
}

fn inline_expression(expression: &Expr, bodies: &InlineBodies,
                     active: &[Cow<'static, str>]) -> Option<Expr> {
    match expression {
            Expr::Call { span, name, arguments } => {
            let mut changed = false;
            let mut new_arguments = Vec::new();
            for argument in arguments {
                match inline_expression(argument, bodies, active) {
                    Some(new) => {
                        new_arguments.push(new);
                        changed = true;
                    }
                    None => new_arguments.push(argument.clone()),
                }
            }
            if bodies.contains_key(name) && !active.contains(name) {
                if let Some(substituted) = inlined_body(name, &new_arguments, bodies, active) {
                    return Some(substituted);
                }
            }
            changed.then(|| Expr::Call {
                span: *span, name: name.clone(), arguments: new_arguments,
            })
        }
        Expr::Parens { span, inner } => inline_expression(inner, bodies, active).map(|new| {
            Expr::Parens { span: *span, inner: Box::new(new) }
        }),
        Expr::Unary { span, op, operand } => inline_expression(operand, bodies, active).map(|new| {
            Expr::Unary { span: *span, op: op.clone(), operand: Box::new(new) }
        }),
        Expr::Binary {span, op, children} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            let new_left = inline_expression(left, bodies, active);
            let new_right = inline_expression(right, bodies, active);
            if new_left.is_none() && new_right.is_none() {
                None
            } else {
                Some(Expr::Binary {span: *span,
                    op: op.clone(),
                    children: Box::new(crate::syntax::ExprPair { left: new_left.unwrap_or_else(|| (*left).clone()), right: new_right.unwrap_or_else(|| (*right).clone()) })})
            }
        }
        _ => None,
    }
}

fn inline_attribute(expression: &mut Expr, bodies: &InlineBodies,
                    active: &[Cow<'static, str>]) -> usize {
    match inline_expression(expression, bodies, active) {
        Some(new) => {
            *expression = new;
            1
        }
        None => 0,
    }
}

fn inline_statements(block: &mut Block, bodies: &InlineBodies,
                     active: &[Cow<'static, str>]) -> usize {
    let mut inlined = 0;
    for statement in &mut block.statements {
        match statement {
        Stmt::Match { scrutinee, arms, .. } => {
            inlined += inline_attribute(scrutinee, bodies, active);
            for arm in arms { inlined += inline_statements(&mut arm.body, bodies, active); }
        }
            Stmt::If { condition, then_block, else_block, .. } => {
                inlined += inline_attribute(condition, bodies, active);
                inlined += inline_statements(then_block, bodies, active);
                if let Some(otherwise) = else_block {
                    inlined += inline_statements(otherwise, bodies, active);
                }
            }
            Stmt::While { condition, body, .. } => {
                inlined += inline_attribute(condition, bodies, active);
                inlined += inline_statements(body, bodies, active);
            }
            Stmt::Block(inner) => inlined += inline_statements(inner, bodies, active),
            Stmt::For { start, end, body, .. } => {
                inlined += inline_attribute(start, bodies, active);
                inlined += inline_attribute(end, bodies, active);
                inlined += inline_statements(body, bodies, active);
            }
            Stmt::Let { value, .. } | Stmt::Assign { value, .. } | Stmt::Return { value, .. } => {
                inlined += inline_attribute(value, bodies, active);
            }
            Stmt::ExprStmt { expression, .. } => {
                inlined += inline_attribute(expression, bodies, active);
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
        }
    }
    inlined
}

/// Inline every call to a single-`return` function, substituting its arguments.
pub fn apply_pure_inlining(program: &mut Program) -> usize {
    let bodies = single_return_bodies(program);
    if bodies.is_empty() {
        return 0;
    }
    let mut inlined = 0;
    for _ in 0..INLINE_ROUNDS {
        let mut changed = 0;
        for function in &mut program.functions {
            changed += inline_statements(&mut function.body, &bodies, &[]);
        }
        if changed == 0 {
            break;
        }
        inlined += 1;
    }
    inlined
}

fn slot_of_name(expression: Option<&Expr>) -> Option<i64> {
    match peel_parens(expression).unwrap() {
        Expr::Name { slot, .. } => Some(*slot),
        _ => None,
    }
}

fn is_plus_one(statement: &Stmt) -> bool {
    let Stmt::Assign { slot, value, .. } = statement else {
        return false;
    };
    if *slot < 0 {
        return false;
    }
    let Expr::Binary {op, children, ..} = peel_parens(Some(value)).unwrap() else {
        return false;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "+" {
        return false;
    }
    let left = peel_parens(Some(left)).unwrap();
    let right = peel_parens(Some(right)).unwrap();
    let (left, right) = if matches!(right, Expr::IntLiteral { value, .. } if *value == 1) {
        (right, left)
    } else {
        (left, right)
    };
    matches!(left, Expr::IntLiteral { value, .. } if *value == 1)
        && matches!(right, Expr::Name { slot: found, .. } if *found == *slot)
}

fn scaled_odd_term(value: Option<&Expr>, slot: i64) -> Option<i128> {
    let Expr::Binary {op, children, ..} = peel_parens(value).unwrap() else {
        return None;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "*" {
        return None;
    }
    let left = peel_parens(Some(left)).unwrap();
    let right = peel_parens(Some(right)).unwrap();
    if let (Expr::Name { slot: found, .. }, Expr::IntLiteral { value, .. }) = (left, right) {
        if *found == slot && value % 2 != 0 {
            return Some(*value);
        }
    }
    if let (Expr::IntLiteral { value, .. }, Expr::Name { slot: found, .. }) = (left, right) {
        if *found == slot && value % 2 != 0 {
            return Some(*value);
        }
    }
    None
}

fn odd_step_value(value: Option<&Expr>, slot: i64) -> Option<(i128, i128)> {
    let Expr::Binary {op, children, ..} = peel_parens(value).unwrap() else {
        return None;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "+" {
        return None;
    }
    for (term, addend) in [
        (peel_parens(Some(left)).unwrap(), peel_parens(Some(right)).unwrap()),
        (peel_parens(Some(right)).unwrap(), peel_parens(Some(left)).unwrap()),
    ] {
        if let Some(multiplier) = scaled_odd_term(Some(term), slot) {
            if let Expr::IntLiteral { value, .. } = addend {
                if value % 2 != 0 {
                    return Some((multiplier, *value));
                }
            }
        }
    }
    None
}

fn halving_value(value: Option<&Expr>, slot: i64) -> bool {
    let Expr::Binary {op, children, ..} = peel_parens(value).unwrap() else {
        return false;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "/" {
        return false;
    }
    let right = peel_parens(Some(right)).unwrap();
    slot_of_name(Some(left)) == Some(slot)
        && matches!(right, Expr::IntLiteral { value, .. } if *value == 2)
}

fn fuse_odd_pair(statement: &mut Stmt) -> bool {
    let Stmt::While { countdown, body, .. } = statement else {
        return false;
    };
    if *countdown || contains_break_or_continue(body) {
        return false;
    }
    for index in 0..body.statements.len().saturating_sub(1) {
        // Borrow the pair for the shape checks; the old code deep-cloned both
        // statements for every adjacent pair before asking whether either was
        // an if/else followed by a +1 increment.
        let (branch, increment) = (&body.statements[index], &body.statements[index + 1]);
        let Stmt::If { condition, then_block, else_block, .. } = branch else {
            continue;
        };
        let Some(otherwise) = else_block else { continue };
        if !is_plus_one(increment) {
            continue;
        }
        let Stmt::Assign { name: inc_name, slot: inc_slot, value: inc_value, .. } = increment
        else {
            continue;
        };
        let increment_span = increment.span();
        let inc_value_span = inc_value.span();
        let inc_slot = *inc_slot;
        let inc_name = inc_name.clone();

        let condition = peel_parens(Some(condition)).unwrap();
        let Expr::Binary {op, children, ..} = condition else { continue };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if op != "==" && op != "!=" {
            continue;
        }
        let is_equal = op == "==";
        let zero = peel_parens(Some(right)).unwrap();
        if !matches!(zero, Expr::IntLiteral { value, .. } if *value == 0) {
            continue;
        }
        let parity = peel_parens(Some(left)).unwrap();
        let Expr::Binary {op: parity_op, children, ..} = parity
        else {
            continue;
        };
            let crate::syntax::ExprPair { left: dividend, right: modulus } = &**children;
        if parity_op != "%" {
            continue;
        }
        let modulus = peel_parens(Some(modulus)).unwrap();
        if !matches!(modulus, Expr::IntLiteral { value, .. } if *value == 2) {
            continue;
        }
        let slot = match slot_of_name(Some(dividend)) {
            Some(slot) if slot >= 0 => slot,
            _ => continue,
        };
        if then_block.statements.len() != 1 || otherwise.statements.len() != 1 {
            continue;
        }

        let mut even_side = then_block.statements[0].clone();
        let mut odd_side = otherwise.statements[0].clone();
        if !is_equal {
            std::mem::swap(&mut even_side, &mut odd_side);
        }
        let Stmt::Assign { slot: even_slot, value: even_value, .. } = &even_side else {
            continue;
        };
        if *even_slot != slot || !halving_value(Some(even_value), slot) {
            continue;
        }
        let Stmt::Assign { slot: odd_slot, name, value: odd_value, span: odd_span, .. } = &odd_side
        else {
            continue;
        };
        if *odd_slot != slot || odd_step_value(Some(odd_value), slot).is_none() {
            continue;
        }
        let fused = Stmt::Assign {
            span: *odd_span,
            name: name.clone(),
            slot,
            value: Expr::Binary {span: odd_value.span(),
                op: Op::lit("/"),
                children: Box::new(crate::syntax::ExprPair { left: odd_value.clone(), right: Expr::IntLiteral { span: zero.span(), value: 2 } })},
            index: None,

            field: None,
            temp_slot: None,
            array_size: None,
            float: false,
            elem_size: 8,
            aggregate: 0,
        };
        let counted = |level: i128| Stmt::Assign {
            span: increment_span,
            name: inc_name.clone(),
            value: Expr::Binary {span: inc_value_span,
                op: Op::lit("+"),
                children: Box::new(crate::syntax::ExprPair { left: Expr::Name {
                    span: increment_span,
                    name: inc_name.clone(),
                    slot: inc_slot,
                }, right: Expr::IntLiteral { span: increment_span, value: level } })},
            index: None,

            field: None,
            temp_slot: None,
            array_size: None,
            float: false,
            elem_size: 8,
            aggregate: 0,
            slot: inc_slot,
        };
        let Stmt::If { then_block: target_then, else_block: target_else, .. } =
            &mut body.statements[index]
        else {
            unreachable!();
        };
        if is_equal {
            target_then.statements = vec![even_side, counted(1)];
            target_else.as_mut().unwrap().statements = vec![fused, counted(2)];
        } else {
            target_then.statements = vec![fused, counted(2)];
            target_else.as_mut().unwrap().statements = vec![even_side, counted(1)];
        }
        body.statements.remove(index + 1);
        return true;
    }
    false
}

/// Fuse collatz-shaped odd steps with the halving that follows them.
pub fn apply_odd_pair_fusion(program: &mut Program) -> usize {
    fn visit(block: &mut Block) -> usize {
        let mut changed = 0;
        for statement in &mut block.statements {
            match statement {
                Stmt::While { body, .. } => {
                    changed += visit(body);
                    if fuse_odd_pair(statement) {
                        changed += 1;
                    }
                }
                Stmt::If { then_block, else_block, .. } => {
                    changed += visit(then_block);
                    if let Some(otherwise) = else_block {
                        changed += visit(otherwise);
                    }
                }
                Stmt::Block(inner) => changed += visit(inner),
                _ => {}
            }
        }
        changed
    }
    let mut changed = 0;
    for function in &mut program.functions {
        changed += visit(&mut function.body);
    }
    changed
}

fn shift_lowbit_clear(expression: &Expr, slot: i64) -> bool {
    let Expr::Binary {op, children, ..} = peel_parens(Some(expression)).unwrap() else {
        return false;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "==" {
        return false;
    }
    let left = peel_parens(Some(left)).unwrap();
    let right = peel_parens(Some(right)).unwrap();
    let target = if matches!(right, Expr::IntLiteral { value, .. } if *value == 0) {
        left
    } else if matches!(left, Expr::IntLiteral { value, .. } if *value == 0) {
        right
    } else {
        return false;
    };
    let Expr::Binary {op, children, ..} = peel_parens(Some(target)).unwrap() else {
        return false;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "&" {
        return false;
    }
    let first = peel_parens(Some(left)).unwrap();
    let second = peel_parens(Some(right)).unwrap();
    (matches!(first, Expr::Name { slot: found, .. } if *found == slot)
        && matches!(second, Expr::IntLiteral { value, .. } if *value == 1))
        || (matches!(second, Expr::Name { slot: found, .. } if *found == slot)
            && matches!(first, Expr::IntLiteral { value, .. } if *value == 1))
}

fn is_shift_loop(statement: &Stmt, slot: i64) -> bool {
    let Stmt::While { condition, body, countdown, .. } = statement else {
        return false;
    };
    if *countdown || !shift_lowbit_clear(condition, slot) || body.statements.len() != 1 {
        return false;
    }
    let Stmt::Assign { slot: found, value, index: None, temp_slot: None, .. } =
        &body.statements[0] else {
        return false;
    };
    if *found != slot {
        return false;
    }
    let Expr::Binary {op, children, ..} = peel_parens(Some(value)).unwrap() else {
        return false;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != ">>" {
        return false;
    }
    slot_of_name(Some(left)) == Some(slot)
        && matches!(peel_parens(Some(right)).unwrap(), Expr::IntLiteral { value, .. } if *value == 1)
}

fn zero_comparison(expression: &Expr, slot: i64, op: &str) -> bool {
    let Expr::Binary {op: found, children, ..} = peel_parens(Some(expression)).unwrap() else {
        return false;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if found != op {
        return false;
    }
    let left = peel_parens(Some(left)).unwrap();
    let right = peel_parens(Some(right)).unwrap();
    (matches!(left, Expr::Name { slot: found, .. } if *found == slot)
        && matches!(right, Expr::IntLiteral { value, .. } if *value == 0))
        || (matches!(right, Expr::Name { slot: found, .. } if *found == slot)
            && matches!(left, Expr::IntLiteral { value, .. } if *value == 0))
}

fn count_break(statements: &[Stmt]) -> usize {
    statements.iter().map(|statement| match statement {
        Stmt::Break { .. } => 1,
        Stmt::If { then_block, else_block, .. } => {
            count_break(&then_block.statements)
                + else_block.as_ref().map_or(0, |block| count_break(&block.statements))
        }
        Stmt::While { body, .. } | Stmt::Block(body) => count_break(&body.statements),
        _ => 0,
    }).sum()
}

fn count_continue_return(statements: &[Stmt]) -> usize {
    statements.iter().map(|statement| match statement {
        Stmt::Continue { .. } | Stmt::Return { .. } => 1,
        Stmt::If { then_block, else_block, .. } => {
            count_continue_return(&then_block.statements)
                + else_block.as_ref().map_or(0, |block| count_continue_return(&block.statements))
        }
        Stmt::While { body, .. } | Stmt::Block(body) => count_continue_return(&body.statements),
        _ => 0,
    }).sum()
}

/// Rotate a guarded bottom-test loop so its redundant condition re-test disappears.
pub fn apply_bottom_test_rotation(program: &mut Program) -> usize {
    /// Read-only decision: the counter a counted shift loop can rotate, if any.
    fn rotation_slot(statements: &[Stmt], index: usize) -> Option<i64> {
        let Stmt::While { condition, body, countdown: false, .. } = &statements[index] else {
            return None;
        };
        let Expr::Binary {op, children, ..} = peel_parens(Some(condition)).unwrap() else {
            return None;
        };
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
        if op != "!=" { return None; }
        let left = peel_parens(Some(left)).unwrap();
        let right = peel_parens(Some(right)).unwrap();
        let slot = if let (Expr::Name { slot, .. }, Expr::IntLiteral { value, .. }) = (left, right) {
            if *value == 0 { *slot } else { return None; }
        } else if let (Expr::IntLiteral { value, .. }, Expr::Name { slot, .. }) = (left, right) {
            if *value == 0 { *slot } else { return None; }
        } else {
            return None;
        };
        if !is_shift_loop(&statements[index - 1], slot)
            || body.statements.len() < 3
            || !is_shift_loop(body.statements.last().unwrap(), slot)
        {
            return None;
        }
        let prefix = &body.statements[..body.statements.len() - 1];
        let guards = prefix.iter().enumerate().filter(|(_, statement)| {
            if let Stmt::If { condition, then_block, else_block, .. } = statement {
                zero_comparison(condition, slot, "==")
                    && else_block.is_none()
                    && then_block.statements.len() == 1
                    && matches!(then_block.statements[0], Stmt::Break { .. })
            } else {
                false
            }
        }).count();
        if guards != 1 || count_continue_return(prefix) > 0
            || count_break(&body.statements) != 1
        {
            return None;
        }
        Some(slot)
    }

    let mut rotated = 0;
    for function in &mut program.functions {
        let statements = &mut function.body.statements;
        let mut index = 1;
        while index < statements.len() {
            if !matches!(&statements[index], Stmt::While { countdown: false, .. }) {
                index += 1;
                continue;
            }
            // The old code deep-cloned every while before the shape checks;
            // the decision above only borrows, so a no-op loop costs no copy.
            if rotation_slot(statements, index).is_none() {
                index += 1;
                continue;
            }
            let span = statements[index].span();
            let Stmt::While { body, .. } = &statements[index] else { unreachable!() };
            let trailing = body.statements.last().unwrap().clone();
            let mut new_body = vec![trailing];
            new_body.extend_from_slice(&body.statements[..body.statements.len() - 1]);
            if let Stmt::While { body: target_body, condition: target_condition, .. } =
                &mut statements[index]
            {
                target_body.statements = new_body;
                *target_condition = Expr::IntLiteral { span, value: 1 };
            }
            statements.remove(index - 1);
            rotated += 1;
        }
    }
    rotated
}

fn linear_product(expression: &Expr, slot: i64) -> Option<i128> {
    let Expr::Binary {op, children, ..} = peel_parens(Some(expression)).unwrap() else {
        return None;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    if op != "*" {
        return None;
    }
    let left = peel_parens(Some(left)).unwrap();
    let right = peel_parens(Some(right)).unwrap();
    if let (Expr::Name { slot: found, .. }, Expr::IntLiteral { value, .. }) = (left, right) {
        if *found == slot {
            return Some(*value);
        }
    }
    if let (Expr::IntLiteral { value, .. }, Expr::Name { slot: found, .. }) = (left, right) {
        if *found == slot {
            return Some(*value);
        }
    }
    None
}

fn linear_in_index(expression: &Expr, slot: i64) -> Option<(i128, i128)> {
    let value = peel_parens(Some(expression)).unwrap();
    let Expr::Binary {op, children, ..} = value else {
        return None;
    };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    let left = peel_parens(Some(left)).unwrap();
    let right = peel_parens(Some(right)).unwrap();
    if op == "+" {
        if let Expr::IntLiteral { value, .. } = right {
            if let Some(multiplier) = linear_product(left, slot) {
                return Some((multiplier, *value));
            }
        }
        if let Expr::IntLiteral { value, .. } = left {
            if let Some(multiplier) = linear_product(right, slot) {
                return Some((multiplier, *value));
            }
        }
    }
    if op == "*" {
        if let Some(multiplier) = linear_product(value, slot) {
            return Some((multiplier, 0));
        }
    }
    None
}

type LinearReplacements = SmallMap<(i128, i128), i64>;

fn rewrite_linear(expression: &Expr, slot: i64, replacements: &LinearReplacements)
    -> (Expr, usize) {
    if let Expr::Parens { span, inner } = expression {
        let (new_inner, count) = rewrite_linear(inner, slot, replacements);
        return (Expr::Parens { span: *span, inner: Box::new(new_inner) }, count);
    }
    if let Some(term) = linear_in_index(expression, slot) {
        if let Some(induction_slot) = replacements.get(&term) {
            return (Expr::Name {
                span: expression.span(),
                name: Cow::Borrowed("__induction"),
                slot: *induction_slot,
            }, 1);
        }
    }
    match expression {
            Expr::Binary {span, op, children} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
            let (new_left, first) = rewrite_linear(left, slot, replacements);
            let (new_right, second) = rewrite_linear(right, slot, replacements);
            if first + second > 0 {
                (Expr::Binary {span: *span,
                    op: op.clone(),
                    children: Box::new(crate::syntax::ExprPair { left: new_left, right: new_right })}, first + second)
            } else {
                (expression.clone(), 0)
            }
        }
        Expr::Unary { span, op, operand } => {
            let (new_operand, count) = rewrite_linear(operand, slot, replacements);
            if count > 0 {
                (Expr::Unary { span: *span, op: op.clone(), operand: Box::new(new_operand) }, count)
            } else {
                (expression.clone(), 0)
            }
        }
        Expr::Call { span, name, arguments } => {
            let mut new_arguments = Vec::new();
            let mut total = 0;
            for argument in arguments {
                let (new_argument, count) = rewrite_linear(argument, slot, replacements);
                new_arguments.push(new_argument);
                total += count;
            }
            if total > 0 {
                (Expr::Call { span: *span, name: name.clone(), arguments: new_arguments }, total)
            } else {
                (expression.clone(), 0)
            }
        }
        Expr::Index { span, operand, index, slot: base, size, float, width, slice, slice_all } => {
            let (new_operand, first) = rewrite_linear(operand, slot, replacements);
            let (new_index, second) = rewrite_linear(index, slot, replacements);
            if first + second > 0 {
                (Expr::Index {
                    span: *span, operand: Box::new(new_operand), index: Box::new(new_index),
                    slot: *base, size: *size, float: *float, width: *width, slice: *slice, slice_all: *slice_all,
                }, first + second)
            } else {
                (expression.clone(), 0)
            }
        }
        other => (other.clone(), 0),
    }
}

fn collect_linear(expression: &Expr, slot: i64, found: &mut Vec<(i128, i128)>) {
    if let Some(term) = linear_in_index(expression, slot) {
        found.push(term);
        return;
    }
    match expression {
            Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
            collect_linear(inner, slot, found);
        }
        Expr::Binary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            collect_linear(left, slot, found);
            collect_linear(right, slot, found);
        }
        Expr::Index { operand: left, index: right, .. } => {
            collect_linear(left, slot, found);
            collect_linear(right, slot, found);
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            for argument in arguments {
                collect_linear(argument, slot, found);
            }
        }
        Expr::ArrayFill { value, .. } => collect_linear(value, slot, found),
        _ => {}
    }
}

fn statement_expression(statement: &Stmt) -> Option<&Expr> {
    match statement {
        Stmt::Let { value, .. } | Stmt::Assign { value, .. } | Stmt::ExprStmt { expression: value, .. }
        | Stmt::If { condition: value, .. } => Some(value),
        _ => None,
    }
}

fn strength_reduction_plan(statement: &Stmt) -> Option<(i64, Vec<(i128, i128)>)> {
    let Stmt::While { condition, body, .. } = statement else {
        return None;
    };
    let Expr::Binary {op, children, ..} = peel_parens(Some(condition)).unwrap() else {
        return None;
    };
        let crate::syntax::ExprPair { left: left, .. } = &**children;
    if op != "<" {
        return None;
    }
    let Expr::Name { slot: index_slot, .. } = peel_parens(Some(left)).unwrap() else {
        return None;
    };
    if body.statements.len() < 2 || contains_break_or_continue(body) {
        return None;
    }
    let last = body.statements.last().unwrap();
    let Stmt::Assign { slot: found, value, .. } = last else {
        return None;
    };
    if *found != *index_slot {
        return None;
    }
    let Expr::Binary {op, children, ..} = peel_parens(Some(value)).unwrap() else {
        return None;
    };
        let crate::syntax::ExprPair { right: right, .. } = &**children;
    if op != "+" {
        return None;
    }
    if !matches!(peel_parens(Some(right)).unwrap(), Expr::IntLiteral { value, .. } if *value == 1) {
        return None;
    }
    // A second write to the counter would desynchronise every running product.
    if writes_slot(&body.statements[..body.statements.len() - 1], *index_slot) {
        return None;
    }
    let mut terms = Vec::new();
    for inner in &body.statements[..body.statements.len() - 1] {
        if matches!(inner, Stmt::If { .. }) {
            return None;
        }
        if let Some(expression) = statement_expression(inner) {
            collect_linear(expression, *index_slot, &mut terms);
        }
    }
    if terms.is_empty() {
        return None;
    }
    terms.sort_unstable();
    terms.dedup();
    Some((*index_slot, terms))
}

/// The literal a counter holds after `preceding` runs, when its last write there is a
/// scalar literal assignment; statements that never write the slot are skipped.
fn entry_constant(preceding: &[Stmt], slot: i64) -> Option<i128> {
    for statement in preceding.iter().rev() {
        match statement {
            Stmt::Let { slot: found, value, .. }
            | Stmt::Assign { slot: found, value, index: None, .. } if *found == slot => {
                return constant(Some(value));
            }
            Stmt::Block(_) => return None,
            other if writes_slot(std::slice::from_ref(other), slot) => return None,
            _ => {}
        }
    }
    None
}

fn induction_block(block: &mut Block, next_slot: &mut usize) -> usize {
    let mut changed = 0;
    let mut output = Vec::new();
    for statement in std::mem::take(&mut block.statements) {
        let plan = if matches!(statement, Stmt::While { .. }) {
            strength_reduction_plan(&statement)
        } else {
            None
        };
        if let Some((index_slot, terms)) = plan {
            // The running product starts at `multiplier * i + offset` for the counter's
            // value at loop entry: a literal when the statement just before sets it,
            // else the expression itself, evaluated once before the loop (ADR-223).
            let start = entry_constant(&output, index_slot);
            let counter = |span| Expr::Name {
                span, name: Cow::Borrowed("__induction_counter"), slot: index_slot,
            };
            let mut initializers = Vec::new();
            let mut increments = Vec::new();
            let mut replacements = LinearReplacements::new();
            for (multiplier, offset) in terms {
                let slot = *next_slot as i64;
                *next_slot += 1;
                let name: Cow<'static, str> = Cow::Owned(format!("__induction_{}", slot));
                replacements.insert((multiplier, offset), slot);
                initializers.push(Stmt::Let {
                    span: statement.span(), name: name.clone(), mutable: true,
                    type_name: "i64".to_string(),
                    value: match start {
                        Some(first) => Expr::IntLiteral {
                            span: statement.span(), value: wrap(multiplier * first + offset),
                        },
                        None => Expr::Binary {
                            span: statement.span(),
                            op: Op::lit("+"),
                            children: Box::new(crate::syntax::ExprPair {
                                left: Expr::Binary {
                                    span: statement.span(), op: Op::lit("*"),
                                    children: Box::new(crate::syntax::ExprPair {
                                        left: counter(statement.span()),
                                        right: Expr::IntLiteral {
                                            span: statement.span(), value: multiplier,
                                        },
                                    }),
                                },
                                right: Expr::IntLiteral {
                                    span: statement.span(), value: offset,
                                },
                            }),
                        },
                    },
                    slot, array_size: None,
                });
                increments.push(Stmt::Assign {
                    span: statement.span(), name, slot,
                    value: Expr::Binary {span: statement.span(),
                        op: Op::lit("+"),
                        children: Box::new(crate::syntax::ExprPair { left: Expr::Name {
                            span: statement.span(),
                            name: Cow::Owned(format!("__induction_{}", slot)), slot,
                        }, right: Expr::IntLiteral {
                            span: statement.span(), value: multiplier,
                        } })},
                    index: None, field: None, temp_slot: None, array_size: None, float: false, elem_size: 8, aggregate: 0,
                });
            }
            let mut rewritten = Vec::new();
            let Stmt::While { ref body, .. } = statement else { unreachable!() };
            for inner in &body.statements[..body.statements.len() - 1] {
                match inner {
                    Stmt::Let { value, .. } | Stmt::Assign { value, .. } => {
                        let (new_value, _) = rewrite_linear(value, index_slot, &replacements);
                        let mut copy = inner.clone();
                        if let Stmt::Let { value, .. } | Stmt::Assign { value, .. } = &mut copy {
                            *value = new_value;
                        }
                        rewritten.push(copy);
                    }
                    Stmt::ExprStmt { expression, .. } => {
                        let (new_expression, _) =
                            rewrite_linear(expression, index_slot, &replacements);
                        rewritten.push(Stmt::ExprStmt {
                            span: inner.span(), expression: new_expression,
                        });
                    }
                    other => rewritten.push(other.clone()),
                }
            }
            // The running-product updates go before the counter step so the loop body
            // still ends with `i = i + 1`; the later body-duplication stage copies the
            // whole body, updates included, and so keeps the product correct.
            rewritten.extend(increments);
            rewritten.push(body.statements.last().unwrap().clone());
            let mut new_statement = statement;
            if let Stmt::While { body: target, .. } = &mut new_statement {
                target.statements = rewritten;
            }
            output.extend(initializers);
            output.push(new_statement);
            changed += 1;
            continue;
        }
        output.push(statement);
    }
    block.statements = output;
    for statement in &mut block.statements {
        match statement {
            Stmt::If { then_block, else_block, .. } => {
                changed += induction_block(then_block, next_slot);
                if let Some(otherwise) = else_block {
                    changed += induction_block(otherwise, next_slot);
                }
            }
            Stmt::While { body, .. } | Stmt::Block(body) => {
                changed += induction_block(body, next_slot);
            }
            _ => {}
        }
    }
    changed
}

/// Slots written anywhere in a block, including nested loops and branches.
fn written_slots(block: &Block, found: &mut SlotSet) {
    for statement in &block.statements {
        match statement {
            Stmt::Let { slot, .. } | Stmt::Assign { slot, .. } => {
                found.insert(*slot);
            }
            Stmt::If { then_block, else_block, .. } => {
                written_slots(then_block, found);
                if let Some(otherwise) = else_block {
                    written_slots(otherwise, found);
                }
            }
            Stmt::While { body, .. } | Stmt::Block(body) => written_slots(body, found),
            Stmt::For { body, .. } => written_slots(body, found),
            _ => {}
        }
    }
}

/// True when an expression is pure arithmetic over values the loop cannot change.
///
/// `*`, `+`, `-`, `&`, `|`, `^` and unary negation wrap on overflow and never trap,
/// and a shift with a literal count in range is safe too; calls, indexes (the memory
/// they read can change) and variable shifts are refused.
fn loop_invariant(expression: &Expr, written: &SlotSet) -> bool {
    match peel_parens(Some(expression)).unwrap() {
        Expr::IntLiteral { .. } => true,
        Expr::Name { slot, .. } => !written.contains(slot),
        Expr::Unary { operand, .. } => loop_invariant(operand, written),
        Expr::Binary {op, children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            if matches!(op.as_str(), "+" | "-" | "*" | "&" | "|" | "^") {
                loop_invariant(left, written) && loop_invariant(right, written)
            } else if matches!(op.as_str(), "<<" | ">>") {
                loop_invariant(left, written)
                    && matches!(peel_parens(Some(right)).unwrap(),
                                Expr::IntLiteral { value, .. } if (0..=63).contains(value))
            } else {
                false
            }
        }
        _ => false,
    }
}

fn mentions_name(expression: &Expr) -> bool {
    match peel_parens(Some(expression)).unwrap() {
        Expr::Name { .. } => true,
        Expr::Unary { operand, .. } => mentions_name(operand),
        Expr::Binary {children, ..} => { let crate::syntax::ExprPair { left: left, right: right } = &**children; mentions_name(left) || mentions_name(right) },
        _ => false,
    }
}

fn same_expression(left: &Expr, right: &Expr) -> bool {
    match (peel_parens(Some(left)).unwrap(), peel_parens(Some(right)).unwrap()) {
        (Expr::IntLiteral { value: a, .. }, Expr::IntLiteral { value: b, .. }) => a == b,
        (Expr::StrLiteral { text: a, .. }, Expr::StrLiteral { text: b, .. }) => a == b,
        (Expr::Name { slot: a, .. }, Expr::Name { slot: b, .. }) => a == b,
        (Expr::Unary { op: a, operand: x, .. }, Expr::Unary { op: b, operand: y, .. }) => {
            a == b && same_expression(x, y)
        }
        (Expr::Binary { op: a, children: children_a, .. },
         Expr::Binary { op: b, children: children_b, .. }) => {
            let crate::syntax::ExprPair { left: x, right: p } = &**children_a;
            let crate::syntax::ExprPair { left: y, right: q } = &**children_b;
            a == b && same_expression(x, y) && same_expression(p, q)
        }
        (Expr::Index { operand: x, index: p, .. }, Expr::Index { operand: y, index: q, .. }) => {
            same_expression(x, y) && same_expression(p, q)
        }
        (Expr::Call { name: a, arguments: x, .. }, Expr::Call { name: b, arguments: y, .. }) => {
            a == b && x.len() == y.len()
                && x.iter().zip(y).all(|(p, q)| same_expression(p, q))
        }
        (Expr::ArrayLiteral { elements: x, .. }, Expr::ArrayLiteral { elements: y, .. }) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_expression(p, q))
        }
        (Expr::ArrayFill { value: x, count: a, .. }, Expr::ArrayFill { value: y, count: b, .. }) => {
            a == b && same_expression(x, y)
        }
        _ => false,
    }
}

/// Collect invariant multiplications, preferring the largest subtree, never descending
/// into a call, a branch or a nested loop.
fn collect_invariant_products(expression: &Expr, written: &SlotSet, found: &mut Vec<Expr>) {
    let peeled = peel_parens(Some(expression)).unwrap();
    if let Expr::Binary { op, .. } = peeled {
        if op == "*" && loop_invariant(peeled, written) && mentions_name(peeled) {
            if !found.iter().any(|existing| same_expression(existing, peeled)) {
                found.push(peeled.clone());
            }
            return;
        }
    }
    match peeled {
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            collect_invariant_products(left, written, found);
            collect_invariant_products(right, written, found);
        }
        Expr::Unary { operand, .. } => collect_invariant_products(operand, written, found),
        Expr::Index { index, .. } => collect_invariant_products(index, written, found),
        _ => {}
    }
}

fn replace_matching(expression: &mut Expr, target: &Expr, name: &str, slot: i64) -> usize {
    if same_expression(expression, target) {
        *expression = Expr::Name { span: expression.span(), name: Cow::Owned(name.to_string()), slot };
        return 1;
    }
    match expression {
            Expr::Parens { inner, .. } | Expr::Unary { operand: inner, .. } => {
            replace_matching(inner, target, name, slot)
        }
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &mut **children;
            replace_matching(left, target, name, slot)
                + replace_matching(right, target, name, slot)
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            arguments.iter_mut()
                .map(|argument| replace_matching(argument, target, name, slot))
                .sum()
        }
        Expr::ArrayFill { value, .. } => replace_matching(value, target, name, slot),
        Expr::Index { index, .. } => replace_matching(index, target, name, slot),
        _ => 0,
    }
}
fn hoist_loop(body: &mut Block, condition: &mut Expr, span: Span, slots: &mut usize)
    -> Vec<Stmt> {
    let mut written = SlotSet::new();
    written_slots(body, &mut written);
    let mut candidates = Vec::new();
    collect_invariant_products(condition, &written, &mut candidates);
    for statement in &body.statements {
        if let Stmt::Let { value, .. } | Stmt::Assign { value, index: None, .. } = statement {
            collect_invariant_products(value, &written, &mut candidates);
        }
    }
    let mut lets = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let slot = *slots as i64;
        *slots += 1;
        let name = Cow::Owned(format!("__invariant_{}", slot));
        replace_matching(condition, &candidate, &name, slot);
        for statement in &mut body.statements {
            if let Stmt::Let { value, .. } | Stmt::Assign { value, index: None, .. } = statement {
                replace_matching(value, &candidate, &name, slot);
            }
        }
        lets.push(Stmt::Let {
            span,
            name,
            mutable: false,
            value: candidate,
            slot,
            array_size: None,
            type_name: "i64".to_string(),
        });
    }
    lets
}

/// Hoist pure, loop-invariant multiplications out of a counted or unbounded loop body.
///
/// An index expression such as `a[y * n + k]` recomputes `y * n` on every iteration even
/// though `y` and `n` cannot change inside the loop. Each distinct invariant product is
/// computed once into a fresh local placed before the loop and every occurrence reads it.
/// Products that mention a written slot (including the loop counter), calls, indexes and
/// divisions are refused, so the rewrite only removes recomputation of pure wrapping
/// arithmetic and can never move a trap or a side effect.
/// Whether the subtree contains any loop hoisting could visit.
///
/// 'hoist_block' only calls 'hoist_loop' for a Stmt::While; without one it
/// moves every statement through a fresh Vec and returns zero. The scan
/// borrows, short-circuits at the first loop, and allocates nothing.
fn block_has_while(block: &Block) -> bool {
    block.statements.iter().any(|statement| match statement {
        Stmt::While { .. } => true,
        Stmt::If { then_block, else_block, .. } => {
            block_has_while(then_block)
                || else_block.as_deref().map_or(false, block_has_while)
        }
        Stmt::Block(inner) => block_has_while(inner),
        Stmt::For { body, .. } => block_has_while(body),
        _ => false,
    })
}

pub fn apply_loop_invariant_hoisting(program: &mut Program) -> usize {
    let mut hoisted = 0;
    for function in &mut program.functions {
        // collect_invariant_products only accepts a Binary with op "*";
        // without a multiplication anywhere in the function there is no
        // candidate to hoist, and the pass would only rebuild statement lists.
        if !block_has_while(&function.body) || !block_has_multiply(&function.body) {
            continue;
        }
        hoisted += hoist_block(&mut function.body, &mut function.slots);
    }
    hoisted
}

fn hoist_block(block: &mut Block, slots: &mut usize) -> usize {
    let mut hoisted = 0;
    let mut rebuilt = Vec::with_capacity(block.statements.len());
    for mut statement in std::mem::take(&mut block.statements) {
        match &mut statement {
            Stmt::While { condition, body, span, .. } => {
                let lets = hoist_loop(body, condition, *span, slots);
                hoisted += lets.len();
                rebuilt.extend(lets);
                hoisted += hoist_block(body, slots);
            }
            Stmt::If { then_block, else_block, .. } => {
                hoisted += hoist_block(then_block, slots);
                if let Some(otherwise) = else_block {
                    hoisted += hoist_block(otherwise, slots);
                }
            }
            Stmt::Block(inner) => hoisted += hoist_block(inner, slots),
            _ => {}
        }
        rebuilt.push(statement);
    }
    block.statements = rebuilt;
    hoisted
}

/// Match `k * m`, `k * m + A` or `A + k * m` where k is the loop counter and both m
/// and A are loop-invariant, as the scale and offset of a running product.
fn scale_term(expression: &Expr, counter: i64, written: &SlotSet)
    -> Option<(Expr, Expr)> {
    let peeled = peel_parens(Some(expression)).unwrap();
    let Expr::Binary {op, children, ..} = peeled else { return None };
        let crate::syntax::ExprPair { left: left, right: right } = &**children;
    let is_counter = |expr: &Expr| {
        matches!(peel_parens(Some(expr)).unwrap(), Expr::Name { slot, .. } if *slot == counter)
    };
    let usable_scale = |expr: &Expr| {
        loop_invariant(expr, written) && mentions_name(expr)
    };
    if op == "*" {
        if is_counter(left) && usable_scale(right) {
            return Some((peel_parens(Some(right)).unwrap().clone(),
                         Expr::IntLiteral { span: peeled.span(), value: 0 }));
        }
        if is_counter(right) && usable_scale(left) {
            return Some((peel_parens(Some(left)).unwrap().clone(),
                         Expr::IntLiteral { span: peeled.span(), value: 0 }));
        }
        return None;
    }
    if op != "+" {
        return None;
    }
    for (product, other) in [(left, right), (right, left)] {
        if let Some((scale, offset)) = scale_term(product, counter, written) {
            let offset_is_zero = matches!(&offset, Expr::IntLiteral { value, .. } if *value == 0);
            if offset_is_zero && loop_invariant(other, written) && mentions_name(other) {
                return Some((scale, peel_parens(Some(other)).unwrap().clone()));
            }
        }
    }
    None
}

fn collect_scale_terms(expression: &Expr, counter: i64, written: &SlotSet,
                       found: &mut Vec<Expr>) {
    let peeled = peel_parens(Some(expression)).unwrap();
    if scale_term(peeled, counter, written).is_some() {
        if !found.iter().any(|existing| same_expression(existing, peeled)) {
            found.push(peeled.clone());
        }
        return;
    }
    match peeled {
        Expr::Binary {children, ..} => {
            let crate::syntax::ExprPair { left: left, right: right } = &**children;
            collect_scale_terms(left, counter, written, found);
            collect_scale_terms(right, counter, written, found);
        }
        Expr::Unary { operand, .. } => collect_scale_terms(operand, counter, written, found),
        Expr::Index { index, .. } => collect_scale_terms(index, counter, written, found),
        _ => {}
    }
}

/// Replace `k * m`-shaped index terms with a running local incremented by m each step.
///
/// A loop whose body ends in `k = k + 1`, with no other write to `k` and no break or
/// continue, keeps `k * m + A` and its additive mirror in a fresh local that starts at
/// the term's value on entry and gains `m` per iteration, so a dynamic index multiply
/// and its offset add leave the loop while both values stay exact modulo 2^64. Only
/// products whose scale mentions a loop-invariant name are taken, so the literal-scale
/// case stays with `apply_induction_strength_reduction`, and an offset or scale that the
/// body writes, or that touches memory through an index, refuses the term.
fn scale_induction_block(block: &mut Block, next_slot: &mut usize) -> usize {
    let mut changed = 0;
    let mut rebuilt = Vec::with_capacity(block.statements.len());
    for mut statement in std::mem::take(&mut block.statements) {
        let plan = if matches!(statement, Stmt::While { .. }) {
            scale_induction_plan(&statement)
        } else {
            None
        };
        let Some((counter, terms)) = plan else {
            rebuilt.push(statement);
            continue;
        };
        let mut written = SlotSet::new();
        let Stmt::While { body, span, .. } = &statement else { unreachable!() };
        written_slots(body, &mut written);
        let mut initializers = Vec::new();
        let mut increments = Vec::new();
        let mut rewritten_body = body.clone();
        for term in terms {
            let Some((scale, _)) = scale_term(&term, counter, &written) else { continue };
            let slot = *next_slot as i64;
            *next_slot += 1;
            let name: Cow<'static, str> = Cow::Owned(format!("__induction_{}", slot));
            for inner in &mut rewritten_body.statements {
                if let Stmt::Let { value, .. } | Stmt::Assign { value, index: None, .. } = inner {
                    replace_matching(value, &term, &name, slot);
                }
            }
            let value_span = term.span();
            initializers.push(Stmt::Let {
                span: *span,
                name: name.clone(),
                mutable: true,
                value: term,
                slot,
                array_size: None,
                type_name: "i64".to_string(),
            });
            increments.push(Stmt::Assign {
                span: *span,
                name: name.clone(),
                slot,
                value: Expr::Binary {span: value_span,
                    op: Op::lit("+"),
                    children: Box::new(crate::syntax::ExprPair { left: Expr::Name { span: value_span, name, slot }, right: scale })},
                index: None,

                field: None,
                temp_slot: None,
                array_size: None,
                float: false,
                elem_size: 8,
                aggregate: 0,
            });
        }
        if initializers.is_empty() {
            rebuilt.push(statement);
            continue;
        }
        if let Stmt::While { body: target, .. } = &mut statement {
            *target = rewritten_body;
            let last = target.statements.pop().unwrap();
            target.statements.extend(increments);
            target.statements.push(last);
        }
        rebuilt.extend(initializers);
        rebuilt.push(statement);
        changed += 1;
    }
    block.statements = rebuilt;
    for statement in &mut block.statements {
        match statement {
            Stmt::If { then_block, else_block, .. } => {
                changed += scale_induction_block(then_block, next_slot);
                if let Some(otherwise) = else_block {
                    changed += scale_induction_block(otherwise, next_slot);
                }
            }
            Stmt::While { body, .. } | Stmt::Block(body) => {
                changed += scale_induction_block(body, next_slot);
            }
            _ => {}
        }
    }
    changed
}

/// The counter and the scale terms a loop can keep in running locals, if any.
fn scale_induction_plan(statement: &Stmt) -> Option<(i64, Vec<Expr>)> {
    let Stmt::While { condition, body, .. } = statement else { return None };
    let Expr::Binary {op, children, ..} = peel_parens(Some(condition)).unwrap() else {
        return None;
    };
        let crate::syntax::ExprPair { left: left, .. } = &**children;
    if op != "<" {
        return None;
    }
    let Expr::Name { slot: counter, .. } = peel_parens(Some(left)).unwrap() else {
        return None;
    };
    let counter = *counter;
    if body.statements.is_empty() || contains_break_or_continue(body) {
        return None;
    }
    let last = body.statements.last().unwrap();
    if !matches!(counter_step(last, counter), Some(Step::Add(1))) {
        return None;
    }
    if writes_slot(&body.statements[..body.statements.len() - 1], counter) {
        return None;
    }
    let mut written = SlotSet::new();
    written_slots(body, &mut written);
    let mut found = Vec::new();
    for inner in &body.statements[..body.statements.len() - 1] {
        if let Stmt::Let { value, .. } | Stmt::Assign { value, index: None, .. } = inner {
            collect_scale_terms(value, counter, &written, &mut found);
        }
    }
    if found.is_empty() {
        None
    } else {
        Some((counter, found))
    }
}

/// Whether a multiplication appears anywhere in an expression tree.
///
/// Both induction plans bottom out at a '*' (a literal-scale product in
/// 'linear_product', or a named-scale product in 'scale_term'), so a tree
/// with no multiplication can never produce a plan. The scan borrows and
/// short-circuits; it allocates nothing and stops at the first product.
fn expression_has_multiply(expression: &Expr) -> bool {
    match expression {
        Expr::Field { operand, .. } => expression_has_multiply(operand),
        Expr::StructLiteral { arguments, .. } | Expr::EnumLiteral { arguments, .. } =>
            arguments.iter().any(|argument| expression_has_multiply(argument)),
            Expr::Binary {op, children, ..} => {
                let crate::syntax::ExprPair { left: left, right: right } = &**children;
            op == "*" || expression_has_multiply(left) || expression_has_multiply(right)
        }
        Expr::Unary { operand, .. } | Expr::Parens { inner: operand, .. } => {
            expression_has_multiply(operand)
        }
        Expr::Call { arguments, .. } | Expr::ArrayLiteral { elements: arguments, .. } => {
            arguments.iter().any(expression_has_multiply)
        }
        Expr::ArrayFill { value, .. } => expression_has_multiply(value),
        Expr::Index { operand, index, .. } => {
            expression_has_multiply(operand) || expression_has_multiply(index)
        }
        Expr::FBinary { op, children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            op == "*" || expression_has_multiply(left) || expression_has_multiply(right)
        }
        Expr::Cast { inner, .. } => expression_has_multiply(inner),
        Expr::Try { inner, .. } => expression_has_multiply(inner),
        Expr::FnRef { .. } => false,
        Expr::IndirectCall { arguments, .. } => {
            arguments.iter().any(|argument| expression_has_multiply(argument))
        }
        Expr::IntLiteral { .. } | Expr::StrLiteral { .. } | Expr::Name { .. }
        | Expr::FLit { .. } => false,
    }
}

fn statement_has_multiply(statement: &Stmt) -> bool {
    match statement {
        Stmt::Match { scrutinee, arms, .. } => {
            expression_has_multiply(scrutinee)
                || arms.iter().any(|arm| block_has_multiply(&arm.body))
        }
        Stmt::Let { value, .. }
        | Stmt::Assign { value, .. }
        | Stmt::Return { value, .. }
        | Stmt::ExprStmt { expression: value, .. }
        | Stmt::If { condition: value, .. }
        | Stmt::While { condition: value, .. } => {
            expression_has_multiply(value)
                || match statement {
                    Stmt::If { then_block, else_block, .. } => {
                        block_has_multiply(then_block)
                            || else_block.as_deref().map_or(false, block_has_multiply)
                    }
                    Stmt::While { body, .. } => block_has_multiply(body),
                    _ => false,
                }
        }
        Stmt::For { start, end, body, .. } => {
            expression_has_multiply(start)
                || expression_has_multiply(end)
                || block_has_multiply(body)
        }
        Stmt::Block(block) => block_has_multiply(block),
        Stmt::Break { .. } | Stmt::Continue { .. } => false,
    }
}

fn block_has_multiply(block: &Block) -> bool {
    block.statements.iter().any(statement_has_multiply)
}

/// Keep linear functions of a counted index in one incremented local each.
pub fn apply_induction_strength_reduction(program: &mut Program) -> usize {
    let mut changed = 0;
    for function in &mut program.functions {
        // Without a multiplication neither plan can fire, and both passes would
        // only rebuild the statement lists and recurse for no change at all.
        // This is a strict over-approximation: a product outside any plan just
        // sends the function down the original path.
        if !block_has_multiply(&function.body) {
            continue;
        }
        changed += induction_block(&mut function.body, &mut function.slots);
        changed += scale_induction_block(&mut function.body, &mut function.slots);
    }
    changed
}

fn rewrite_continues(block: &mut Block, name: &str, slot: i64) {
    for statement in &mut block.statements {
        match statement {
            Stmt::Continue { span } => {
                let mut replacement = Block {
                    span: *span,
                    statements: vec![increment(name, slot, *span)],
                };
                replacement.statements.push(statement.clone());
                *statement = Stmt::Block(replacement);
            }
            Stmt::If { then_block, else_block, .. } => {
                rewrite_continues(then_block, name, slot);
                if let Some(otherwise) = else_block {
                    rewrite_continues(otherwise, name, slot);
                }
            }
            Stmt::While { .. } => {}
            Stmt::Block(inner) => rewrite_continues(inner, name, slot),
            _ => {}
        }
    }
}

/// The element-index kind of one array access, relative to the pair's
/// induction variable: the plain `i` of the first lane or the `i + 1` of
/// the second. Any other index shape refuses the pair.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LaneKind {
    Plain,
    Stepped,
}

/// Whether one expression reads exactly the plain induction read `i`.
fn is_plain_lane(expression: &Expr, i_slot: i64) -> bool {
    matches!(peel_parens(Some(expression)).unwrap(),
        Expr::Name { slot, .. } if *slot == i_slot)
}

/// Whether one expression reads exactly the stepped induction read `i + 1`.
fn is_stepped_lane(expression: &Expr, i_slot: i64) -> bool {
    let crate::syntax::ExprPair { left, right } = match
        peel_parens(Some(expression)).unwrap()
    {
        Expr::Binary { op, children, .. } if op.as_str() == "+" => &**children,
        _ => return false,
    };
    is_plain_lane(left, i_slot)
        && matches!(peel_parens(Some(right)).unwrap(),
            Expr::IntLiteral { value: 1, .. })
}

/// One statement's accesses, in the lane model of one pair.
/// Rewrite every plain `i` in one expression to the explicit `i + 1`: the
/// chained form's second lane reads the counter after the run's increment,
/// so when the run moves behind the pair the reads must spell the offset
/// themselves.
fn rewrite_plain_to_stepped(expression: &mut Expr, i_slot: i64) {
    match expression {
        Expr::Name { slot, .. } if *slot == i_slot => {
            let span = expression.span();
            *expression = Expr::Binary { span,
                op: crate::syntax::Op::lit("+"),
                children: Box::new(crate::syntax::ExprPair {
                    left: Expr::Name { span, name: Cow::Borrowed("i"), slot: i_slot },
                    right: Expr::IntLiteral { span, value: 1 },
                }) };
        }
        Expr::Index { index, .. } => rewrite_plain_to_stepped(index, i_slot),
        Expr::FBinary { children, .. } | Expr::Binary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &mut **children;
            rewrite_plain_to_stepped(left, i_slot);
            rewrite_plain_to_stepped(right, i_slot);
        }
        Expr::Unary { operand, .. } => rewrite_plain_to_stepped(operand, i_slot),
        Expr::Parens { inner, .. } => rewrite_plain_to_stepped(inner, i_slot),
        Expr::Cast { inner, .. } => rewrite_plain_to_stepped(inner, i_slot),
        _ => {}
    }
}

/// Collect one expression's memory reads in the lane model. Element reads
/// land as `(slot, kind)`; a bare value read of the induction variable
/// lands in `value_scalars` when it is ordering-sensitive. `chained` marks
/// the second lane of the counter-chained form: its plain `i` reads
/// evaluate after the run's increment, so they are semantically Stepped,
/// and a bare value read of `i` differs between the lanes, which the
/// packed fusion cannot express. `false` means the shape rides an index
/// or read the lane model cannot name.
fn expression_reads(expression: &Expr, i_slot: i64, chained: bool,
                    elements: &mut Vec<(i64, LaneKind)>,
                    value_scalars: &mut Vec<i64>,
                    index_scalars: &mut Vec<i64>) -> bool {
    match expression.unwrap_parens() {
        Expr::Index { slot, index, .. } => {
            let kind = if is_plain_lane(index, i_slot) {
                if chained { LaneKind::Stepped } else { LaneKind::Plain }
            } else if is_stepped_lane(index, i_slot) {
                LaneKind::Stepped
            } else {
                return false;
            };
            elements.push((*slot, kind));
            index_scalars.push(i_slot);
            true
        }
        Expr::Name { slot, .. } => {
            if chained && *slot == i_slot {
                return false;
            }
            value_scalars.push(*slot);
            true
        }
        Expr::FLit { .. } | Expr::IntLiteral { .. } => true,
        Expr::FBinary { children, .. } | Expr::Binary { children, .. } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            expression_reads(left, i_slot, chained, elements, value_scalars, index_scalars)
                && expression_reads(right, i_slot, chained, elements, value_scalars, index_scalars)
        }
        Expr::Unary { operand, .. } => {
            expression_reads(operand, i_slot, chained, elements, value_scalars, index_scalars)
        }
        Expr::Parens { inner, .. } => {
            expression_reads(inner, i_slot, chained, elements, value_scalars, index_scalars)
        }
        Expr::Cast { inner, .. } => {
            expression_reads(inner, i_slot, chained, elements, value_scalars, index_scalars)
        }
        _ => false,
    }
}

/// One statement's accesses, in the lane model of one pair.
struct Accesses {
    element_writes: Vec<(i64, LaneKind)>,
    scalar_writes: Vec<i64>,
    element_reads: Vec<(i64, LaneKind)>,
    value_scalar_reads: Vec<i64>,
    index_scalar_reads: Vec<i64>,
}

/// The accesses one movable statement may make. Only scalar stores and f64
/// element stores are reasoned about; every other statement shape refuses
/// the rotation. Run statements always read the counter's pre-update value
/// for plain indexes (the increment inside the run keeps its position
/// relative to them), so they analyse as the unchained first lane.
fn statement_accesses(statement: &Stmt, i_slot: i64) -> Option<Accesses> {
    match statement {
        Stmt::Assign { slot, value, index: None, .. } => {
            let mut accesses = Accesses {
                element_writes: Vec::new(),
                scalar_writes: vec![*slot],
                element_reads: Vec::new(),
                value_scalar_reads: Vec::new(),
                index_scalar_reads: Vec::new(),
            };
            if !expression_reads(value, i_slot, false, &mut accesses.element_reads,
                                 &mut accesses.value_scalar_reads,
                                 &mut accesses.index_scalar_reads) {
                return None;
            }
            Some(accesses)
        }
        Stmt::Assign { slot, value, index: Some(_), array_size: Some(_),
                        float: true, .. } => {
            let mut accesses = Accesses {
                element_writes: vec![(*slot, LaneKind::Plain)],
                scalar_writes: Vec::new(),
                element_reads: Vec::new(),
                value_scalar_reads: Vec::new(),
                index_scalar_reads: Vec::new(),
            };
            if !expression_reads(value, i_slot, false, &mut accesses.element_reads,
                                 &mut accesses.value_scalar_reads,
                                 &mut accesses.index_scalar_reads) {
                return None;
            }
            Some(accesses)
        }
        _ => None,
    }
}

fn disjoint_elements(left: &[(i64, LaneKind)], right: &[(i64, LaneKind)]) -> bool {
    left.iter().all(|read| !right.contains(read))
}

/// Rotate an `(i+1)`-element store up next to its `i` partner so the
/// generator's packed fusion sees an adjacent pair. Two shapes occur. The
/// direct form has the partner indexing `i + 1` itself. The chained form
/// - what the counted-loop duplication emits - has both stores indexing
/// the bare `i`, the second one reading the counter after the run's own
/// `i = i + 1`; there the pass rewrites the partner's plain reads to the
/// explicit `i + 1` and requires the run to carry exactly that one
/// increment, as its last statement. The run (up to three statements)
/// moves after the pair when every run statement touches no element of
/// the partner's lane and writes no scalar the partner reads as a value;
/// it moves before the pair (direct form only) when every run
/// statement's writes are disjoint from everything the first lane reads
/// and no run statement reads the first lane's already-written `i`
/// element. The counter's own update may move after the pair because the
/// second lane's index spells the `+ 1` itself, but never before it,
/// where the first lane's bare-`i` index would shift. Every read the
/// move repositions stays on the same side of every write it depends
/// on, so the rotation preserves observable behaviour. Both stores'
/// target must be a local array: reference parameters share the caller's
/// memory and can alias.
pub fn apply_float_pair_rotation(program: &mut Program) -> usize {
    const RUN_LIMIT: usize = 3;
    fn visit(block: &mut Block, references: &[i64]) -> usize {
        let mut changed = 0;
        let mut index = 0;
        while index + 2 < block.statements.len() {
            let (Stmt::Assign { slot: first_slot, value: first_value,
                                index: Some(first_index), .. },)
                = (&block.statements[index],)
                else { index += 1; continue };
            let (first_slot, first_value) = (*first_slot, first_value);
            let Expr::Name { slot: i_slot, .. } =
                peel_parens(Some(first_index)).unwrap()
                else { index += 1; continue };
            let i_slot = *i_slot;
            if references.contains(&first_slot) {
                index += 1;
                continue;
            }
            // Lane 1's reads, before anything mutates the block.
            let mut lane1_elements = Vec::new();
            let mut lane1_value_scalars = Vec::new();
            let mut lane1_index_scalars = Vec::new();
            if !expression_reads(first_value, i_slot, false, &mut lane1_elements,
                                 &mut lane1_value_scalars, &mut lane1_index_scalars) {
                index += 1;
                continue;
            }
            // The partner: same local target, within the run window, in
            // either the direct (stepped index) or the chained (plain
            // index) form. Everything between is the movable run.
            let mut partner = None;
            let mut chained = false;
            for offset in 1..=RUN_LIMIT + 1 {
                let position = index + offset;
                if position >= block.statements.len() {
                    break;
                }
                if let Stmt::Assign { slot: found_slot, index: Some(found_index), .. }
                    = &block.statements[position]
                {
                    if *found_slot != first_slot {
                        continue;
                    }
                    if is_stepped_lane(found_index, i_slot) {
                        partner = Some(position);
                        break;
                    }
                    if is_plain_lane(found_index, i_slot) {
                        partner = Some(position);
                        chained = true;
                        break;
                    }
                }
            }
            let Some(partner) = partner else { index += 1; continue };
            let run: Vec<Option<Accesses>> = block.statements[index + 1..partner]
                .iter()
                .map(|statement| statement_accesses(statement, i_slot))
                .collect();
            if run.iter().any(|accesses| accesses.is_none()) {
                index += 1;
                continue;
            }
            if chained {
                // The increment must be in the run, exactly once, as the
                // run's last statement (`i = i + 1`); no other run
                // statement may write the counter. The rewrite below
                // spells the second lane's reads explicitly, which
                // compensates the moved update.
                let counter_writes = run.iter().flatten()
                    .filter(|accesses| accesses.scalar_writes.contains(&i_slot))
                    .count();
                let last_step = matches!(counter_step(&block.statements[partner - 1], i_slot),
                                        Some(Step::Add(1)));
                if counter_writes != 1 || !last_step {
                    index += 1;
                    continue;
                }
                if let Stmt::Assign { value, index: Some(partner_index), .. }
                    = &mut block.statements[partner]
                {
                    rewrite_plain_to_stepped(partner_index, i_slot);
                    rewrite_plain_to_stepped(value, i_slot);
                }
            }
            // Lane 2's reads, after the chained rewrite when one happened:
            // its plain `i` reads are semantically the `i + 1` element.
            let mut lane2_elements = Vec::new();
            let mut lane2_value_scalars = Vec::new();
            let mut lane2_index_scalars = Vec::new();
            if !expression_reads(pair_value(&block.statements[partner]), i_slot,
                                 chained, &mut lane2_elements,
                                 &mut lane2_value_scalars, &mut lane2_index_scalars) {
                index += 1;
                continue;
            }
            let partner_write = (first_slot, LaneKind::Stepped);
            let plain_write = (first_slot, LaneKind::Plain);
            // After the pair: lane 2's reads move from behind the run to
            // ahead of it; the run must write nothing they read (the
            // counter's own update is exempt in the chained form - the
            // rewrite spells the reads explicitly), and the run's own
            // reads must not jump behind lane 2's write.
            let after = run.iter().flatten().all(|accesses: &Accesses| {
                accesses.element_reads.iter().all(|read| read != &partner_write)
                    && disjoint_elements(&lane2_elements, &accesses.element_writes)
                    && lane2_value_scalars.iter()
                        .all(|slot| !accesses.scalar_writes.contains(slot))
            });
            // Before the pair (direct form only): lane 1's reads move from
            // ahead of the run to behind it, so the run must write nothing
            // lane 1 reads - value or index, because lane 1's address is
            // the bare `i` - and the run's own reads must not jump behind
            // lane 1's write. The chained form refuses outright: its run
            // carries the counter's update, and moving that ahead of the
            // first lane's bare-`i` index shifts the address.
            let before = !chained && !after
                && run.iter().flatten().all(|accesses: &Accesses| {
                    accesses.element_reads.iter().all(|read| read != &plain_write)
                        && disjoint_elements(&lane1_elements, &accesses.element_writes)
                        && lane1_value_scalars.iter()
                            .all(|slot| !accesses.scalar_writes.contains(slot))
                        && lane1_index_scalars.iter()
                            .all(|slot| !accesses.scalar_writes.contains(slot))
                });
            if after {
                // [first, run..., partner] -> [first, partner, run...]:
                // the partner jumps the run, landing next to the first.
                block.statements[index + 1..=partner].rotate_right(1);
                changed += 1;
            } else if before {
                // [first, run..., partner] -> [run..., first, partner]:
                // the run slips ahead of the first lane.
                block.statements[index..partner].rotate_left(1);
                changed += 1;
            }
            index += 1;
        }
        for statement in &mut block.statements {
            match statement {
                Stmt::While { body, .. } => changed += visit(body, references),
                Stmt::If { then_block, else_block, .. } => {
                    changed += visit(then_block, references);
                    if let Some(otherwise) = else_block {
                        changed += visit(otherwise, references);
                    }
                }
                Stmt::Block(inner) => changed += visit(inner, references),
                _ => {}
            }
        }
        changed
    }
    let mut changed = 0;
    for function in &mut program.functions {
        let references: Vec<i64> = function.parameters.iter()
            .filter(|p| p.array_size.is_some())
            .map(|p| p.slot)
            .collect();
        changed += visit(&mut function.body, &references);
    }
    changed
}

/// The stored value of an element-store statement.
fn pair_value(statement: &Stmt) -> &Expr {
    let Stmt::Assign { value, .. } = statement
        else { unreachable!("pair members are element stores") };
    value
}
