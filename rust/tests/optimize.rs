//! Optimizer core tests ported from `tests/test_optimize.py` and `tests/test_magic_division.py`.

use cairn_rs::optimize::{self, Optimizer};
use cairn_rs::parser::parse;
use cairn_rs::sema::analyze;
use cairn_rs::syntax::Expr;

fn analysed(source: &str) -> cairn_rs::syntax::Program {
    let mut program = parse(source, "<source>").unwrap();
    analyze(&mut program, "<source>").unwrap();
    program
}

#[test]
fn wrapping_and_truncating_division() {
    assert_eq!(optimize::wrap(i128::from(optimize::INT64_MAX) + 1), optimize::INT64_MIN);
    assert_eq!(optimize::truncate_division(-7, 2), -3);
    assert_eq!(optimize::truncate_division(7, -2), -3);
    assert_eq!(optimize::truncate_division(-7, -2), 3);
}

#[test]
fn folds_constants_without_changing_behaviour() {
    assert_eq!(optimize::fold_constant("+", 1, 2), Some(3));
    assert_eq!(optimize::fold_constant("*", 9_223_372_036_854_775_807, 2), Some(-2));
    assert_eq!(optimize::fold_constant("/", -7, 2), Some(-3));
    assert_eq!(optimize::fold_constant("%", -7, 2), Some(-1));
    assert_eq!(optimize::fold_constant("/", 1, 0), None);
    assert_eq!(optimize::fold_constant("/", optimize::INT64_MIN, -1), None);
    assert_eq!(optimize::fold_constant("<<", 1, 64), Some(1));
    assert_eq!(optimize::fold_constant(">>", -8, 1), Some(-4));
    assert_eq!(optimize::fold_constant("&&", 2, 0), Some(0));
    assert_eq!(optimize::fold_constant("unknown", 1, 2), None);
}

#[test]
fn folds_unary_operators() {
    assert_eq!(optimize::fold_unary("-", 7), Some(-7));
    assert_eq!(optimize::fold_unary("~", 0), Some(-1));
    assert_eq!(optimize::fold_unary("!", 0), Some(1));
    assert_eq!(optimize::fold_unary("!", 7), Some(0));
    assert_eq!(optimize::fold_unary("unknown", 1), None);
}

#[test]
fn has_call_respects_inline_builtins() {
    let program = analysed("fn main() -> i64 { return rotl(1, 2) + print(1); }");
    let value = match &program.functions[0].body.statements[0] {
        cairn_rs::syntax::Stmt::Return { value, .. } => value,
        _ => panic!("expected a return"),
    };
    let Expr::Binary {children, ..} = value else {
        panic!("expected a binary expression");
    };
        let cairn_rs::syntax::ExprPair { left: left, right: right } = &**children;
    assert!(!optimize::has_call(Some(left), &["rotl"]));
    assert!(optimize::has_call(Some(right), &["rotl"]));
    assert!(optimize::has_call(Some(value), &[]));
}

#[test]
fn may_trap_keeps_division_by_zero() {
    let program = analysed("fn main() -> i64 { return 8 / (1 - 1); }");
    let value = match &program.functions[0].body.statements[0] {
        cairn_rs::syntax::Stmt::Return { value, .. } => value,
        _ => panic!("expected a return"),
    };
    assert!(optimize::may_trap(Some(value)));
}

#[test]
fn folds_a_program_in_place() {
    let program = analysed("fn main() -> i64 { let x: i64 = 2 + 3; return x; }");
    let mut optimizer = Optimizer::new();
    let folded = optimizer.fold_program(&program);
    assert!(optimizer.folded >= 1);
    let cairn_rs::syntax::Stmt::Let { value, .. } = &folded.functions[0].body.statements[0] else {
        panic!("expected a binding");
    };
    assert_eq!(*value, Expr::IntLiteral {
        span: value.span(),
        value: 5,
    });
}

#[test]
fn a_for_loop_lowers_to_a_let_and_a_while() {
    let program = analysed("fn main() -> i64 { var t: i64 = 0; for i in 0..3 { t = t + i; } return t; }");
    let lowered = optimize::lower_for_loops(&program);
    let statements = &lowered.functions[0].body.statements;
    assert!(matches!(statements[1], cairn_rs::syntax::Stmt::Let { mutable: true, .. }));
    assert!(matches!(statements[2], cairn_rs::syntax::Stmt::While { .. }));
    assert!(!statements.iter().any(|statement| matches!(statement, cairn_rs::syntax::Stmt::For { .. })));
}

#[test]
fn copy_propagation_removes_a_single_read_definition() {
    let mut program = analysed(
        "fn main() -> i64 { let a: i64 = 1 + 2; let b: i64 = a; return b; }",
    );
    let applied = optimize::apply_copy_propagation(&mut program);
    assert!(applied >= 1);
    let statements = &program.functions[0].body.statements;
    assert_eq!(statements.len(), 1, "both single-read bindings should be gone");
    let cairn_rs::syntax::Stmt::Return { value, .. } = &statements[0] else {
        panic!("expected the value to be forwarded into the return");
    };
    assert!(matches!(value, Expr::Binary { .. }));
}

#[test]
fn a_single_read_definition_is_forwarded_into_a_call_argument() {
    let mut program = analysed(
        "fn f(x: i64, y: i64) -> i64 { return x + y; } \
         fn main() -> i64 { var i: i64 = 3; var t: i64 = 0; \
         let v: i64 = (i * 7) ^ (i >> 1); t = t + f(v, i + 1); return t; }",
    );
    let applied = optimize::apply_copy_propagation(&mut program);
    assert!(applied >= 1, "the single-read definition was not forwarded");
    let body = &program.functions[1].body;
    assert!(body.statements.iter().all(|statement| {
        !matches!(statement, cairn_rs::syntax::Stmt::Let { name, .. } if name == "v")
    }), "v should no longer be bound");
    let call = body.statements.iter().find_map(|statement| {
        let cairn_rs::syntax::Stmt::Assign { value, .. } = statement else { return None };
        let Expr::Binary {children, ..} = optimize::peel_parens(Some(value)).unwrap() else {
            return None;
        };
            let cairn_rs::syntax::ExprPair { right: right, .. } = &**children;
        match optimize::peel_parens(Some(right)).unwrap() {
            Expr::Call { arguments, .. } => Some(arguments.clone()),
            _ => None,
        }
    }).expect("the call is still in the body");
    assert!(matches!(optimize::peel_parens(Some(&call[0])).unwrap(), Expr::Binary { .. }),
            "the call argument should now hold the forwarded expression");
}

#[test]
fn copy_propagation_rewrites_inside_nested_blocks_without_cloning_them() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; \
         if t == 0 { let v: i64 = 1 + 2; t = t + v; } else { t = t + 5; } \
         return t; }",
    );
    assert!(optimize::apply_copy_propagation(&mut program) >= 1);
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::If { then_block, else_block, .. } = &statements[1] else {
        panic!("expected the if statement to survive");
    };
    assert!(else_block.is_some(), "the else branch must survive untouched");
    assert!(!then_block.statements.iter().any(|statement| {
        matches!(statement, cairn_rs::syntax::Stmt::Let { name, .. } if name == "v")
    }), "the nested single-read binding must be forwarded in place");
    let cairn_rs::syntax::Stmt::Assign { value, .. } = &then_block.statements[0] else {
        panic!("expected the assignment into t");
    };
    let text = format!("{:?}", value);
    assert!(text.contains("op: Op(\"+\")"), "the nested use must hold the forwarded sum: {}", text);
}

#[test]
fn a_definition_is_not_forwarded_past_a_write_to_its_operand() {
    let mut program = analysed(
        "fn main() -> i64 { var i: i64 = 3; var t: i64 = 0; \
         let v: i64 = (i * 7) ^ (i >> 1); i = i + 100; t = t + v; return t; }",
    );
    optimize::apply_copy_propagation(&mut program);
    let body = &program.functions[0].body;
    assert!(body.statements.iter().any(|statement| {
        matches!(statement, cairn_rs::syntax::Stmt::Let { name, .. } if name == "v")
    }), "v reads i, which changes before its only use");
}

#[test]
fn a_single_bit_shift_loop_is_unrolled_by_two_with_a_one_shot_tail() {
    let mut program = analysed(
        "fn main() -> i64 { var x: i64 = 12; \
         while (x & 1) == 0 { x = x >> 1; } return x; }",
    );
    let changed = optimize::apply_shift_loop_unrolling(&mut program);
    assert_eq!(changed, 1, "the loop should be widened exactly once");
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { condition, .. } = &statements[1] else {
        panic!("expected the widened loop");
    };
    assert!(format!("{:?}", condition).contains("IntLiteral"));
    let text = format!("{:?}", condition);
    assert!(text.contains("value: 3"), "the wide test should mask two bits");
    assert!(matches!(&statements[2], cairn_rs::syntax::Stmt::If { .. }),
            "the one-shot tail should be an if");
    let tail = format!("{:?}", statements[2]);
    assert!(tail.contains("value: 1"), "the tail should keep the one-bit test");
}

#[test]
fn the_common_even_loop_unrolls_both_shifts_and_the_counter() {
    let mut program = analysed(
        "fn main() -> i64 { var a: i64 = 8; var b: i64 = 4; var k: i64 = 0; \
         while (a & 1) == 0 && (b & 1) == 0 { a = a >> 1; b = b >> 1; k = k + 1; } \
         return a + b + k; }",
    );
    let changed = optimize::apply_shift_loop_unrolling(&mut program);
    assert_eq!(changed, 1);
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { body, .. } = &statements[3] else {
        panic!("expected the widened loop");
    };
    let text = format!("{:?}", body);
    assert!(text.contains("value: 2"), "both shifts and the counter should step by two");
    assert!(!text.contains("value: 1"), "no one-bit step should remain in the wide body");
}

#[test]
fn a_shift_loop_that_accumulates_a_value_is_left_alone() {
    let mut program = analysed(
        "fn main() -> i64 { var x: i64 = 12; var t: i64 = 0; \
         while (x & 1) == 0 { x = x >> 1; t = t + x; } return t; }",
    );
    let changed = optimize::apply_shift_loop_unrolling(&mut program);
    assert_eq!(changed, 0, "a body with a second effect must not be unrolled");
}

#[test]
fn a_single_return_helper_is_inlined() {
    let mut program = analysed(
        "fn add(a: i64, b: i64) -> i64 { return a + b; } \
         fn main() -> i64 { return add(1, 2); }",
    );
    let changed = optimize::apply_pure_inlining(&mut program);
    assert!(changed >= 1);
    let cairn_rs::syntax::Stmt::Return { value, .. } = &program.functions[1].body.statements[0]
    else {
        panic!("expected a return");
    };
    assert!(matches!(value, Expr::Binary { op, .. } if op == "+"));
}

#[test]
fn a_short_self_recursive_loop_unrolls() {
    let mut program = analysed(
        "fn f(n: i64) -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i < 4 { t = t + f(i); i = i + 1; } return t; } \
         fn main() -> i64 { return f(1); }",
    );
    let changed = optimize::apply_constant_loop_unrolling(&mut program);
    assert!(changed >= 1);
    assert!(!program.functions[0].body.statements.iter().any(|statement| {
        matches!(statement, cairn_rs::syntax::Stmt::While { .. })
    }));
}

#[test]
fn a_dead_counter_loop_becomes_a_countdown_latch() {
    let mut program = analysed(
        "fn main() -> i64 { var i: i64 = 0; var t: i64 = 0; \
         while i < 10 { t = t + 1; i = i + 1; } return t; }",
    );
    let changed = optimize::apply_countdown_latches(&mut program);
    assert!(changed >= 1);
    let cairn_rs::syntax::Stmt::While { condition, body, countdown, .. } =
        &program.functions[0].body.statements[2] else {
        panic!("expected a while loop");
    };
    assert!(*countdown);
    assert!(matches!(condition, Expr::Binary { op, .. } if op == ">"));
    assert_eq!(body.statements.len(), 1);
}

#[test]
fn algebraic_simplification_collects_like_terms() {
    let mut program = analysed(
        "fn main() -> i64 { let i: i64 = 3; return i * 31 + i * 37; }",
    );
    let changed = optimize::apply_algebraic_simplification(&mut program);
    assert!(changed >= 1);
    let cairn_rs::syntax::Stmt::Return { value, .. } = &program.functions[0].body.statements[1]
    else {
        panic!("expected a return");
    };
    assert!(matches!(value, Expr::Binary { op, .. } if op == "*"));
}

#[test]
fn distinct_atomic_operands_skip_chain_collection() {
    let mut program = analysed(
        "fn main() -> i64 { var a: i64 = 1; var b: i64 = 2; \
         a = a + b; a = a + 3; return a; }",
    );
    let before = format!("{:?}", program);
    assert_eq!(optimize::apply_algebraic_simplification(&mut program), 0);
    assert_eq!(format!("{:?}", program), before,
               "two distinct atomic operands must not trigger a rebuild");
}

#[test]
fn repeated_atomic_operands_still_collect() {
    let mut program = analysed(
        "fn main() -> i64 { var a: i64 = 1; a = a + a; return a; }",
    );
    assert!(optimize::apply_algebraic_simplification(&mut program) >= 1,
            "a repeated name must still collect into a scaled term");
}

#[test]
fn a_constant_if_is_replaced_by_its_branch() {
    let program = analysed("fn main() -> i64 { if 0 { return 1; } else { return 2; } }");
    let folded = Optimizer::new().fold_program(&program);
    assert_eq!(folded.functions[0].body.statements.len(), 1);
    assert!(matches!(folded.functions[0].body.statements[0],
                     cairn_rs::syntax::Stmt::Return { .. }));
}

#[test]
fn a_counted_loop_body_is_duplicated_behind_a_shrunk_bound() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i < 10 { t = t + i; i = i + 1; } return t; }",
    );
    let changed = optimize::apply_counted_loop_duplication(&mut program);
    assert_eq!(changed, 1, "the loop should be duplicated exactly once");
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { condition, body, .. } = &statements[2] else {
        panic!("expected the widened loop at index 2");
    };
    let text = format!("{:?}", condition);
    assert!(text.contains("value: 7"), "the wide bound should be three short");
    assert_eq!(body.statements.len(), 8, "four copies of a two-statement body");
    assert!(matches!(&statements[3], cairn_rs::syntax::Stmt::While { .. }),
            "the original loop must follow as the three-shot tail");
    let tail = format!("{:?}", statements[3]);
    assert!(tail.contains("value: 10"), "the tail keeps the original bound");
}

#[test]
fn the_shortest_bodies_are_copied_eight_times() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i < 1000000 { t = (t + i) & 255; i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { condition, body, .. } = &statements[2] else {
        panic!("expected the widened loop at index 2");
    };
    let text = format!("{:?}", condition);
    assert!(text.contains("value: 999993"), "the wide bound should be seven short: {}", text);
    assert_eq!(body.statements.len(), 16, "eight copies of a two-statement body");
    let tail = format!("{:?}", statements[3]);
    assert!(tail.contains("value: 1000000"), "the tail keeps the original bound");
    let masks = body.statements.iter()
        .filter(|statement| format!("{:?}", statement).contains("op: Op(\"&\")"))
        .count();
    assert_eq!(masks, 1, "the eight copies keep exactly one mask");
}

#[test]
fn a_longer_body_is_only_doubled() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var s: i64 = 0; var i: i64 = 0; \
         while i < 20 { t = t + i; s = s ^ t; t = t + s; s = s + 1; t = t ^ 3; \
         i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { body, .. } = &statements[3] else {
        panic!("expected the widened loop at index 3");
    };
    assert_eq!(body.statements.len(), 12,
               "a six-statement body stays at two copies");
}

#[test]
fn a_short_bound_is_only_doubled() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i < 3 { t = t + i; i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { body, .. } = &statements[2] else {
        panic!("expected the widened loop at index 2");
    };
    assert_eq!(body.statements.len(), 4,
               "a bound below the quadruple threshold keeps two copies");
}

#[test]
fn an_inclusive_bound_duplicates_with_the_same_literal() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i <= 10 { t = t + i; i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let wide = format!("{:?}", statements[2]);
    assert!(wide.contains("value: 8"), "i <= 10 widens to i < 8");
}

#[test]
fn a_loop_whose_counter_moves_elsewhere_is_left_alone() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i < 10 { i = i + 1; t = t + i; i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 0);
}

#[test]
fn a_duplicated_pair_masks_a_low_bits_accumulator_once() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i < 10 { t = (t + i) & 255; i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { body, .. } = &statements[2] else {
        panic!("expected the widened loop at index 2");
    };
    let first = format!("{:?}", body.statements[0]);
    let middle = format!("{:?}", body.statements[2]);
    let last = format!("{:?}", body.statements[6]);
    assert!(first.contains("op: Op(\"+\")") && !first.contains("op: Op(\"&\")"),
            "the first update still masks the pair: {}", first);
    assert!(!middle.contains("op: Op(\"&\")"),
            "the middle update still masks its pair: {}", middle);
    assert!(last.contains("op: Op(\"&\")"),
            "the last update must keep the mask: {}", last);
}

#[test]
fn a_pair_mask_is_kept_when_the_next_update_reads_high_bits() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i < 10 { t = (t + (t >> 63)) & 255; i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { body, .. } = &statements[2] else {
        panic!("expected the widened loop at index 2");
    };
    let first = format!("{:?}", body.statements[0]);
    assert!(first.contains("op: Op(\"&\")"),
            "the first mask must stay when the second update reads high bits: {}", first);
}

#[test]
fn only_the_inner_loop_is_duplicated_when_loops_nest() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; var j: i64 = 0; \
         while i < 10 { j = 0; while j < 3 { j = j + 1; } t = t + j; i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let outer = statements.iter().find_map(|statement| {
        let cairn_rs::syntax::Stmt::While { .. } = statement else { return None };
        Some(format!("{:?}", statement))
    }).expect("the outer loop is still in the body");
    assert!(outer.contains("value: 10"),
            "the outer loop keeps its bound because its body holds a loop");
    assert_eq!(outer.matches("value: 3").count(), 1,
               "just the inner loop is widened");
}
#[test]
fn an_invariant_product_is_hoisted_before_the_loop() {
    let mut program = analysed(
        "fn main() -> i64 { var a: [64]i64 = [0; 64]; var y: i64 = 3; var n: i64 = 8; \
         var k: i64 = 0; var sum: i64 = 0; \
         while k < 16 { sum = sum + a[(y * n) + k]; k = k + 1; } return sum; }",
    );
    assert_eq!(optimize::apply_loop_invariant_hoisting(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let hoisted = statements.iter().position(|statement| {
        matches!(statement, cairn_rs::syntax::Stmt::Let { name, .. }
                 if name.starts_with("__invariant_"))
    }).expect("the hoisted local must be inserted");
    let cairn_rs::syntax::Stmt::Let { value, .. } = &statements[hoisted] else {
        unreachable!();
    };
    let text = format!("{:?}", value);
    assert!(text.contains("op: Op(\"*\")"), "the hoisted value must be the product: {}", text);
    assert!(matches!(&statements[hoisted + 1], cairn_rs::syntax::Stmt::While { .. }),
            "the loop must follow the hoisted local");
}

#[test]
fn a_loop_free_program_is_left_byte_for_byte_unchanged_by_hoisting() {
    let mut program = analysed(
        "fn main() -> i64 { var a: i64 = 1; var b: i64 = 2; \
         a = a + b; a = a + b; return a; }",
    );
    let before = format!("{:?}", program);
    assert_eq!(optimize::apply_loop_invariant_hoisting(&mut program), 0);
    assert_eq!(format!("{:?}", program), before,
               "a function with no loop must not have its statement list rebuilt");
}

#[test]
fn a_loop_without_a_product_is_left_byte_for_byte_unchanged_by_hoisting() {
    let mut program = analysed(
        "fn main() -> i64 { var k: i64 = 0; var sum: i64 = 0; \
         while k < 100 { sum = sum + k; k = k + 1; } return sum; }",
    );
    let before = format!("{:?}", program);
    assert_eq!(optimize::apply_loop_invariant_hoisting(&mut program), 0);
    assert_eq!(format!("{:?}", program), before,
               "a loop with no multiplication must not be rebuilt");
}

#[test]
fn a_product_with_the_counter_is_not_hoisted() {
    let mut program = analysed(
        "fn main() -> i64 { var n: i64 = 8; var k: i64 = 0; var sum: i64 = 0; \
         while k < 16 { sum = sum + k * n; k = k + 1; } return sum; }",
    );
    assert_eq!(optimize::apply_loop_invariant_hoisting(&mut program), 0);
}

#[test]
fn a_guarded_invariant_product_is_not_hoisted() {
    let mut program = analysed(
        "fn main() -> i64 { var y: i64 = 3; var n: i64 = 8; var k: i64 = 0; var sum: i64 = 0; \
         while k < 16 { if k == 1 { sum = sum + y * n; } k = k + 1; } return sum; }",
    );
    assert_eq!(optimize::apply_loop_invariant_hoisting(&mut program), 0);
}
#[test]
fn a_variable_scale_product_becomes_a_running_local() {
    let mut program = analysed(
        "fn main() -> i64 { var n: i64 = 8; var k: i64 = 0; var sum: i64 = 0; \
         while k < 1000 { sum = sum + k * n; k = k + 1; } return sum; }",
    );
    assert_eq!(optimize::apply_induction_strength_reduction(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let hoisted = statements.iter().position(|statement| {
        matches!(statement, cairn_rs::syntax::Stmt::Let { name, .. }
                 if name.starts_with("__induction_"))
    }).expect("a running product must be created");
    let cairn_rs::syntax::Stmt::While { body, .. } = &statements[hoisted + 1] else {
        panic!("expected the loop after the running product");
    };
    let text = format!("{:?}", body);
    assert!(!text.contains("op: Op(\"*\")"),
            "the dynamic multiply must leave the body: {}", text);
    assert!(matches!(body.statements.last().unwrap(),
                     cairn_rs::syntax::Stmt::Assign { .. }),
            "the body must still end with the counter step");
}

#[test]
fn a_variable_scale_offset_is_folded_into_the_running_local() {
    let mut program = analysed(
        "fn main() -> i64 { var n: i64 = 8; var x: i64 = 2; var k: i64 = 0; var sum: i64 = 0; \
         while k < 1000 { sum = sum + (k * n + x); k = k + 1; } return sum; }",
    );
    assert_eq!(optimize::apply_induction_strength_reduction(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let hoisted = statements.iter().position(|statement| {
        matches!(statement, cairn_rs::syntax::Stmt::Let { name, .. }
                 if name.starts_with("__induction_"))
    }).expect("a running product must be created");
    let cairn_rs::syntax::Stmt::Let { value, .. } = &statements[hoisted] else {
        unreachable!();
    };
    let text = format!("{:?}", value);
    assert!(text.contains("op: Op(\"*\")"), "the initializer keeps the product: {}", text);
    assert!(text.contains("op: Op(\"+\")"), "the offset is folded in: {}", text);
}

#[test]
fn a_variable_scale_written_in_the_loop_is_refused() {
    let mut program = analysed(
        "fn main() -> i64 { var n: i64 = 8; var k: i64 = 0; var sum: i64 = 0; \
         while k < 1000 { n = n + 1; sum = sum + k * n; k = k + 1; } return sum; }",
    );
    assert_eq!(optimize::apply_induction_strength_reduction(&mut program), 0);
}

#[test]
fn bottom_test_rotation_still_fires_on_a_counted_shift_loop() {
    let mut program = analysed(
        "fn main() -> i64 { var x: i64 = 12; \
         while (x & 1) == 0 { x = x >> 1; } \
         while x != 0 { if x == 0 { break; } x = x + 1; \
         while (x & 1) == 0 { x = x >> 1; } } return x; }",
    );
    assert_eq!(optimize::apply_bottom_test_rotation(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { condition, body, .. } = &statements[1] else {
        panic!("expected the rotated loop to survive");
    };
    assert!(matches!(condition, Expr::IntLiteral { value, .. } if *value == 1),
            "the rotated loop must test a literal true");
    assert_eq!(body.statements.len(), 3, "the trailing shift loop leads the body");
    assert!(matches!(body.statements[0], cairn_rs::syntax::Stmt::While { .. }));
}

#[test]
fn a_multiply_free_program_is_left_byte_for_byte_unchanged() {
    let mut program = analysed(
        "fn main() -> i64 { var a: i64 = 1; var b: i64 = 2; \
         a = a + b; a = a + b; return a; }",
    );
    let before = format!("{:?}", program);
    assert_eq!(optimize::apply_induction_strength_reduction(&mut program), 0);
    assert_eq!(format!("{:?}", program), before,
               "skipping the rebuild must not touch a single statement");
}

#[test]
fn a_multiply_free_loop_is_left_byte_for_byte_unchanged() {
    let mut program = analysed(
        "fn main() -> i64 { var k: i64 = 0; var sum: i64 = 0; \
         while k < 100 { sum = sum + k; k = k + 1; } return sum; }",
    );
    let before = format!("{:?}", program);
    assert_eq!(optimize::apply_induction_strength_reduction(&mut program), 0);
    assert_eq!(format!("{:?}", program), before,
               "a counted loop with no product must pass through unchanged");
}

#[test]
fn a_duplicated_group_shares_its_counter_shift() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i < 100 { t = t + (i >> 3); i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let statements = &program.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::While { body, .. } = &statements[2] else {
        panic!("expected the widened loop at index 2");
    };
    let first = format!("{:?}", body.statements[0]);
    assert!(first.contains("__group_shift_") && first.contains("op: Op(\">>\")"),
            "the group shift must be computed once at the top: {}", first);
    let rest = body.statements[1..].iter()
        .map(|statement| format!("{:?}", statement)).collect::<Vec<_>>().join("");
    assert!(!rest.contains("op: Op(\">>\")"),
            "the copies must read the shared shift: {}", rest);
}

#[test]
fn a_group_shift_is_refused_when_a_group_crosses_a_block() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 1; \
         while i < 100 { t = t + (i >> 3); i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let text = format!("{:?}", program.functions[0].body);
    assert!(!text.contains("__group_shift_"),
            "an unaligned start must not share the shift: {}", text);
}

#[test]
fn a_group_shift_needs_a_power_at_least_the_factor() {
    let mut program = analysed(
        "fn main() -> i64 { var t: i64 = 0; var i: i64 = 0; \
         while i < 100 { t = t + (i >> 2); i = i + 1; } return t; }",
    );
    assert_eq!(optimize::apply_counted_loop_duplication(&mut program), 1);
    let text = format!("{:?}", program.functions[0].body);
    assert!(!text.contains("__group_shift_"),
            "a shift smaller than the group cannot be shared: {}", text);
}

#[test]
fn a_fold_free_body_is_left_untouched() {
    let program = analysed(
        "fn main() -> i64 { var t: i64 = 1; var i: i64 = 0; \
         while i < 40 { t = t * 3 + i; i = i + 1; } return t; }",
    );
    let mut optimizer = Optimizer::new();
    let before = format!("{:?}", program.functions[0].body);
    let folded = optimizer.fold_program(&program);
    assert_eq!(optimizer.folded, 0, "nothing foldable was in the body");
    assert_eq!(format!("{:?}", folded.functions[0].body), before,
               "a fold-free body must pass through unchanged");
}

#[test]
fn a_foldable_body_still_folds_and_counts() {
    let program = analysed(
        "fn main() -> i64 { var t: i64 = 1 + 2; var i: i64 = 0; \
         while i < 40 { t = t * 1 + i; i = i + 1; } return t + 0; }",
    );
    let mut optimizer = Optimizer::new();
    let folded = optimizer.fold_program(&program);
    assert!(optimizer.folded >= 3, "the literal sum, the * 1 and the + 0 must fold");
    let statements = &folded.functions[0].body.statements;
    let cairn_rs::syntax::Stmt::Let { value, .. } = &statements[0] else {
        panic!("expected the first binding");
    };
    assert_eq!(*value, Expr::IntLiteral { span: value.span(), value: 3 },
               "the literal sum must fold to 3");
    let cairn_rs::syntax::Stmt::While { body, .. } = &statements[2] else {
        panic!("expected the loop at index 2");
    };
    let text = format!("{:?}", body);
    assert!(!text.contains("op: Op(\"*\")"),
            "the multiplication by one must fold away: {}", text);
    let text = format!("{:?}", statements[3]);
    assert!(!text.contains("op: Op(\"+\")"),
            "adding zero must fold away: {}", text);
}
