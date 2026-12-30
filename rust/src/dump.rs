//! A canonical text dump of the front end, used by `parity.py` to prove that the Rust compiler
//! accepts the same language as the Python reference: identical tokens, AST shapes, spans and
//! diagnostics. The format is deliberately simple so the Python oracle can reproduce it exactly.

use crate::diagnostics::Span;
use crate::lexer::{tokenize, Token};
use crate::parser::parse;
use crate::syntax::{Block, Expr, Program, Stmt};

fn span(span: Span) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}",
        span.start, span.end, span.line, span.column, span.end_line, span.end_column
    )
}

fn opt(value: Option<String>) -> String {
    value.unwrap_or_else(|| "NONE".to_string())
}

fn expr(node: &Expr) -> String {
    match node {
        Expr::IntLiteral { span: at, value } => format!("INT[{}][{}]", value, span(*at)),
        Expr::FLit { span: at, value } => format!("FLIT[{}][{}]", value, span(*at)),
        Expr::Field { span: at, operand, name, .. } => format!(
            "FIELD[{}][{}]({})",
            span(*at),
            crate::diagnostics::json_string(name),
            expr(operand)
        ),
        Expr::EnumLiteral { span: at, enum_name, variant, arguments, tag, .. } => format!(
            "ENUM[{}][{}][{}][{}]({})",
            span(*at),
            crate::diagnostics::json_string(enum_name),
            crate::diagnostics::json_string(variant),
            tag,
            arguments.iter().map(expr).collect::<Vec<_>>().join(",")
        ),        Expr::StructLiteral { span: at, name, arguments, .. } => format!(
            "STRUCT[{}][{}]({})",
            span(*at),
            crate::diagnostics::json_string(name),
            arguments.iter().map(expr).collect::<Vec<_>>().join(",")
        ),
        Expr::FBinary { span: at, op, children } => {
            let crate::syntax::ExprPair { left, right } = &**children;
            format!(
                "FBINARY[{}][{}]({},{})",
                crate::diagnostics::json_string(op),
                span(*at),
                expr(left),
                expr(right)
            )
        }
        Expr::Cast { span: at, inner, to_float, .. } => format!(
            "CAST[{}][{}]({})",
            to_float,
            span(*at),
            expr(inner)
        ),
        Expr::StrLiteral { span: at, text, .. } => {
            format!("STR[{}][{}]", crate::diagnostics::json_string(text), span(*at))
        }
        Expr::Name { span: at, name, slot } => {
            format!("NAME[{}][{}][{}]", crate::diagnostics::json_string(name), slot, span(*at))
        }
        Expr::Unary { span: at, op, operand } => format!(
            "UNARY[{}][{}]({})",
            crate::diagnostics::json_string(op),
            span(*at),
            expr(operand)
        ),
        Expr::Binary {span: at, op, children} => { let crate::syntax::ExprPair { left: left, right: right } = &**children; format!(
            "BINARY[{}][{}]({},{})",
            crate::diagnostics::json_string(op),
            span(*at),
            expr(left),
            expr(right)
        ) },
        Expr::Parens { span: at, inner } => format!("PARENS[{}]({})", span(*at), expr(inner)),
        Expr::Call { span: at, name, arguments } => format!(
            "CALL[{}][{}]({})",
            crate::diagnostics::json_string(name),
            span(*at),
            arguments.iter().map(expr).collect::<Vec<_>>().join(",")
        ),
        Expr::ArrayLiteral { span: at, elements } => format!(
            "ARRAY[{}]({})",
            span(*at),
            elements.iter().map(expr).collect::<Vec<_>>().join(",")
        ),
        Expr::ArrayFill { span: at, value, count } => {
            let element = expr(value);
            let mut body = String::with_capacity(element.len() * count + count - 1);
            for index in 0..*count {
                if index > 0 { body.push(','); }
                body.push_str(&element);
            }
            format!("ARRAY[{}]({})", span(*at), body)
        }
        Expr::Index { span: at, operand, index, slot, size, .. } => format!(
            "INDEX[{},{}][{}]({},{})",
            slot,
            size,
            span(*at),
            expr(operand),
            expr(index)
        ),
        Expr::Try { span: at, inner } => format!("TRY[{}]({})", span(*at), expr(inner)),
        Expr::FnRef { span: at, name } => format!(
            "FNREF[{}][{}]",
            crate::diagnostics::json_string(name),
            span(*at)
        ),
        Expr::IndirectCall { span: at, slot, arguments, signature } => format!(
            "CALLPTR[{},{}][{}]({})",
            slot,
            crate::diagnostics::json_string(signature),
            span(*at),
            arguments.iter().map(expr).collect::<Vec<_>>().join(",")
        ),
    }
}

fn block(node: &Block) -> String {
    format!(
        "BLOCK[{}]({})",
        span(node.span),
        node.statements.iter().map(stmt).collect::<Vec<_>>().join("|")
    )
}

fn stmt(node: &Stmt) -> String {
    match node {
        Stmt::Block(inner) => block(inner),
        Stmt::Let { span: at, name, mutable, value, slot, array_size, type_name } => format!(
            "LET[{},{},{},{},{}][{}]({})",
            crate::diagnostics::json_string(name),
            mutable,
            crate::diagnostics::json_string(type_name),
            slot,
            opt(array_size.map(|size| size.to_string())),
            span(*at),
            expr(value)
        ),
        Stmt::Assign { span: at, name, value, slot, index, temp_slot, array_size, .. } => format!(
            "ASSIGN[{},{},{},{}][{}]({},{})",
            crate::diagnostics::json_string(name),
            slot,
            opt(temp_slot.map(|slot| slot.to_string())),
            opt(array_size.map(|size| size.to_string())),
            span(*at),
            opt(index.as_deref().map(expr)),
            expr(value)
        ),
        Stmt::If { span: at, condition, then_block, else_block } => format!(
            "IF[{}]({},{},{})",
            span(*at),
            expr(condition),
            block(then_block),
            opt(else_block.as_deref().map(block))
        ),
        Stmt::While { span: at, condition, body, countdown } => format!(
            "WHILE[{}][{}]({},{})",
            countdown,
            span(*at),
            expr(condition),
            block(body)
        ),
        Stmt::For { span: at, name, start, end, inclusive, body, slot } => format!(
            "FOR[{},{},{}][{}]({},{},{})",
            crate::diagnostics::json_string(name),
            inclusive,
            slot,
            span(*at),
            expr(start),
            expr(end),
            block(body)
        ),
        Stmt::Return { span: at, value } => format!("RETURN[{}]({})", span(*at), expr(value)),
        Stmt::Break { span: at } => format!("BREAK[{}]", span(*at)),
        Stmt::Continue { span: at } => format!("CONTINUE[{}]", span(*at)),
        Stmt::Match { span: at, scrutinee, arms, tag_slot, payload_slots } => format!(
            "MATCH[{}][{}][{}]({},{})",
            span(*at),
            tag_slot,
            payload_slots,
            expr(scrutinee),
            arms.iter().map(|arm| format!(
                "ARM[{}][{}][{}]({})",
                crate::diagnostics::json_string(&arm.variant),
                arm.tag,
                arm.bindings.iter().map(|b| crate::diagnostics::json_string(b)).collect::<Vec<_>>().join(","),
                block(&arm.body),
            )).collect::<Vec<_>>().join(",")
        ),        Stmt::ExprStmt { span: at, expression } => {
            format!("EXPRSTMT[{}]({})", span(*at), expr(expression))
        }
    }
}

pub fn program_dump(node: &Program) -> String {
    format!(
        "PROGRAM[{}]({})",
        span(node.span),
        node.functions
            .iter()
            .map(|function| format!(
                "FN[{},{},{}][{}](PARAMS({}),BODY({}))",
                crate::diagnostics::json_string(&function.name),
                crate::diagnostics::json_string(&function.return_type),
                function.slots,
                span(function.span),
                function
                    .parameters
                    .iter()
                    .map(|parameter| format!(
                        "PARAM[{},{},{}][{}]",
                        crate::diagnostics::json_string(&parameter.name),
                        crate::diagnostics::json_string(&parameter.type_name),
                        parameter.slot,
                        span(parameter.span)
                    ))
                    .collect::<Vec<_>>()
                    .join("|"),
                block(&function.body)
            ))
            .collect::<Vec<_>>()
            .join("|")
    )
}

/// Render an already-tokenized stream, one `TOK[...]` line per token including the final `eof`.
fn token_dump_tokens(tokens: &[Token]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(tokens.len() * 64);
    for (index, token) in tokens.iter().enumerate() {
        if index > 0 { out.push('\n'); }
        write!(out, "TOK[").unwrap();
        crate::diagnostics::write_json_string(token.kind, &mut out);
        out.push(',');
        crate::diagnostics::write_json_string(&token.text, &mut out);
        write!(out, ",{},{}]", token.value, span(token.span)).unwrap();
    }
    out
}

/// Tokens of one source text, one `TOK[...]` line per token including the final `eof`.
pub fn token_dump(source: &str, path: &str) -> Result<String, crate::diagnostics::DiagnosticError> {
    Ok(token_dump_tokens(&tokenize(source, path)?))
}

/// The canonical front-end dump of one source text: tokens, then the AST or every diagnostic.
pub fn dump_source(source: &str, path: &str) -> String {
    let mut lines = Vec::new();
    let tokens = match tokenize(source, path) {
        Ok(tokens) => tokens,
        Err(error) => {
            for diagnostic in &error.diagnostics {
                lines.push(format!(
                    "ERROR[{},{},{},{}]",
                    crate::diagnostics::json_string(&diagnostic.code),
                    crate::diagnostics::json_string(&diagnostic.message),
                    crate::diagnostics::json_string(&diagnostic.fix),
                    span(diagnostic.span)
                ));
            }
            return lines.join("\n") + "\n";
        }
    };
    lines.push(token_dump_tokens(&tokens));
    match crate::parser::Parser::new(tokens, path).parse_program() {
        Ok(mut program) => {
            lines.push(program_dump(&program));
            match crate::sema::analyze(&mut program, path) {
                Ok(()) => lines.push(format!("SEMA_OK({})", program_dump(&program))),
                Err(error) => {
                    for diagnostic in &error.diagnostics {
                        lines.push(format!(
                            "ERROR[{},{},{},{}]",
                            crate::diagnostics::json_string(&diagnostic.code),
                            crate::diagnostics::json_string(&diagnostic.message),
                            crate::diagnostics::json_string(&diagnostic.fix),
                            span(diagnostic.span)
                        ));
                    }
                }
            }
        }
        Err(error) => {
            for diagnostic in &error.diagnostics {
                lines.push(format!(
                    "ERROR[{},{},{},{}]",
                    crate::diagnostics::json_string(&diagnostic.code),
                    crate::diagnostics::json_string(&diagnostic.message),
                    crate::diagnostics::json_string(&diagnostic.fix),
                    span(diagnostic.span)
                ));
            }
        }
    }
    lines.join("\n") + "\n"
}