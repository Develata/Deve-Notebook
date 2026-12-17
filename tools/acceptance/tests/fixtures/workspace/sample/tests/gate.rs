#[test]
fn bound() {
    assert_eq!(include_str!("../../input.txt").trim(), helper::EXPECTED);
    assert!(std::env::var_os("FIXTURE_FAIL").is_none());
}

#[test]
fn bound_suffix() {
    panic!("substring selection");
}

#[test]
fn second() {}

#[test]
#[ignore]
fn ignored() {}

#[test]
#[cfg(feature = "enabled")]
fn gated() {}
