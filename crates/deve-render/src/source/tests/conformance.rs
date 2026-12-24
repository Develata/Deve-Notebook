//! The parse gate of ADR 0022 §4.

use super::rendered;
use comrak::Options;

const SPEC: &str = include_str!("../../../tests/fixtures/commonmark-0.31.2/spec.txt");

struct Example {
    number: usize,
    markdown: String,
    html: String,
}

/// The examples of the specification. A `→` stands for a tab.
fn examples() -> Vec<Example> {
    let fence = "`".repeat(32);
    let open = format!("{fence} example");
    let mut lines = SPEC.lines();
    let mut out = Vec::new();
    while lines.by_ref().any(|l| l == open) {
        let mut until = |end: &str| {
            let part = lines.by_ref().take_while(|l| *l != end);
            part.map(|l| l.replace('→', "\t") + "\n")
                .collect::<String>()
        };
        out.push(Example {
            number: out.len() + 1,
            markdown: until("."),
            html: until(&fence),
        });
    }
    out
}

#[test]
fn base_configuration_matches_all_652_examples() {
    let mut options = Options::default();
    options.render.r#unsafe = true;
    let examples = examples();
    assert_eq!(examples.len(), 652);
    for e in &examples {
        let html = comrak::markdown_to_html(&e.markdown, &options);
        assert_eq!(html, e.html, "example {}", e.number);
    }
}

/// The six examples that the dialect reads differently, by the rule that makes
/// it so. A change here is a change of the dialect (ADR 0022 §7).
const OVERRIDES: [(usize, &str); 6] = [
    // D21: `\[…\]` is display math, here with the content `\\`. `\(\)` has no
    // content, so it stays two escaped characters.
    (
        12,
        "<p>!&quot;#$%&amp;'()*+,-./:;&lt;=&gt;?@\
         <span data-math-style=\"display\">\\\\</span>^_`{|}~</p>\n",
    ),
    // Front matter.
    (96, "<h2>Bar</h2>\n<p>Baz</p>\n"),
    (98, ""),
    // Extended autolinks.
    (
        608,
        "<p>&lt; <a href=\"https://foo.bar\">https://foo.bar</a> &gt;</p>\n",
    ),
    (
        611,
        "<p><a href=\"https://example.com\">https://example.com</a></p>\n",
    ),
    (
        612,
        "<p><a href=\"mailto:foo@bar.example.com\">foo@bar.example.com</a></p>\n",
    ),
];

#[test]
fn product_configuration_matches_646_examples_and_six_overrides() {
    let mut official = 0;
    let mut wrong = Vec::new();
    for e in examples() {
        let expected = match OVERRIDES.iter().find(|(n, _)| *n == e.number) {
            Some((_, html)) => {
                assert_ne!(*html, e.html, "example {} needs no override", e.number);
                (*html).to_owned()
            }
            None => {
                official += 1;
                e.html
            }
        };
        let html = rendered(&e.markdown);
        if html != expected {
            wrong.push(format!(
                "example {}\n{:?}\n{html:?}\n{expected:?}",
                e.number, e.markdown
            ));
        }
    }
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(official, 646);
}
