//! P2 M3: a compiler-shaped fragment (bytes -> tokens -> Expr -> value).

use std::path::PathBuf;

fn root() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn binary() -> PathBuf {
    let base = root().join("rust").join("target").join("debug").join("cairn-rs");
    if base.is_file() { base } else { base.with_extension("exe") }
}

fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cairn-compiler-shape-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn run_output(name: &str, source: &str) -> (Option<i32>, String, String) {
    let folder = scratch(name);
    let path = folder.join("program.crn");
    std::fs::write(&path, source).unwrap();
    let output = std::process::Command::new(binary())
        .arg("run").arg(&path)
        .output().expect("build the Rust binary before running this test");
    let _ = std::fs::remove_dir_all(&folder);
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn run_source(name: &str, source: &str) -> String {
    let (code, stdout, stderr) = run_output(name, source);
    assert_eq!(code, Some(0), "stderr: {stderr}");
    stdout
}


const FRAGMENT: &str = "\
enum Token { Num(i64), Plus, Star, End }
enum Expr { Atom(i64), Add(i64, i64), Mul(i64, i64) }

fn token_at(text: []u8, pos: i64) -> Token {
    if pos >= slice_len(text) {
        let end: Token = End();
        return end;
    }
    let byte: i64 = text[pos] as i64;
    if byte >= 48 && byte <= 57 {
        let number: Token = Num(byte - 48);
        return number;
    }
    if byte == 43 {
        let plus: Token = Plus();
        return plus;
    }
    let star: Token = Star();
    return star;
}

fn token_value(token: Token) -> i64 {
    match token {
        Num(n) => { return n; }
        Plus() => { return 0 - 1; }
        Star() => { return 0 - 2; }
        End() => { return 0 - 3; }
    }
}

fn parse(text: []u8, pos: i64) -> Expr {
    let op: Token = token_at(text, pos + 1);
    let left: Token = token_at(text, pos);
    let right: Token = token_at(text, pos + 2);
    let a: i64 = token_value(left);
    let b: i64 = token_value(right);
    match op {
        Plus() => {
            let made: Expr = Add(a, b);
            return made;
        }
        Star() => {
            let made: Expr = Mul(a, b);
            return made;
        }
        Num(n) => {
            let made: Expr = Atom(n);
            return made;
        }
        End() => {
            let made: Expr = Atom(0);
            return made;
        }
    }
}

fn evaluate(node: Expr) -> i64 {
    match node {
        Atom(n) => { return n; }
        Add(x, y) => { return x + y; }
        Mul(x, y) => { return x * y; }
    }
}

fn main() -> i64 {
    let sum: []u8 = b\"3+4\";
    let add: Expr = parse(sum, 0);
    print(evaluate(add));
    let product: []u8 = b\"6*7\";
    let mul: Expr = parse(product, 0);
    print(evaluate(mul));
    let empty: []u8 = b\"\";
    let nothing: Expr = parse(empty, 0);
    print(evaluate(nothing));
    let digits: []u8 = b\"34\";
    let num: Expr = parse(digits, 0);
    print(evaluate(num));
    return 0;
}
";

#[test]
fn bytes_to_tokens_to_expr_to_value() {
    assert_eq!(run_source("pipeline", FRAGMENT), "7\n42\n0\n4\n");
}
