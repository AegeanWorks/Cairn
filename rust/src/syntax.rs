//! Syntax tree: one variant per construct, each carrying its source span.
//!
//! The tree is deliberately shallow. There is no expression that is also a declaration, no
//! operator overloading and no implicit conversion, so an agent can predict the meaning of any
//! node from its variant alone. `i128` holds literals because the lexer admits `2**63` so unary
//! minus can fold the smallest i64; later stages narrow it with the documented wrapping rules.

use crate::diagnostics::Span;
use std::borrow::Cow;

/// An interned operator spelling. Every operator Cairn accepts is a fixed
/// source literal, so a node stores one shared static string instead of
/// allocating a String per occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Op(&'static str);

impl Op {
    /// Intern an arbitrary spelling; all valid operators are covered below.
    pub fn new(text: &str) -> Self {
        Self(match text {
            "||" => "||", "&&" => "&&", "|" => "|", "^" => "^", "&" => "&",
            "==" => "==", "!=" => "!=", "<" => "<", "<=" => "<=", ">" => ">", ">=" => ">=",
            "<<" => "<<", ">>" => ">>", "+" => "+", "-" => "-", "*" => "*", "/" => "/",
            "%" => "%", "!" => "!", "~" => "~",
            _ => unreachable!("unknown operator {text:?}"),
        })
    }
    /// A statically known spelling, resolved at compile time.
    pub const fn lit(text: &'static str) -> Self { Self(text) }
    pub fn as_str(&self) -> &'static str { self.0 }
}
impl std::ops::Deref for Op {
    type Target = str;
    fn deref(&self) -> &Self::Target { self.0 }
}
impl PartialEq<str> for Op {
    fn eq(&self, other: &str) -> bool { self.0 == other }
}
impl std::fmt::Display for Op {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.0) }
}

/// The two operands of a binary node, allocated together in one box.
#[derive(Debug, Clone, PartialEq)]
pub struct ExprPair {
    pub left: Expr,
    pub right: Expr,
}

/// A value-producing node.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A decimal integer literal, already range-checked by the lexer.
    IntLiteral { span: Span, value: i128 },
    /// A quoted string literal: read-only NUL-terminated bytes; `label` is filled in by codegen.
    StrLiteral { span: Span, text: String, label: String, bytes: bool },
    /// A reference to a parameter or local; `slot` is filled in by semantic analysis.
    Name { span: Span, name: Cow<'static, str>, slot: i64 },
    /// `-x`, `!x` or `~x`.
    Unary { span: Span, op: Op, operand: Box<Expr> },
    /// A binary operator; `op` is the source spelling.
    Binary { span: Span, op: Op, children: Box<ExprPair> },
    /// Parentheses, kept so spans and grouping survive into code generation.
    Parens { span: Span, inner: Box<Expr> },
    /// `name(arg, ...)`.
    Call { span: Span, name: Cow<'static, str>, arguments: Vec<Expr> },
    /// `[e0, e1, ...]`, including a fill expanded to one node per element.
    ArrayLiteral { span: Span, elements: Vec<Expr> },
    // A large uniform integer fill is kept as one node instead of N literals.
    ArrayFill { span: Span, value: Box<Expr>, count: usize },
    /// `a[i]`; `slot`, `size` and `float` (an f64 element) are filled in by semantic analysis.
    Index { span: Span, operand: Box<Expr>, index: Box<Expr>, slot: i64, size: usize, float: bool, width: u8, slice: bool, slice_all: bool },
    /// `p.x`: a struct field. `slot` is filled in by semantic analysis with
    /// the field's absolute frame slot; `width` and `float` describe it. A
    /// slice field (ADR-734) has `slice = true`, `slot` at its data word,
    /// `width` the element stride, and length at `slot + 1`.
    Field { span: Span, operand: Box<Expr>, name: Cow<'static, str>, slot: i64, width: u8, float: bool, slice: bool },
    /// `Point(1, 2)` rewritten from a call by semantic analysis: a struct
    /// literal is valid only as a binding initializer in this wave.
    StructLiteral { span: Span, name: Cow<'static, str>, arguments: Vec<Expr>, base_slot: i64 },
    /// `Int(3)`: an enum variant constructor rewritten from a call by semantic
    /// analysis. `tag` is the variant index; `base_slot` the value's tag slot.
    EnumLiteral { span: Span, enum_name: Cow<'static, str>, variant: Cow<'static, str>, arguments: Vec<Expr>, tag: u16, base_slot: i64 },
    /// A float literal; codegen materializes its bits from `.rodata`.
    FLit { span: Span, value: f64 },
    /// Float arithmetic `+ - * /`, created by semantic analysis when both
    /// operands are f64, so no integer peephole ever matches one.
    FBinary { span: Span, op: Op, children: Box<ExprPair> },
    /// `expr as f64`, `expr as i64` or `expr as usize`: the only conversion.
    /// `to_float` is the target; `from_float` is filled by semantic analysis so
    /// codegen can tell an f64-to-integer cast from an integer identity cast.
    Cast { span: Span, inner: Box<Expr>, to_float: bool, from_float: bool, to_str: bool, to_width: u8 },
    /// `expr?`: an Outcome propagation. Semantic analysis allows it only as the
    /// whole initializer of an i64 binding in a function returning Outcome
    /// (ADR-730); codegen unwraps an Ok payload or returns the Err outcome.
    Try { span: Span, inner: Box<Expr> },
    /// A named function used as a value (ADR-737): semantic analysis rewrites
    /// a user function name in value position into this node; codegen loads
    /// the address of the function's code label.
    FnRef { span: Span, name: Cow<'static, str> },
    /// `f(args)`: a call through a function-value binding, rewritten from a
    /// plain call by semantic analysis (ADR-737). `slot` is the binding's slot
    /// and `signature` its canonical fn(...)->R type string.
    IndirectCall { span: Span, slot: i64, arguments: Vec<Expr>, signature: Cow<'static, str> },
}

impl AsRef<Expr> for Expr {
    fn as_ref(&self) -> &Expr { self }
}

impl Expr {
    /// The span this expression was parsed from.
    pub fn span(&self) -> Span {
        match self {
            Self::IntLiteral { span, .. }
            | Self::StrLiteral { span, .. }
            | Self::Name { span, .. }
            | Self::Unary { span, .. }
            | Self::Binary { span, .. }
            | Self::Parens { span, .. }
            | Self::Call { span, .. }
            | Self::ArrayLiteral { span, .. }
            | Self::ArrayFill { span, .. }
            | Self::Index { span, .. }
            | Self::Field { span, .. }
            | Self::StructLiteral { span, .. }
            | Self::EnumLiteral { span, .. }
            | Self::FLit { span, .. }
            | Self::FBinary { span, .. }
            | Self::Cast { span, .. }
            | Self::Try { span, .. }
            | Self::FnRef { span, .. }
            | Self::IndirectCall { span, .. } => *span,
        }
    }

    /// The integer value when this is an `IntLiteral`.
    pub fn as_int(&self) -> Option<i128> {
        match self {
            Self::IntLiteral { value, .. } => Some(*value),
            _ => None,
        }
    }

    /// The name when this is a `Name`.
    pub fn as_name(&self) -> Option<&str> {
        match self {
            Self::Name { name, .. } => Some(name),
            _ => None,
        }
    }

    /// Peel parenthesised expressions, as the parser and semantic analysis both do.
    pub fn unwrap_parens(&self) -> &Self {
        let mut current = self;
        while let Self::Parens { inner, .. } = current {
            current = inner;
        }
        current
    }

    /// The mutable form of `unwrap_parens`, for stages that fill in slots.
    pub fn unwrap_parens_mut(&mut self) -> &mut Self {
        let mut current = self;
        while let Self::Parens { inner, .. } = current {
            current = inner;
        }
        current
    }
}

/// A brace-delimited statement sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub span: Span,
    pub statements: Vec<Stmt>,
}

/// A statement node.
#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// A brace-delimited statement sequence.
    Block(Block),
    /// `let x: i64 = e;` or `var x: i64 = e;`; arrays reserve `array_size` frame
    /// slots. `type_name` carries the declared type (i64 or f64) into analysis.
    Let {
        span: Span,
        name: Cow<'static, str>,
        mutable: bool,
        value: Expr,
        slot: i64,
        array_size: Option<usize>,
        type_name: String,
    },
    /// `x = e;` or `a[i] = e;`.
    Assign {
        span: Span,
        name: Cow<'static, str>,
        value: Expr,
        slot: i64,
        // Array stores are rare; keeping the index expression behind a box
        // holds `Stmt` down to the size of its largest common variant.
        index: Option<Box<Expr>>,
        // A field store target, `p.x = e`; resolved to `slot` by semantic analysis.
        field: Option<Box<Expr>>,
        temp_slot: Option<usize>,
        array_size: Option<usize>,
        // True when the store target is an f64 array element; filled in by
        // semantic analysis so codegen routes the store through xmm.
        float: bool,
        /// Element size in bytes for an array store: 1 = u8, 4 = u32, 8 = the rest.
        elem_size: u8,
        /// Slots of the whole aggregate this assignment copies, or 0 (ADR-400).
        aggregate: u8,
    },
    /// `if cond { ... } else { ... }`.
    If {
        span: Span,
        condition: Expr,
        then_block: Block,
        // The else branch is absent on most ifs; a niche-optimised box keeps
        // the two-block payload out of every statement in the program.
        else_block: Option<Box<Block>>,
    },
    /// `while cond { ... }`; `countdown` marks a loop the optimiser converted.
    While {
        span: Span,
        condition: Expr,
        body: Block,
        countdown: bool,
    },
    /// `for name in start..end { ... }`; `..=` sets the inclusive bound.
    For {
        span: Span,
        name: Cow<'static, str>,
        // A for-range exists once per loop, not once per statement; boxing its
        // two endpoints keeps `Stmt` small for every other variant.
        start: Box<Expr>,
        end: Box<Expr>,
        inclusive: bool,
        body: Block,
        slot: i64,
    },
    /// `return e;`.
    Return { span: Span, value: Expr },
    /// Leave the innermost loop.
    Break { span: Span },
    /// Start the next iteration of the innermost loop.
    Continue { span: Span },
    /// An expression evaluated for its effect, which in Cairn means a call.
    ExprStmt { span: Span, expression: Expr },
    /// `match value { Variant(a, b) => { ... } ... }`: always exhaustive, one
    /// arm per variant. `tag_slot` is the scrutinee's tag slot (sema).
    Match { span: Span, scrutinee: Box<Expr>, arms: Vec<MatchArm>, tag_slot: i64, payload_slots: usize },
}

impl Stmt {
    /// The span this statement was parsed from.
    pub fn span(&self) -> Span {
        match self {
            Self::Block(block) => block.span,
            Self::Let { span, .. }
            | Self::Assign { span, .. }
            | Self::If { span, .. }
            | Self::While { span, .. }
            | Self::For { span, .. }
            | Self::Return { span, .. }
            | Self::Break { span, .. }
            | Self::Continue { span, .. }
            | Self::ExprStmt { span, .. }
            | Self::Match { span, .. } => *span,
        }
    }
}

/// One parameter: a name and its declared type. An `[N]i64` parameter is an
/// array reference: its slot holds the address of the caller's element 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    pub span: Span,
    pub name: Cow<'static, str>,
    pub type_name: String,
    pub slot: i64,
    pub array_size: Option<usize>,
}

/// A top-level function; `slots` is the number of 8-byte frame slots it needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub span: Span,
    pub name: Cow<'static, str>,
    /// Generic type parameters (ADR-738): `fn name<T, ...>` is a template,
    /// instantiated per concrete scalar type at each call.
    pub type_params: Vec<Cow<'static, str>>,
    pub parameters: Vec<Parameter>,
    pub return_type: String,
    pub body: Block,
    pub slots: usize,
}

/// One field of a `struct` declaration: a name and a scalar type.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldDecl {
    pub span: Span,
    pub name: Cow<'static, str>,
    pub type_name: String,
}

/// A top-level `struct Name { field: T, ... }` declaration. Fields occupy
/// consecutive frame slots in declaration order (ADR-392).
#[derive(Debug, Clone, PartialEq)]
pub struct StructDecl {
    pub span: Span,
    pub name: Cow<'static, str>,
    pub fields: Vec<FieldDecl>,
}

/// One variant of an `enum`: a name and zero or more integer payload types.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantDecl {
    pub span: Span,
    pub name: Cow<'static, str>,
    pub payload: Vec<String>,
}

/// A top-level `enum Name { Variant, Variant(T, ...) }` declaration. A value is
/// one tag slot followed by the payload slots of the widest variant (ADR-393).
#[derive(Debug, Clone, PartialEq)]
pub struct EnumDecl {
    pub span: Span,
    pub name: Cow<'static, str>,
    pub variants: Vec<VariantDecl>,
}

/// One `Variant(a, b) => { ... }` arm; `tag` and `offsets` are filled by
/// semantic analysis (the variant's index and each binding's payload slot).
/// `source_offsets` is each binding's offset inside the variant's payload run
/// and `binding_widths` its slot count (1, or 2 for a slice binding, ADR-735).
#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub span: Span,
    pub variant: Cow<'static, str>,
    pub bindings: Vec<Cow<'static, str>>,
    pub body: Block,
    pub tag: u16,
    pub offsets: Vec<i64>,
    pub source_offsets: Vec<i64>,
    pub binding_widths: Vec<u8>,
}

/// A top-level `const NAME: T = expr;` folded at compile time (ADR-396).
#[derive(Debug, Clone, PartialEq)]
pub struct ConstDecl {
    pub span: Span,
    pub name: Cow<'static, str>,
    pub type_name: String,
    /// `Some(n)` for an `[n]T` table of constants, `None` for a scalar.
    pub array_size: Option<usize>,
    /// Scalar value, or the folded elements of a table (filled by sema).
    pub value: Expr,
}

/// A foreign function: `extern fn Name(a: i64, ...) -> i64;` (ADR-403), or
/// `extern "ws2_32.dll" fn Name(...);` naming a non-default DLL (ADR-613).
#[derive(Debug, Clone, PartialEq)]
pub struct ExternDecl {
    pub span: Span,
    /// The DLL named by the string qualifier, or `None` for kernel32.dll.
    pub dll: Option<String>,
    pub name: Cow<'static, str>,
    pub parameters: Vec<Parameter>,
    /// `None` for a foreign function that returns nothing.
    pub return_type: Option<String>,
}

/// A `use path::to::member [as alias];` declaration (ADR-740): binds `bound`
/// (the alias or the last path segment) to `path` in `module` and the modules
/// nested in it.
#[derive(Debug, Clone, PartialEq)]
pub struct UseDecl {
    pub span: Span,
    /// Enclosing module path ("" at top level, "a::b" inside `mod a { mod b {`
    /// or inside `mod a::b`-style nested blocks).
    pub module: Cow<'static, str>,
    /// The full member or module path named by the use (`math::add`, `geo`).
    pub path: Cow<'static, str>,
    /// The name bound in scope (`add`, or the alias after `as`).
    pub bound: Cow<'static, str>,
}

/// A whole source file.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub span: Span,
    pub functions: Vec<Function>,
    pub structs: Vec<StructDecl>,
    pub enums: Vec<EnumDecl>,
    pub consts: Vec<ConstDecl>,
    pub externs: Vec<ExternDecl>,
    /// Fully qualified names of non-`pub` members declared inside `mod` blocks
    /// (ADR-739); top-level declarations are always visible.
    pub private: Vec<Cow<'static, str>>,
    /// Every inline `mod` block as `(span, qualified name)`, nested ones
    /// included (`a`, `a::b`); sema refuses duplicate or colliding module paths.
    pub modules: Vec<(Span, Cow<'static, str>)>,
    /// `use` declarations in source order (ADR-740).
    pub uses: Vec<UseDecl>,
    /// Warning-severity diagnostics from semantic analysis (ADR-754): a
    /// program with warnings still compiles and runs.
    pub warnings: Vec<crate::diagnostics::Diagnostic>,
}