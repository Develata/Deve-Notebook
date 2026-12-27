//! Run the same compiler as build.rs without starting Cargo.
#[path = "../generator.rs"]
mod generator;

use generator::{EN, ZH, generate};

fn fails(en: &str, zh: &str, file: &str, key: &str, reason: &str) {
    let error = generate(en, zh).expect_err("invalid catalogue was accepted");
    assert!(
        error.contains(&format!("{file}: {key}: {reason}")),
        "{error}"
    );
}

#[test]
fn missing_key_is_fatal_in_either_direction() {
    let one = r#""tree.open" = "Open""#;
    fails(one, "", ZH, "tree.open", "missing key");
    fails("", one, EN, "tree.open", "missing key");
    fails("a_b='x'", "a-b='y'", EN, "a-b", "missing key");
}

#[test]
fn rust_names_must_be_valid_and_distinct() {
    for key in ["a.self", "fn", "gen", "_", "9", "a..b", "a.b!", "a.姓"] {
        fails(
            &format!("\"{key}\" = 'x'"),
            "",
            EN,
            key,
            "invalid Rust name",
        );
    }
    fails("a-b='x'\na_b='y'", "", EN, "a_b", "same Rust name as a-b");
    fails("", "a-b='x'\na_b='y'", ZH, "a_b", "same Rust name as a-b");
}

#[test]
fn parameters_must_match() {
    fails("a='{name}'", "a='{title}'", ZH, "a", "parameters differ");
    fails("a='{name}'", "a='x'", ZH, "a", "parameters differ");
    fails(
        "a={one='{count}',other='{name}'}",
        "",
        EN,
        "a",
        "parameters differ between forms",
    );
    fails(
        "",
        "a={macos='x',windows='y',linux='{z}'}",
        ZH,
        "a",
        "parameters differ between forms",
    );
    assert!(generate("a='{a}{b}'", "a='{b}{a}'").is_ok());
}

#[test]
fn malformed_messages_fail_at_the_key() {
    for (value, reason) in [
        ("1", "expected a string or forms"),
        ("'  '", "empty message"),
        ("'{name'", "unmatched brace"),
        ("'}}'", "unmatched brace"),
        ("'{{x}}'", "unmatched brace"),
        ("'{x:02}'", "invalid parameter"),
        ("'{name}{name}'", "repeated parameter"),
        ("{one=2,other='y'}", "one must be a string"),
    ] {
        fails(&format!("a={value}"), "", EN, "a", reason);
    }
    let error = generate("", "broken = ]").unwrap_err();
    assert!(error.contains(ZH) && error.contains("broken"), "{error}");
}

#[test]
fn plurals_are_specific_to_the_language() {
    let plural = "a={one='{count}',other='{count}'}";
    fails("a={other='x'}", "", EN, "a", "missing form one");
    fails("a={one='x'}", "", EN, "a", "missing form other");
    fails(
        "a={one='x',other='y',few='z'}",
        "",
        EN,
        "a",
        "unexpected form few",
    );
    fails("", plural, ZH, "a", "unexpected form one");
    fails("", "a={}", ZH, "a", "missing form other");
    fails("a={one='x',other='y'}", "", EN, "a", "plural needs {count}");
    fails(plural, "a='{count}'", ZH, "a", "different message kind");
    assert!(generate(plural, "a={other='{count}'}").is_ok());
}

#[test]
fn platforms_need_exactly_three_forms() {
    for (value, reason) in [
        ("macos='x',linux='x'", "missing form windows"),
        ("windows='x',linux='x'", "missing form macos"),
        ("macos='x',windows='x'", "missing form linux"),
        (
            "macos='x',windows='x',linux='x',ios='x'",
            "unexpected form ios",
        ),
        ("macos='x',other='x'", "unexpected form other"),
    ] {
        let bad = format!("a={{{value}}}");
        fails(&bad, "", EN, "a", reason);
        fails("", &bad, ZH, "a", reason);
    }
    let all = "a={macos='x',windows='y',linux='z'}";
    fails("a='x'", all, ZH, "a", "different message kind");
    assert!(generate(all, all).is_ok());
}
