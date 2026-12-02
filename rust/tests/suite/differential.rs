//! Differential test: random valid programs against a reference evaluator.
//!
//! A seeded generator writes small Cairn programs that mix register and frame slots,
//! arrays, unary and binary operators, calls, branches and counted loops. A tree-walking
//! evaluator in this file computes what SPEC Ã‚Â§7 says each program prints; the compiled
//! executable must print exactly that, optimised and with `--no-optimize`. Seeds are
//! fixed so a failure reproduces, and the failing source is kept on disk for triage.
use std::fmt::Write as _;
use std::path::Path;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

#[derive(Clone)]
enum Expr {
    Lit(i64),
    Var(usize),
    Elem(Box<Expr>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Builtin(&'static str, Vec<Expr>),
    Helper(Vec<Expr>),
    /// A float literal on the 0.25 grid: exact in binary, so the oracle and
    /// the compiled program compute bit-identical values for + - *.
    FLit(f64),
    /// Float arithmetic over f64 operands; never mixed with the integer ops.
    FBinary(&'static str, Box<Expr>, Box<Expr>),
    /// A float comparison yielding 0 or 1, legal wherever an i64 is.
    FCmp(&'static str, Box<Expr>, Box<Expr>),
}

/// The float arithmetic operators; division renders with a zero guard.
const FBINARY: &[&str] = &["+", "-", "*", "/"];
/// The float comparison operators, all six ordered forms.
const FCMP: &[&str] = &["==", "!=", "<", "<=", ">", ">="];

#[derive(Clone)]
enum Stmt {
    Assign(usize, Expr),
    /// An assignment to an f64 slot; renders like an integer assignment.
    AssignF(usize, Expr),
    /// `print_float(expr)`: the six-decimal fixed figure.
    PrintFloat(Expr),
    Store(Expr, Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    /// `counter = start; while counter < start + trips { body; counter = counter + 1; }`
    Counted(usize, i64, i64, Vec<Stmt>),
    Print(Expr),
    /// Only inside a helper branch: an early return.
    Return(Expr),
}

const BINARY: &[&str] = &["+", "-", "*", "&", "|", "^", "<<", ">>", "/", "%",
                          "==", "!=", "<", "<=", ">", ">=", "&&", "||"];
const UNARY: &[&str] = &["-", "~", "!"];
const BUILTIN: &[&str] = &["popcount", "clz", "ctz", "bswap", "rotl", "mulhi", "abs", "sign", "min", "max", "clamp", "pow", "gcd", "lcm", "isqrt", "rotr",
              "saturating_add", "saturating_sub", "saturating_mul",
              "saturating_abs", "abs_diff", "saturating_div",
              "str_len", "str_byte", "str_eq", "str_cmp", "str_chr", "str_str",
              "str_rchr", "str_starts_with", "str_ends_with"];

/// Varied texts the string pool draws from: different lengths, one with
/// repeated letters, one pangram-like, one single letter.
const TEXTS: &[&str] = &[
    "",
    "a",
    "hello",
    "banana",
    "mississippi",
    "abc",
    "the quick brown fox jumps over the lazy dog",
    "xyz",
];

/// Does this builtin take a string variable as its first argument?
fn text_builtin(name: &str) -> bool {
    matches!(name, "str_len" | "str_byte" | "str_eq" | "str_cmp" | "str_chr" | "str_str"
                | "str_rchr" | "str_starts_with" | "str_ends_with")
}

/// The scope a generated body may read and write.
struct Scope {
    names: Vec<String>,
    /// Slots that are loop counters while their loop runs; never assigned in a body.
    counters: Vec<usize>,
    free_counters: Vec<usize>,
    has_array: bool,
    has_helper: bool,
    helper_params: usize,
    /// How many pooled string variables main declares (slots after the counters).
    strings: usize,
    /// How many f64 variables main declares; their slots sit between the
    /// counters and the string pool, so the string base is unchanged.
    floats: usize,
    /// The pooled text of each string slot, aligned with the trailing slots.
    texts: Vec<&'static str>,
    /// Inside a helper branch, where an early `return` is legal and reachable-safe.
    allow_return: bool,
    in_branch: bool,
}

fn literal(rng: &mut Rng) -> i64 {
    match rng.below(6) {
        0 => rng.below(4) as i64,
        1 => rng.below(64) as i64,
        2 => rng.below(1 << 20) as i64,
        3 => (rng.next() >> 1) as i64,
        4 => 0x7FFF_FFFF + rng.below(4) as i64,
        _ => rng.below(9) as i64 + 1,
    }
}

fn expression(rng: &mut Rng, scope: &Scope, depth: u32) -> Expr {
    if depth == 0 || rng.chance(25) {
        return if rng.chance(35) {
            Expr::Lit(literal(rng))
        } else {
            // A bare variable read is numeric; float slots feed only float
            // expressions and string slots are read only through the text
            // builtins.
            let numeric = scope.names.len() - scope.strings - scope.floats;
            Expr::Var(rng.below(numeric as u64) as usize)
        };
    }
    fn child(rng: &mut Rng, scope: &Scope, depth: u32) -> Box<Expr> {
        Box::new(expression(rng, scope, depth - 1))
    }
    match rng.below(20) {
        0..=1 if scope.has_array => Expr::Elem(child(rng, scope, depth)),
        2..=3 => {
            let op = UNARY[rng.below(UNARY.len() as u64) as usize];
            Expr::Unary(op, child(rng, scope, depth))
        }
        4 if scope.strings > 0 && rng.chance(30) => {
            // A text builtin: its string arguments are pooled variables and
            // its numeric arguments ordinary expressions. The generator knows
            // the pooled text, so str_chr's byte sometimes comes from the text
            // itself and matches occur; str_byte's index is bounded by the
            // chosen text's length because the lowering reads the byte
            // directly and past-the-terminator reads are not observable from
            // the oracle.
            let string_base = scope.names.len() - scope.strings;
            let slot = string_base + rng.below(scope.strings as u64) as usize;
            let first = Expr::Var(slot);
            let names = ["str_len", "str_byte", "str_eq", "str_cmp", "str_chr", "str_str",
                         "str_rchr", "str_starts_with", "str_ends_with"];
            let name = names[rng.below(9) as usize];
            let arguments = match name {
                "str_len" => vec![first],
                // The index stays within the text: a literal-bound modulo the
                // renderer will not rewrap (literal divisors 1..=15 pass
                // through), so every read is observable.
                "str_byte" => {
                    let bound = (scope.texts[slot - string_base].len() as i64 + 1).min(15);
                    vec![first, Expr::Binary("%", child(rng, scope, depth),
                                             Box::new(Expr::Lit(bound)))]
                }
                // Bias the byte: half the time a byte from the text itself,
                // so matches occur; the zero byte answers the length.
                "str_chr" | "str_rchr" => {
                    let bytes = scope.texts[slot - string_base].as_bytes();
                    let second = if !bytes.is_empty() && rng.chance(50) {
                        Expr::Lit(bytes[rng.below(bytes.len() as u64) as usize] as i64)
                    } else {
                        *child(rng, scope, depth)
                    };
                    vec![first, second]
                }
                _ => {
                    let other = string_base + rng.below(scope.strings as u64) as usize;
                    vec![first, Expr::Var(other)]
                }
            };
            Expr::Builtin(name, arguments)
        }
        0..=1 if scope.has_array => Expr::Elem(child(rng, scope, depth)),
        2..=3 => {
            let op = UNARY[rng.below(UNARY.len() as u64) as usize];
            Expr::Unary(op, child(rng, scope, depth))
        }
        4 => {
            // The generic arm builds numeric arguments only; the text
            // builtins shape their own arguments in the arm above.
            let numeric: Vec<&'static str> = BUILTIN.iter().copied()
                .filter(|name| !text_builtin(name)).collect();
            let name = numeric[rng.below(numeric.len() as u64) as usize];
            let mut arguments = vec![expression(rng, scope, depth - 1)];
            let arity = match name {
                "clamp" => 3,
                "rotl" | "rotr" | "mulhi" | "min" | "max" | "pow" | "gcd" | "lcm"
                | "saturating_add" | "saturating_sub" | "saturating_mul"
                | "abs_diff" | "saturating_div" => 2,
                "saturating_abs" => 1,
                _ => 1,
            };
            for _ in 1..arity {
                arguments.push(expression(rng, scope, depth - 1));
            }
            Expr::Builtin(name, arguments)
        }
        5 if scope.has_helper => Expr::Helper((0..scope.helper_params).map(|_| expression(rng, scope, depth - 1))
                                              .collect()),
        6 if scope.floats > 0 => {
            // A float comparison is an i64 value: legal in every integer
            // position, including conditions, prints and helper arguments.
            let op = FCMP[rng.below(FCMP.len() as u64) as usize];
            Expr::FCmp(op, Box::new(expression_f(rng, scope, depth - 1)),
                       Box::new(expression_f(rng, scope, depth - 1)))
        }
        _ => {
            let op = BINARY[rng.below(BINARY.len() as u64) as usize];
            let left = child(rng, scope, depth);
            Expr::Binary(op, left, child(rng, scope, depth))
        }
    }
}

/// A float literal on the 0.25 grid, 0.00 through 9.75: every value is
/// exactly representable, so addition and multiplication stay exact and the
/// oracle and the compiled program cannot drift.
fn flit(rng: &mut Rng) -> f64 {
    (rng.below(40) as f64) * 0.25
}

/// The first float slot of a scope: past the integer variables and counters,
/// before the string pool.
fn float_base(scope: &Scope) -> usize {
    scope.names.len() - scope.strings - scope.floats
}

/// A float expression: literals, float slots, unary minus and + - * /.
/// Never mixed with an integer expression, so no cast is ever needed.
fn expression_f(rng: &mut Rng, scope: &Scope, depth: u32) -> Expr {
    if depth == 0 || rng.chance(25) {
        return if rng.chance(40) {
            Expr::FLit(flit(rng))
        } else {
            let base = float_base(scope);
            Expr::Var(base + rng.below(scope.floats as u64) as usize)
        };
    }
    match rng.below(8) {
        0..=1 => Expr::FLit(flit(rng)),
        2 => Expr::Unary("-", Box::new(expression_f(rng, scope, depth - 1))),
        _ => {
            let op = FBINARY[rng.below(FBINARY.len() as u64) as usize];
            Expr::FBinary(op, Box::new(expression_f(rng, scope, depth - 1)),
                          Box::new(expression_f(rng, scope, depth - 1)))
        }
    }
}

fn block(rng: &mut Rng, scope: &mut Scope, length: u64, depth: u32) -> Vec<Stmt> {
    let mut statements = Vec::new();
    for _ in 0..length {
        let int_count = scope.names.len() - scope.strings - scope.floats;
        let writable: Vec<usize> = (0..int_count)
            .filter(|slot| !scope.counters.contains(slot) && !scope.free_counters.contains(slot))
            .collect();
        let roll = rng.below(10);
        let statement = if roll < 5 || depth == 0 {
            let target = writable[rng.below(writable.len() as u64) as usize];
            // Self-updates exercise the fold-into-home paths.
            let value = if rng.chance(40) {
                let op = BINARY[rng.below(6) as usize];
                Expr::Binary(op, Box::new(Expr::Var(target)), Box::new(expression(rng, scope, 2)))
            } else {
                expression(rng, scope, 3)
            };
            Stmt::Assign(target, value)
        } else if roll == 5 && scope.has_array {
            Stmt::Store(expression(rng, scope, 2), expression(rng, scope, 3))
        } else if roll == 5 && scope.floats > 0 {
            // A float store: self-updates exercise the frame-store paths; the
            // target is any float slot (floats never take a register home).
            let base = float_base(scope);
            let target = base + rng.below(scope.floats as u64) as usize;
            let value = if rng.chance(40) {
                let op = FBINARY[rng.below(3) as usize];
                Expr::FBinary(op, Box::new(Expr::Var(target)),
                              Box::new(expression_f(rng, scope, 2)))
            } else {
                expression_f(rng, scope, 3)
            };
            Stmt::AssignF(target, value)
        } else if roll == 6 {
            if scope.floats > 0 && rng.chance(40) {
                Stmt::PrintFloat(expression_f(rng, scope, 3))
            } else {
                Stmt::Print(expression(rng, scope, 3))
            }
        } else if roll == 7 && scope.allow_return && scope.in_branch && rng.chance(50) {
            Stmt::Return(expression(rng, scope, 3))
        } else if roll < 9 || scope.free_counters.is_empty() {
            let condition = expression(rng, scope, 2);
            let length = 1 + rng.below(3);
            let outer = std::mem::replace(&mut scope.in_branch, true);
            let then_block = block(rng, scope, length, depth - 1);
            let length = 1 + rng.below(2);
            let else_block = if rng.chance(50) { block(rng, scope, length, depth - 1) }
                             else { Vec::new() };
            scope.in_branch = outer;
            Stmt::If(condition, then_block, else_block)
        } else {
            let counter = scope.free_counters.pop().unwrap();
            scope.counters.push(counter);
            let start = rng.below(5) as i64 - 1;
            let trips = rng.below(6) as i64;
            let length = 1 + rng.below(4);
            let body = block(rng, scope, length, depth - 1);
            scope.counters.pop();
            scope.free_counters.push(counter);
            Stmt::Counted(counter, start, trips, body)
        };
        statements.push(statement);
    }
    statements
}

#[derive(Clone)]
struct Program {
    helper: Option<(Vec<Stmt>, Expr, usize)>,
    params: usize,
    main_names: Vec<String>,
    main_inits: Vec<i64>,
    /// The f64 variables' initial values, one per float slot.
    main_float_inits: Vec<f64>,
    /// Pooled texts for the trailing string variables s0.., one per entry.
    main_strings: Vec<&'static str>,
    main_body: Vec<Stmt>,
    array: bool,
    /// When set, the helper's first parameter is `q: [8]i64` and the call
    /// passes `arr`: the helper reads and writes the caller's elements, so
    /// the sweep covers the reference-parameter paths (ADR-357).
    helper_array: bool,
}

fn generate(seed: u64) -> Program {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let has_helper = rng.chance(70);
    let array = rng.chance(70);
    // Half the helpers over an existing array take it as their first
    // parameter, exercising the reference paths in both build modes.
    let helper_array = has_helper && array && rng.chance(50);
    // One to eight parameters: five and up use the stack-argument contract.
    // The array parameter is one more, so it caps the scalars at seven
    // (eight parameters plus one would exceed the eight-parameter limit).
    let params = 1 + rng.below(if helper_array { 7 } else { 8 }) as usize;
    let helper = if has_helper {
        // Parameters, then locals: more than six slots forces frame homes.
        let locals = 1 + rng.below(6) as usize;
        let mut names: Vec<String> = (0..params).map(|i| format!("p{i}")).collect();
        names.extend((0..locals).map(|i| format!("l{i}")));
        let mut scope = Scope { names, counters: vec![], free_counters: vec![],
                                has_array: helper_array, has_helper: false, helper_params: params,
                                strings: 0, floats: 0, texts: vec![], allow_return: true,
                                in_branch: false };
        let length = 2 + rng.below(4);
        let body = block(&mut rng, &mut scope, length, 2);
        let result = expression(&mut rng, &scope, 3);
        Some((body, result, locals))
    } else {
        None
    };
    let variables = 2 + rng.below(9) as usize;
    let counters = 2usize;
    // Zero to three float variables, declared between the counters and the
    // string pool; when present they feed float expressions, float stores
    // and print_float.
    let float_count = if rng.chance(60) { 1 + rng.below(3) as usize } else { 0 };
    let main_float_inits: Vec<f64> = (0..float_count).map(|_| flit(&mut rng)).collect();
    // Zero to two pooled strings, declared after the counters; the seeds may
    // read them only through the text builtins.
    let string_count = if rng.chance(45) { 1 + rng.below(2) as usize } else { 0 };
    let main_strings: Vec<&'static str> = (0..string_count)
        .map(|_| TEXTS[rng.below(TEXTS.len() as u64) as usize]).collect();
    let mut names: Vec<String> = (0..variables).map(|i| format!("v{i}")).collect();
    names.extend((0..counters).map(|i| format!("k{i}")));
    names.extend((0..float_count).map(|i| format!("f{i}")));
    names.extend((0..string_count).map(|i| format!("s{i}")));
    let main_inits = (0..variables + counters).map(|_| literal(&mut rng)).collect();
    let mut scope = Scope {
        free_counters: (variables..variables + counters).collect(),
        names: names.clone(), counters: vec![], has_array: array, has_helper,
        helper_params: params, strings: string_count, floats: float_count,
        texts: main_strings.clone(), allow_return: false, in_branch: false,
    };
    let length = 4 + rng.below(6);
    let main_body = block(&mut rng, &mut scope, length, 3);
    Program { helper, params, main_names: names, main_inits, main_float_inits,
              main_strings, main_body, array, helper_array }
}

// ---- rendering --------------------------------------------------------------------------

fn render_expr(expr: &Expr, names: &[String], array_name: &str,
               helper_array: bool, out: &mut String) {
    match expr {
        Expr::Lit(value) => write!(out, "{value}").unwrap(),
        Expr::Var(slot) => out.push_str(&names[*slot]),
        Expr::Elem(index) => {
            write!(out, "{array_name}[(").unwrap();
            render_expr(index, names, array_name, helper_array, out);
            out.push_str(") & 7]");
        }
        Expr::Unary(op, operand) => {
            write!(out, "{op}(").unwrap();
            render_expr(operand, names, array_name, helper_array, out);
            out.push(')');
        }
        Expr::Binary(op, left, right) => {
            out.push('(');
            render_expr(left, names, array_name, helper_array, out);
            write!(out, " {op} ").unwrap();
            if matches!(*op, "/" | "%") {
                // A divisor in 1..=16 never traps and never meets i64::MIN / -1.
                // A literal divisor in 1..=15 is already such a divisor: leave
                // it, so generated str_byte bounds survive rendering.
                if let Expr::Lit(value) = right.as_ref() {
                    if (1..=15).contains(value) {
                        render_expr(right, names, array_name, helper_array, out);
                        out.push(')');
                        return;
                    }
                }
                out.push_str("(((");
                render_expr(right, names, array_name, helper_array, out);
                out.push_str(") & 15) + 1)");
            } else {
                render_expr(right, names, array_name, helper_array, out);
            }
            out.push(')');
        }
        Expr::FLit(value) => write!(out, "{value:.2}").unwrap(),
        Expr::FBinary(op, left, right) => {
            out.push('(');
            render_expr(left, names, array_name, helper_array, out);
            write!(out, " {op} ").unwrap();
            if *op == "/" {
                // The divisor never vanishes: it gains one exactly when it
                // reads zero (including -0.00), and adding +0.00 to any other
                // f64 leaves it bit for bit.
                out.push_str("((");
                render_expr(right, names, array_name, helper_array, out);
                out.push_str(") + (((");
                render_expr(right, names, array_name, helper_array, out);
                out.push_str(") == 0.00) as f64))");
            } else {
                render_expr(right, names, array_name, helper_array, out);
            }
            out.push(')');
        }
        Expr::FCmp(op, left, right) => {
            out.push_str("((");
            render_expr(left, names, array_name, helper_array, out);
            write!(out, " {op} ").unwrap();
            render_expr(right, names, array_name, helper_array, out);
            out.push_str("))");
        }
        Expr::Builtin(_, arguments) | Expr::Helper(arguments) => {
            let name = if let Expr::Builtin(name, _) = expr { name } else { "helper" };
            write!(out, "{name}(").unwrap();
            if matches!(expr, Expr::Helper(_)) && helper_array {
                // The array argument is the caller's `arr`, passed by reference.
                out.push_str("arr, ");
            }
            for (index, argument) in arguments.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                render_expr(argument, names, array_name, helper_array, out);
            }
            out.push(')');
        }
    }
}

fn render_block(statements: &[Stmt], names: &[String], array_name: &str,
                helper_array: bool, indent: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    for statement in statements {
        match statement {
            Stmt::Assign(slot, value) => {
                write!(out, "{pad}{} = ", names[*slot]).unwrap();
                render_expr(value, names, array_name, helper_array, out);
                out.push_str(";
");
            }
            Stmt::AssignF(slot, value) => {
                write!(out, "{pad}{} = ", names[*slot]).unwrap();
                render_expr(value, names, array_name, helper_array, out);
                out.push_str(";
");
            }
            Stmt::PrintFloat(value) => {
                write!(out, "{pad}print_float(").unwrap();
                render_expr(value, names, array_name, helper_array, out);
                out.push_str(");
");
            }
            Stmt::Store(index, value) => {
                write!(out, "{pad}{}[(", array_name).unwrap();
                render_expr(index, names, array_name, helper_array, out);
                out.push_str(") & 7] = ");
                render_expr(value, names, array_name, helper_array, out);
                out.push_str(";
");
            }
            Stmt::Print(value) => {
                write!(out, "{pad}print(").unwrap();
                render_expr(value, names, array_name, helper_array, out);
                out.push_str(");
");
            }
            Stmt::Return(value) => {
                write!(out, "{pad}return ").unwrap();
                render_expr(value, names, array_name, helper_array, out);
                out.push_str(";
");
            }
            Stmt::If(condition, then_block, else_block) => {
                write!(out, "{pad}if ").unwrap();
                render_expr(condition, names, array_name, helper_array, out);
                out.push_str(" {
");
                render_block(then_block, names, array_name, helper_array, indent + 4, out);
                if else_block.is_empty() {
                    writeln!(out, "{pad}}}").unwrap();
                } else {
                    writeln!(out, "{pad}}} else {{").unwrap();
                    render_block(else_block, names, array_name, helper_array, indent + 4, out);
                    writeln!(out, "{pad}}}").unwrap();
                }
            }
            Stmt::Counted(counter, start, trips, body) => {
                let name = &names[*counter];
                writeln!(out, "{pad}{name} = {start};").unwrap();
                writeln!(out, "{pad}while {name} < {} {{", start + trips).unwrap();
                render_block(body, names, array_name, helper_array, indent + 4, out);
                writeln!(out, "{pad}    {name} = {name} + 1;").unwrap();
                writeln!(out, "{pad}}}").unwrap();
            }
        }
    }
}

fn render(program: &Program) -> String {
    let mut out = String::new();
    if let Some((body, result, locals)) = &program.helper {
        let params = program.params;
        let mut names: Vec<String> = (0..params).map(|i| format!("p{i}")).collect();
        names.extend((0..*locals).map(|i| format!("l{i}")));
        let q = if program.helper_array { "q: [8]i64, " } else { "" };
        let signature: Vec<String> = (0..params).map(|i| format!("p{i}: i64")).collect();
        writeln!(out, "fn helper({}{}) -> i64 {{", q, signature.join(", ")).unwrap();
        for (index, name) in names.iter().enumerate().skip(params) {
            writeln!(out, "    var {name}: i64 = p{};", (index - params) % params).unwrap();
        }
        render_block(body, &names, "q", program.helper_array, 4, &mut out);
        out.push_str("    return ");
        render_expr(result, &names, "q", program.helper_array, &mut out);
        out.push_str(";\n}\n");
    }
    out.push_str("fn main() -> i64 {\n");
    for (name, value) in program.main_names.iter().zip(&program.main_inits) {
        writeln!(out, "    var {name}: i64 = {value};").unwrap();
    }
    let float_count = program.main_float_inits.len();
    let float_base = program.main_names.len() - program.main_strings.len() - float_count;
    for (index, value) in program.main_float_inits.iter().enumerate() {
        writeln!(out, "    var {}: f64 = {value:.2};", program.main_names[float_base + index]).unwrap();
    }
    if program.array {
        out.push_str("    var arr: [8]i64 = [0; 8];\n");
    }
    for (index, text) in program.main_strings.iter().enumerate() {
        writeln!(out, "    var s{index}: i64 = \"{text}\";").unwrap();
    }
    render_block(&program.main_body, &program.main_names, "arr",
                 program.helper_array, 4, &mut out);
    let numeric = program.main_names.len() - program.main_strings.len() - float_count;
    for name in &program.main_names[..numeric] {
        writeln!(out, "    print({name});").unwrap();
    }
    for index in 0..float_count {
        writeln!(out, "    print_float({});", program.main_names[float_base + index]).unwrap();
    }
    for index in 0..program.main_strings.len() {
        writeln!(out, "    print(str_len(s{index}));").unwrap();
    }
    if program.array {
        for index in 0..8 {
            writeln!(out, "    print(arr[{index}]);").unwrap();
        }
    }
    out.push_str("    return 0;\n}\n");
    out
}

// ---- reference evaluation (SPEC Ã‚Â§7) -----------------------------------------------------

struct Machine<'a> {
    program: &'a Program,
    output: Vec<String>,
}

/// The float printer's algorithm, bit for bit: scale by 10^6 in f64, truncate
/// toward zero, then lay out sign, integer part and six digits.
fn format_float(value: f64) -> String {
    let scaled = (value * 1e6) as i64;
    let negative = scaled < 0;
    let magnitude = scaled.unsigned_abs();
    let integer = magnitude / 1_000_000;
    let fraction = magnitude % 1_000_000;
    format!("{}{integer}.{fraction:06}", if negative { "-" } else { "" })
}

impl Machine<'_> {
    /// Evaluates a float expression; float expressions are pure, so the
    /// double rendering of the division guard cannot change any observation.
    fn eval_f(&mut self, expr: &Expr, vars: &[i64], fvars: &[f64],
              arr: &mut [i64; 8]) -> f64 {
        match expr {
            Expr::FLit(value) => *value,
            Expr::Var(slot) => fvars[*slot - (self.program.main_names.len()
                - self.program.main_strings.len() - fvars.len())],
            Expr::Unary("-", operand) => -self.eval_f(operand, vars, fvars, arr),
            Expr::FBinary(op, left, right) => {
                let a = self.eval_f(left, vars, fvars, arr);
                let b = self.eval_f(right, vars, fvars, arr);
                match *op {
                    "+" => a + b,
                    "-" => a - b,
                    "*" => a * b,
                    _ => a / if b == 0.0 { 1.0 } else { b },
                }
            }
            other => unreachable!("an integer expression in float position"),
        }
    }

    fn eval(&mut self, expr: &Expr, vars: &[i64], fvars: &[f64], arr: &mut [i64; 8]) -> i64 {
        match expr {
            Expr::Lit(value) => *value,
            Expr::Var(slot) => vars[*slot],
            Expr::FLit(_) => unreachable!("a float literal in an integer expression"),
            Expr::FBinary(..) => unreachable!("float arithmetic in an integer expression"),
            Expr::FCmp(op, left, right) => {
                let a = self.eval_f(left, vars, fvars, arr);
                let b = self.eval_f(right, vars, fvars, arr);
                match *op {
                    "==" => (a == b) as i64,
                    "!=" => (a != b) as i64,
                    "<" => (a < b) as i64,
                    "<=" => (a <= b) as i64,
                    ">" => (a > b) as i64,
                    _ => (a >= b) as i64,
                }
            }
            Expr::Elem(index) => arr[(self.eval(index, vars, fvars, arr) & 7) as usize],
            Expr::Unary(op, operand) => {
                let value = self.eval(operand, vars, fvars, arr);
                match *op {
                    "-" => value.wrapping_neg(),
                    "~" => !value,
                    _ => (value == 0) as i64,
                }
            }
            Expr::Binary(op, left, right) => {
                let a = self.eval(left, vars, fvars, arr);
                if *op == "&&" {
                    return (a != 0 && self.eval(right, vars, fvars, arr) != 0) as i64;
                }
                if *op == "||" {
                    return (a != 0 || self.eval(right, vars, fvars, arr) != 0) as i64;
                }
                let b = self.eval(right, vars, fvars, arr);
                // The renderer leaves a literal divisor in 1..=15 untouched;
                // every other divisor is wrapped into 1..=16. The oracle must
                // divide by exactly what the rendered program divides by.
                let wrapped = match right.as_ref() {
                    Expr::Lit(value) if (1..=15).contains(value) => *value,
                    _ => (b & 15) + 1,
                };
                match *op {
                    "+" => a.wrapping_add(b),
                    "-" => a.wrapping_sub(b),
                    "*" => a.wrapping_mul(b),
                    "&" => a & b,
                    "|" => a | b,
                    "^" => a ^ b,
                    "<<" => a.wrapping_shl((b & 63) as u32),
                    ">>" => a.wrapping_shr((b & 63) as u32),
                    "/" => a / wrapped,
                    "%" => a % wrapped,
                    "==" => (a == b) as i64,
                    "!=" => (a != b) as i64,
                    "<" => (a < b) as i64,
                    "<=" => (a <= b) as i64,
                    ">" => (a > b) as i64,
                    _ => (a >= b) as i64,
                }
            }
            Expr::Builtin(name, arguments) => {
                // The text builtins read pooled strings; their slot sits past
                // the numeric vars, and the pool is per program.
                if text_builtin(name) {
                    let base = self.program.main_names.len()
                        - self.program.main_strings.len();
                    let Expr::Var(text_slot) = &arguments[0] else { unreachable!() };
                    let bytes = self.program.main_strings[text_slot - base].as_bytes();
                    match *name {
                        "str_len" => return bytes.len() as i64,
                        "str_byte" => {
                            let j = self.eval(&arguments[1], vars, fvars, arr);
                            if j < 0 { return -1; }
                            return bytes.get(j as usize)
                                .map(|byte| *byte as i64).unwrap_or(-1);
                        }
                        "str_eq" => {
                            let Expr::Var(other) = &arguments[1] else { unreachable!() };
                            let other = self.program.main_strings[other - base].as_bytes();
                            return (bytes == other) as i64;
                        }
                        "str_cmp" => {
                            let Expr::Var(other) = &arguments[1] else { unreachable!() };
                            let other = self.program.main_strings[other - base].as_bytes();
                            return match bytes.cmp(other) {
                                std::cmp::Ordering::Less => -1,
                                std::cmp::Ordering::Equal => 0,
                                std::cmp::Ordering::Greater => 1,
                            };
                        }
                        "str_chr" => {
                            let byte = (self.eval(&arguments[1], vars, fvars, arr) & 255) as u8;
                            if byte == 0 {
                                return bytes.len() as i64;
                            }
                            return bytes.iter().position(|probe| *probe == byte)
                                .map(|at| at as i64).unwrap_or(-1);
                        }
                        "str_rchr" => {
                            let byte = (self.eval(&arguments[1], vars, fvars, arr) & 255) as u8;
                            if byte == 0 {
                                return bytes.len() as i64;
                            }
                            return bytes.iter().rposition(|probe| *probe == byte)
                                .map(|at| at as i64).unwrap_or(-1);
                        }
                        "str_starts_with" => {
                            let Expr::Var(other) = &arguments[1] else { unreachable!() };
                            let other = self.program.main_strings[other - base].as_bytes();
                            return bytes.starts_with(other) as i64;
                        }
                        "str_ends_with" => {
                            let Expr::Var(other) = &arguments[1] else { unreachable!() };
                            let other = self.program.main_strings[other - base].as_bytes();
                            return bytes.ends_with(other) as i64;
                        }
                        _ => {
                            let Expr::Var(other) = &arguments[1] else { unreachable!() };
                            let other = self.program.main_strings[other - base].as_bytes();
                            if other.is_empty() {
                                return 0;
                            }
                            return bytes.windows(other.len())
                                .position(|window| window == other)
                                .map(|at| at as i64).unwrap_or(-1);
                        }
                    }
                }
                let x = self.eval(&arguments[0], vars, fvars, arr) as u64;
                match *name {
                    "popcount" => x.count_ones() as i64,
                    "clz" => x.leading_zeros() as i64,
                    "ctz" => x.trailing_zeros() as i64,
                    "bswap" => x.swap_bytes() as i64,
                    "abs" => (x as i64).wrapping_abs() as i64,
                    "sign" => (x as i64).signum() as i64,
                    "min" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr);
                        (x as i64).min(y as i64) as i64
                    }
                    "max" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr);
                        (x as i64).max(y as i64) as i64
                    }
                    "saturating_abs" => (x as i64).saturating_abs() as i64,
                    "saturating_add" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr) as i64;
                        (x as i64).saturating_add(y) as i64
                    }
                    "saturating_sub" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr) as i64;
                        (x as i64).saturating_sub(y) as i64
                    }
                    "saturating_mul" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr) as i64;
                        (x as i64).saturating_mul(y) as i64
                    }
                    "abs_diff" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr);
                        (x as i64).abs_diff(y) as i64
                    }
                    "saturating_div" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr) as i64;
                        if y == 0 {
                            0
                        } else {
                            (x as i64).saturating_div(y) as i64
                        }
                    }
                    "rotr" => {
                        let n = self.eval(&arguments[1], vars, fvars, arr);
                        x.rotate_right((n & 63) as u32) as i64
                    }
                    "isqrt" => {
                        let v = x as i64;
                        if v < 0 {
                            0
                        } else {
                            let mut r = (v as f64).sqrt() as i64;
                            while r > 0 && (r as i128) * (r as i128) > v as i128 {
                                r -= 1;
                            }
                            while ((r + 1) as i128) * ((r + 1) as i128) <= v as i128 {
                                r += 1;
                            }
                            r
                        }
                    }
                    "lcm" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr) as i64;
                        let mut a = (x as i64).unsigned_abs();
                        let b = y.unsigned_abs();
                        let mut c = a;
                        let mut d = b;
                        while d != 0 {
                            let t = c % d;
                            c = d;
                            d = t;
                        }
                        if c == 0 {
                            0
                        } else {
                            a /= c;
                            a.wrapping_mul(b) as i64
                        }
                    }
                    "gcd" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr) as i64;
                        let mut a = (x as i64).unsigned_abs();
                        let mut b = y.unsigned_abs();
                        while b != 0 {
                            let t = a % b;
                            a = b;
                            b = t;
                        }
                        a as i64
                    }
                    "pow" => {
                        // Match Cairn's full-width i64 exponent, not just u32.
                        let mut e = self.eval(&arguments[1], vars, fvars, arr) as i64;
                        if e < 0 {
                            0
                        } else {
                            let mut base = x as i64;
                            let mut result: i64 = 1;
                            while e > 0 {
                                if e & 1 == 1 {
                                    result = result.wrapping_mul(base);
                                }
                                base = base.wrapping_mul(base);
                                e >>= 1;
                            }
                            result
                        }
                    }
                    "clamp" => {
                        let lo = self.eval(&arguments[1], vars, fvars, arr);
                        let hi = self.eval(&arguments[2], vars, fvars, arr);
                        (x as i64).max(lo as i64).min(hi as i64) as i64
                    }
                    "mulhi" => {
                        let y = self.eval(&arguments[1], vars, fvars, arr);
                        (((x as i64 as i128) * (y as i128)) >> 64) as i64
                    }
                    _ => {
                        let n = self.eval(&arguments[1], vars, fvars, arr);
                        x.rotate_left((n & 63) as u32) as i64
                    }
                }
            }
            Expr::Helper(arguments) => {
                let values: Vec<i64> =
                    arguments.iter().map(|argument| self.eval(argument, vars, fvars, arr)).collect();
                let (body, result, locals) = self.program.helper.as_ref().unwrap();
                // The q parameter aliases the caller array, so the helper's
                // element writes persist after the call (reference semantics).
                // q itself takes no frame slot: the generated helper's variable
                // slots are the scalars p0.. then the locals l0..
                let mut frame = values.clone();
                frame.extend((0..*locals).map(|index| values[index % values.len()]));
                // The helper is int-only (its scope carries no float slots),
                // so its float frame is always empty.
                let mut no_floats: Vec<f64> = Vec::new();
                if self.program.helper_array {
                    match self.run(body, &mut frame, &mut no_floats, arr) {
                        Some(early) => early,
                        None => self.eval(result, &frame, &no_floats, arr),
                    }
                } else {
                    let mut scratch = [0i64; 8];
                    match self.run(body, &mut frame, &mut no_floats, &mut scratch) {
                        Some(early) => early,
                        None => self.eval(result, &frame, &no_floats, &mut scratch),
                    }
                }
            }
        }
    }

    /// Runs statements; `Some(value)` when a `return` ended the function early.
    fn run(&mut self, statements: &[Stmt], vars: &mut Vec<i64>, fvars: &mut Vec<f64>,
           arr: &mut [i64; 8]) -> Option<i64> {
        for statement in statements {
            match statement {
                Stmt::Assign(slot, value) => vars[*slot] = self.eval(value, vars, fvars, arr),
                Stmt::AssignF(slot, value) => {
                    let base = self.program.main_names.len()
                        - self.program.main_strings.len() - fvars.len();
                    fvars[*slot - base] = self.eval_f(value, vars, fvars, arr);
                }
                Stmt::Store(index, value) => {
                    let at = (self.eval(index, vars, fvars, arr) & 7) as usize;
                    arr[at] = self.eval(value, vars, fvars, arr);
                }
                Stmt::Print(value) => {
                    let value = self.eval(value, vars, fvars, arr);
                    self.output.push(value.to_string());
                }
                Stmt::PrintFloat(value) => {
                    let value = self.eval_f(value, vars, fvars, arr);
                    self.output.push(format_float(value));
                }
                Stmt::Return(value) => return Some(self.eval(value, vars, fvars, arr)),
                Stmt::If(condition, then_block, else_block) => {
                    let taken = if self.eval(condition, vars, fvars, arr) != 0 {
                        then_block
                    } else {
                        else_block
                    };
                    if let Some(early) = self.run(taken, vars, fvars, arr) {
                        return Some(early);
                    }
                }
                Stmt::Counted(counter, start, trips, body) => {
                    vars[*counter] = *start;
                    while vars[*counter] < start + trips {
                        if let Some(early) = self.run(body, vars, fvars, arr) {
                            return Some(early);
                        }
                        vars[*counter] += 1;
                    }
                }
            }
        }
        None
    }
}

fn expected(program: &Program) -> String {
    let mut machine = Machine { program, output: Vec::new() };
    let mut vars = program.main_inits.clone();
    let mut fvars = program.main_float_inits.clone();
    let mut arr = [0i64; 8];
    machine.run(&program.main_body, &mut vars, &mut fvars, &mut arr);
    let mut output = machine.output;
    output.extend(vars.iter().map(|value| value.to_string()));
    // The rendered tail prints print_float for each float variable.
    for value in &fvars {
        output.push(format_float(*value));
    }
    // The rendered tail prints str_len for each string variable.
    for text in &program.main_strings {
        output.push(text.len().to_string());
    }
    if program.array {
        output.extend(arr.iter().map(|value| value.to_string()));
    }
    output.join(" ")
}

// ---- driver -----------------------------------------------------------------------------

fn compiled(source: &Path, optimise: bool) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let binary = root.join("rust/target/debug/cairn-rs").with_extension("exe");
    let mut command = std::process::Command::new(binary);
    command.arg("run").arg(source);
    if !optimise {
        command.arg("--no-optimize");
    }
    let output = command.output().expect("build the Rust binary before running this test");
    let text = String::from_utf8_lossy(&output.stdout);
    let mut words: Vec<&str> = text.split_whitespace().collect();
    if !output.status.success() {
        words.push("<exit>");
        words.push(Box::leak(output.status.to_string().into_boxed_str()));
    }
    words.join(" ")
}

/// The first build mode whose output differs from the reference, with both outputs.
fn mismatch(program: &Program, path: &Path) -> Option<(bool, String, String)> {
    std::fs::write(path, render(program)).unwrap();
    let want = expected(program);
    for optimise in [false, true] {
        let got = compiled(path, optimise);
        if got != want {
            return Some((optimise, want, got));
        }
    }
    None
}

// ---- reduction: shrink a failing program while it still fails ----------------------------

/// Remove the `n`-th statement in pre-order, or inline the `n`-th compound statement.
fn shrink_statement(statements: &mut Vec<Stmt>, n: &mut usize, inline: bool) -> bool {
    for index in 0..statements.len() {
        if *n == 0 {
            if !inline {
                statements.remove(index);
                return true;
            }
            let replacement = match &statements[index] {
                Stmt::If(_, then_block, _) => then_block.clone(),
                Stmt::Counted(_, _, _, body) => body.clone(),
                _ => return false,
            };
            statements.splice(index..=index, replacement);
            return true;
        }
        *n -= 1;
        let children: Vec<&mut Vec<Stmt>> = match &mut statements[index] {
            Stmt::If(_, then_block, else_block) => vec![then_block, else_block],
            Stmt::Counted(_, _, _, body) => vec![body],
            _ => vec![],
        };
        for child in children {
            if shrink_statement(child, n, inline) {
                return true;
            }
        }
    }
    false
}

/// Replace the `n`-th expression node with a child (`variant` > 0) or a zero
/// literal. `fctx` says the expression sits in a float position, so the zero
/// is `0.0` and every child stays float; in an integer position the zero is
/// `0` and no float child may surface, which is why a comparison (int-valued
/// over float operands) offers no child replacement.
fn shrink_expr(expr: &mut Expr, n: &mut usize, variant: usize, fctx: bool) -> bool {
    // A text builtin's arguments are shape-locked: the first is always a
    // pooled string variable, and shrinking could swap in a numeric
    // expression the oracle cannot interpret.
    if let Expr::Builtin(name, _) = expr {
        if text_builtin(name) {
            return false;
        }
    }
    if *n == 0 {
        // A float position shrinks to the float zero; an integer position to
        // the integer zero, so every candidate keeps the program type-correct.
        let int_zero = || if fctx { Expr::FLit(0.0) } else { Expr::Lit(0) };
        let (children, zero) = match expr {
            Expr::Elem(inner) => (vec![(**inner).clone()], Expr::Lit(0)),
            // Unary is polymorphic: its child and its zero share its context.
            Expr::Unary(_, inner) => (vec![(**inner).clone()], int_zero()),
            Expr::Binary(_, left, right) => {
                (vec![(**left).clone(), (**right).clone()], Expr::Lit(0))
            }
            Expr::FBinary(_, left, right) => {
                (vec![(**left).clone(), (**right).clone()], Expr::FLit(0.0))
            }
            // The comparison's children are float: replacing the comparison
            // with one would strand a float in an integer position.
            Expr::FCmp(..) => (vec![], Expr::Lit(0)),
            Expr::Builtin(_, arguments) | Expr::Helper(arguments) => {
                (arguments.clone(), Expr::Lit(0))
            }
            Expr::Lit(0) => return false,
            Expr::FLit(value) if *value == 0.0 => return false,
            Expr::FLit(_) => (vec![], Expr::FLit(0.0)),
            // A bare variable read or a nonzero literal shrinks to zero.
            Expr::Lit(_) | Expr::Var(_) => (vec![], int_zero()),
        };
        *expr = if variant == 0 {
            zero
        } else if let Some(child) = children.into_iter().nth(variant - 1) {
            child
        } else {
            return false;
        };
        return true;
    }
    *n -= 1;
    match expr {
        Expr::Elem(inner) => shrink_expr(inner, n, variant, false),
        Expr::Unary(_, inner) => shrink_expr(inner, n, variant, fctx),
        Expr::Binary(_, left, right) => {
            shrink_expr(left, n, variant, false) || shrink_expr(right, n, variant, false)
        }
        Expr::FBinary(_, left, right) => {
            shrink_expr(left, n, variant, true) || shrink_expr(right, n, variant, true)
        }
        Expr::FCmp(_, left, right) => {
            shrink_expr(left, n, variant, true) || shrink_expr(right, n, variant, true)
        }
        Expr::Builtin(_, arguments) | Expr::Helper(arguments) => {
            arguments.iter_mut().any(|argument| shrink_expr(argument, n, variant, false))
        }
        _ => false,
    }
}

fn shrink_block_exprs(statements: &mut [Stmt], n: &mut usize, variant: usize) -> bool {
    for statement in statements {
        let done = match statement {
            Stmt::Assign(_, value) | Stmt::Print(value) | Stmt::Return(value) => {
                shrink_expr(value, n, variant, false)
            }
            // Float statements root their expressions in float positions.
            Stmt::AssignF(_, value) | Stmt::PrintFloat(value) => {
                shrink_expr(value, n, variant, true)
            }
            Stmt::Store(index, value) => {
                shrink_expr(index, n, variant, false) || shrink_expr(value, n, variant, false)
            }
            Stmt::If(condition, then_block, else_block) => {
                shrink_expr(condition, n, variant, false)
                    || shrink_block_exprs(then_block, n, variant)
                    || shrink_block_exprs(else_block, n, variant)
            }
            Stmt::Counted(_, _, _, body) => shrink_block_exprs(body, n, variant),
        };
        if done {
            return true;
        }
    }
    false
}

/// One candidate edit, numbered `n` within edit kind `kind`; `None` once `n` runs out.
fn candidate(program: &Program, kind: usize, n: usize) -> Option<Program> {
    let mut next = program.clone();
    let mut left = n;
    let done = match kind {
        0 | 1 => shrink_statement(&mut next.main_body, &mut left, kind == 1)
            || next.helper.as_mut().is_some_and(|(body, _, _)| {
                shrink_statement(body, &mut left, kind == 1)
            }),
        _ => {
            let variant = kind - 2;
            shrink_block_exprs(&mut next.main_body, &mut left, variant)
                || next.helper.as_mut().is_some_and(|(body, result, _)| {
                    shrink_block_exprs(body, &mut left, variant)
                        || shrink_expr(result, &mut left, variant, false)
                })
        }
    };
    done.then_some(next)
}

fn count_statements(statements: &[Stmt]) -> usize {
    statements.iter().map(|statement| 1 + match statement {
        Stmt::If(_, then_block, else_block) => {
            count_statements(then_block) + count_statements(else_block)
        }
        Stmt::Counted(_, _, _, body) => count_statements(body),
        _ => 0,
    }).sum()
}

fn count_expr(expr: &Expr) -> usize {
    1 + match expr {
        Expr::Elem(inner) | Expr::Unary(_, inner) => count_expr(inner),
        Expr::Binary(_, left, right) => count_expr(left) + count_expr(right),
        Expr::FBinary(_, left, right) | Expr::FCmp(_, left, right) => {
            count_expr(left) + count_expr(right)
        }
        Expr::Builtin(_, arguments) | Expr::Helper(arguments) => arguments.iter().map(count_expr).sum(),
        _ => 0,
    }
}

fn count_block_exprs(statements: &[Stmt]) -> usize {
    statements.iter().map(|statement| match statement {
        Stmt::Assign(_, value) | Stmt::Print(value) | Stmt::Return(value) => count_expr(value),
        Stmt::AssignF(_, value) | Stmt::PrintFloat(value) => count_expr(value),
        Stmt::Store(index, value) => count_expr(index) + count_expr(value),
        Stmt::If(condition, then_block, else_block) => {
            count_expr(condition) + count_block_exprs(then_block) + count_block_exprs(else_block)
        }
        Stmt::Counted(_, _, _, body) => count_block_exprs(body),
    }).sum()
}

/// How many positions edit kind `kind` can address in `program`.
fn positions(program: &Program, kind: usize) -> usize {
    let helper = program.helper.as_ref();
    if kind < 2 {
        count_statements(&program.main_body)
            + helper.map_or(0, |(body, _, _)| count_statements(body))
    } else {
        count_block_exprs(&program.main_body)
            + helper.map_or(0, |(body, result, _)| count_block_exprs(body) + count_expr(result))
    }
}

/// Greedy delta reduction with a bounded number of compile-and-run trials.
fn reduce(mut program: Program, path: &Path) -> Program {
    const BUDGET: usize = 250;
    let mut trials = 0;
    let mut progress = true;
    while progress && trials < BUDGET {
        progress = false;
        for kind in 0..6 {
            let mut n = 0;
            while n < positions(&program, kind) && trials < BUDGET {
                match candidate(&program, kind, n) {
                    Some(next) => {
                        trials += 1;
                        if mismatch(&next, path).is_some() {
                            program = next;
                            progress = true;
                            continue;
                        }
                    }
                    None => {}
                }
                n += 1;
            }
        }
    }
    program
}

fn check_seeds(seeds: std::ops::Range<u64>) {
    let folder = std::env::temp_dir().join(format!("cairn-differential-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // The seeds are independent and each pays two child processes, so the
    // range splits across the cores: the 1000-seed triage sweep drops from
    // ten minutes toward one, and every generated file name is seed-unique
    // so the shared folder needs no locking.
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let total = seeds.end - seeds.start;
    let per_worker = total.div_ceil(workers as u64);
    let mut chunks: Vec<std::ops::Range<u64>> = Vec::new();
    let mut cursor = seeds.start;
    while cursor < seeds.end {
        let end = (cursor + per_worker).min(seeds.end);
        chunks.push(cursor..end);
        cursor = end;
    }
    let failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = chunks.iter().map(|chunk| {
            let folder = &folder;
            scope.spawn(move || {
                let mut local: Vec<String> = Vec::new();
                for seed in chunk.clone() {
                    let program = generate(seed);
                    let path = folder.join(format!("seed{seed}.crn"));
                    match mismatch(&program, &path) {
                        None => {
                            let _ = std::fs::remove_file(&path);
                        }
                        Some((optimise, want, got)) => {
                            std::fs::write(&path, render(&program)).unwrap();
                            let reduced_path = folder.join(format!("seed{seed}.reduced.crn"));
                            let reduced = reduce(program, &reduced_path);
                            let detail = mismatch(&reduced, &reduced_path)
                                .map(|(mode, want, got)| format!("optimise={mode} want {want} got {got}"))
                                .unwrap_or_default();
                            local.push(format!(
                                "seed {seed} optimise={optimise}: kept {}
  want {want}
  got  {got}
                                     reduced ({detail}):
{}",
                                path.display(), render(&reduced)));
                        }
                    }
                }
                local
            })
        }).collect();
        handles.into_iter().flat_map(|handle| handle.join().unwrap()).collect()
    });
    assert!(failures.is_empty(), "{} mismatches:
{}", failures.len(), failures.join("
"));
}

#[test]
fn random_programs_seeds_0_to_7() {
    check_seeds(0..8);
}

#[test]
fn random_programs_seeds_8_to_15() {
    check_seeds(8..16);
}

#[test]
fn random_programs_seeds_16_to_23() {
    check_seeds(16..24);
}

/// A longer sweep for triage: `cargo test --test differential -- --ignored`.
#[test]
#[ignore]
fn random_programs_wide_sweep() {
    check_seeds(100..1100);
}
