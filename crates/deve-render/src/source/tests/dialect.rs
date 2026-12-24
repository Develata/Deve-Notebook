//! The rules of ADR 0022 §4 that comrak does not follow by itself, and the
//! gate cases of that ADR which concern parsing.

use comrak::Arena;

use super::{checked, document, rendered};
use crate::source::{
    dialect,
    model::{Kind, What},
};

/// `<p>…</p>` around `inner`.
fn p(inner: &str) -> String {
    format!("<p>{inner}</p>\n")
}

fn math(tex: &str) -> String {
    format!("<span data-math-style=\"inline\">{tex}</span>")
}

fn display(tex: &str) -> String {
    format!("<span data-math-style=\"display\">{tex}</span>")
}

/// What comrak says with the same options, and without the adapter.
fn comrak_alone(text: &str) -> String {
    let mut options = dialect::options();
    options.parse.escaped_char_spans = false;
    options.render.r#unsafe = true;
    comrak::markdown_to_html(text, &options)
}

// ---- Formulas ----

#[test]
fn unicode_whitespace_beside_a_dollar_gives_text() {
    // The four inputs of the gate, and two characters more that comrak 1.4.0
    // does not count as blank.
    for text in [
        "$\u{a0}x$",
        "$\u{3000}x$",
        "$x\u{a0}$",
        "$x\u{3000}$",
        "$\u{b}x$",
        "$x\u{c}$",
    ] {
        assert_eq!(rendered(text), p(text));
        // Control: without the adapter each of them is a formula.
        assert!(comrak_alone(text).contains("data-math"), "{text:?}");
    }
    assert_eq!(rendered("$x$"), p(&math("x")));
    assert_eq!(rendered("$x$2"), p("$x$2"));
    assert_eq!(rendered("$x $"), p("$x $"));
}

#[test]
fn the_text_after_a_wrong_formula_is_read_again() {
    for (text, want, parses) in [
        ("$\u{a0}x$y$", format!("$\u{a0}x{}", math("y")), 2),
        ("$x\u{a0}$y$", format!("$x\u{a0}{}", math("y")), 2),
        // The first `$` has failed at the second one; it must not pair with the
        // third when the second is taken away.
        ("$a $\u{a0}b$ c", "$a $\u{a0}b$ c".to_owned(), 2),
        // What the wrong formula had swallowed.
        (
            "$\u{a0}*x*$y$ `z`",
            format!("$\u{a0}<em>x</em>{} <code>z</code>", math("y")),
            2,
        ),
        // A target that holds a `$`.
        (
            "$\u{a0}[a](u$v)",
            "$\u{a0}<a href=\"u$v\">a</a>".to_owned(),
            2,
        ),
        // A `$` in an address before it, which is masked with the others.
        (
            "http://a.b/$\u{a0}> $\u{a0}x$",
            "<a href=\"http://a.b/$%C2%A0%3E\">http://a.b/$\u{a0}&gt;</a> $\u{a0}x$".to_owned(),
            2,
        ),
        (
            "http://a.b/$ $\u{a0}x$",
            "<a href=\"http://a.b/$\">http://a.b/$</a> $\u{a0}x$".to_owned(),
            2,
        ),
        ("a $x$ b", format!("a {} b", math("x")), 1),
    ] {
        assert_eq!(rendered(text), p(&want), "{text:?}");
        assert_eq!(document(text).work().parses, parses, "{text:?}");
    }
}

#[test]
fn a_label_keeps_its_link() {
    // The label is `x $y`. Taking its `$` away would lose the link, so the
    // wrong formula after it becomes text where it stands.
    let text = "[x $y] $\u{a0}z$\n\n[x $y]: /u\n";
    assert_eq!(rendered(text), p("<a href=\"/u\">x $y</a> $\u{a0}z$"));
    let text = "[x $\u{a0}y$]\n\n[x $\u{a0}y$]: /u\n";
    assert_eq!(rendered(text), p("<a href=\"/u\">x $\u{a0}y$</a>"));
}

#[test]
fn the_number_of_parses_is_bounded() {
    // Every pair is wrong, and each parse finds the first one that is left.
    let text = "$\u{a0}x$y ".repeat(40);
    let document = checked(&text);
    assert_eq!(document.work().parses, dialect::MAX_PARSES);
    // Whatever is left becomes text where it stands: nothing wrong is accepted.
    assert!(!rendered(&text).contains("\">\u{a0}"));
    // One wrong pair in each of many paragraphs costs one parse more, not many.
    let text = "$\u{a0}x$\n\n".repeat(40);
    assert_eq!(checked(&text).work().parses, 2);
}

/// Which `$` are math, by the text of ADR 0022 and nothing else: an opening `$`
/// is followed by no whitespace; it pairs with the next `$` that is not
/// escaped, if no whitespace is before that and no digit after it.
fn scan(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let run = |from: usize| chars[from..].iter().take_while(|c| **c == '$').count();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && chars.get(i + 1).is_some_and(char::is_ascii_punctuation) {
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        let open = run(i);
        if open == 0 {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i + open;
        let close = (open <= 2)
            .then(|| closing(&chars, start, open, &run))
            .flatten();
        match close {
            Some(end) => {
                let tex: String = chars[start..end].iter().collect();
                out += &if open == 1 { math(&tex) } else { display(&tex) };
                i = end + open;
            }
            None => {
                out += &"$".repeat(open);
                i = start;
            }
        }
    }
    out
}

fn closing(
    chars: &[char],
    start: usize,
    open: usize,
    run: &dyn Fn(usize) -> usize,
) -> Option<usize> {
    if open == 1 && chars.get(start).is_none_or(|c| c.is_whitespace()) {
        return None;
    }
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            // In TeX a backslash takes the next character with it.
            '\\' => i += 2,
            '$' if open == 1 => {
                let digit = chars.get(i + 1).is_some_and(char::is_ascii_digit);
                return (!chars[i - 1].is_whitespace() && !digit).then_some(i);
            }
            '$' if run(i) >= 2 => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// All strings over `alphabet` with up to `max` letters.
fn words(alphabet: &[char], max: u32) -> impl Iterator<Item = String> + '_ {
    let n = alphabet.len();
    (0..=max).flat_map(move |len| {
        (0..n.pow(len)).map(move |mut code| {
            (0..len)
                .map(|_| {
                    let letter = alphabet[code % n];
                    code /= n;
                    letter
                })
                .collect()
        })
    })
}

#[test]
fn dollars_follow_the_rule_on_every_short_text() {
    let (mut all, mut overruled) = (0, 0);
    for word in words(&['$', 'a', '1', ' ', '\u{a0}', '\\'], 6) {
        // Letters around it, so that nothing is trimmed and no block starts.
        let text = format!("x{word}x");
        let want = p(&scan(&text));
        assert_eq!(rendered(&text), want, "{text:?}");
        all += 1;
        overruled += u32::from(comrak_alone(&text) != want);
    }
    assert_eq!(all, (0..=6).map(|n| 6_u32.pow(n)).sum::<u32>());
    // Control: the rule is not what comrak does by itself.
    assert!(overruled > 1000, "{overruled}");
}

#[test]
fn every_delimiter_of_a_formula() {
    assert_eq!(rendered("\\(x\\)"), p(&math("x")));
    assert_eq!(rendered("\\( x \\)2"), p(&format!("{}2", math(" x "))));
    assert_eq!(rendered("a \\[x\\] b"), p(&format!("a {} b", display("x"))));
    assert_eq!(rendered("$$ x $$"), p(&display(" x ")));
    assert_eq!(rendered("$$\nx\n$$"), p(&display("\nx\n")));
    assert_eq!(
        rendered("$`x`$"),
        p("<code data-math-style=\"inline\">x</code>")
    );
    // The prefixes of a quote are not part of the formula.
    assert_eq!(
        rendered("> $$\n> x\n> $$\n"),
        format!("<blockquote>\n{}</blockquote>\n", p(&display("\nx\n")))
    );
    for (info, is_math) in [
        ("math", true),
        ("math x", true),
        ("Math", false),
        ("mathx", false),
        ("{math}", false),
    ] {
        let document = checked(&format!("```{info}\nx\n```\n"));
        let kind = document.blocks()[0].body.kind;
        assert_eq!(kind == Kind::Math, is_math, "{info:?}");
    }
}

#[test]
fn a_lone_equals_line_is_a_setext_underline() {
    assert_eq!(
        rendered("$$\n1\n=\n2\n$$\n"),
        "<h1>$$\n1</h1>\n<p>2\n$$</p>\n"
    );
}

// ---- Autolinks ----

#[test]
fn an_autolink_starts_only_where_gfm_says() {
    let url = "http://a.b/c";
    let link = "<a href=\"http://a.b/c\">http://a.b/c</a>";
    for before in ["", " ", "\u{3000}", "*", "_", "~", "("] {
        let text = format!("x\n{before}{url}");
        assert!(rendered(&text).contains(link), "{text:?}");
    }
    for before in [":", "1", "中", ">", "\"", "/"] {
        let text = format!("x {before}{url}");
        assert!(!rendered(&text).contains("href"), "{text:?}");
        // Control: comrak alone does not look at the character before.
        assert!(comrak_alone(&text).contains("href"), "{text:?}");
    }
    // The start of a line inside containers, and the start of a cell.
    assert!(rendered(&format!(">{url}")).contains(link));
    assert!(rendered(&format!("|a|\n|-|\n|{url}|")).contains(link));
    // The other two forms of an extended autolink.
    assert!(!rendered("x [http://a.b/c").contains("href"));
    assert!(!rendered("[www.a.b").contains("href"));
    assert!(!rendered("x:y@a.b").contains("href"));
    assert!(rendered("x y@a.b").contains("mailto:y@a.b"));
}

#[test]
fn the_text_of_a_wrong_autolink_is_read_again() {
    for (text, want, parses) in [
        // Nothing in it means anything, so it is undone in place.
        ("1http://a.b/c", "1http://a.b/c", 1),
        ("1http://a.b/*c*", "1http://a.b/<em>c</em>", 2),
        ("1http://a.b/&amp;c", "1http://a.b/&amp;c", 2),
        ("\\[www.a.b/`c`", "[www.a.b/<code>c</code>", 2),
    ] {
        assert_eq!(rendered(text), p(want), "{text:?}");
        assert_eq!(document(text).work().parses, parses, "{text:?}");
    }
    let text = "1http://a.b/$x$";
    assert_eq!(rendered(text), p(&format!("1http://a.b/{}", math("x"))));
}

#[test]
fn example_602_is_a_deviation_of_comrak() {
    let text = "<https://foo.bar/baz bim>\n";
    assert_eq!(rendered(text), p("&lt;https://foo.bar/baz bim&gt;"));
    assert!(comrak_alone(text).contains("href"));
}

// ---- Front matter and alerts ----

#[test]
fn front_matter() {
    let closed = |text: &str| {
        let document = checked(text);
        let first = &document.blocks()[0].body;
        (first.kind == Kind::FrontMatter).then_some(first.len as usize)
    };
    for (text, len) in [
        ("---\na: b\n---\nx", Some(13)),
        ("---\n---\n", Some(8)),
        ("---\n---", Some(7)),
        ("\u{feff}---\r\na\r---\nx", Some(14)),
        // The earliest closing line, whatever its form and its line ending.
        ("---\na\n...\nb\n---\n", Some(10)),
        ("---\na\n---\nb\n---\r\nc", Some(10)),
        // Not exactly the delimiter.
        ("--- \na\n---\n", None),
        (" ---\na\n---\n", None),
        ("----\na\n----\n", None),
        ("---\na\n--- \n", None),
        ("\n---\na\n---\n", None),
        ("---", None),
        ("", None),
    ] {
        assert_eq!(closed(text), len, "{text:?}");
    }
    // Unclosed: only the candidate is withdrawn.
    let html = rendered("---\n# T\n- [ ] a\n\n\\(x\\)\n");
    assert!(html.starts_with("<hr />\n<h1>T</h1>\n<ul>\n<li><input"));
    assert!(html.ends_with(&p(&math("x"))));
    // What follows is not affected by what the front matter contains.
    assert_eq!(rendered("---\n[a]: /u\n---\n[a]"), p("[a]"));
}

#[test]
fn alerts() {
    let class = |text: &str| {
        rendered(text)
            .split_once("class=\"")
            .map(|(_, s)| s.split('"').next().unwrap().to_owned())
    };
    for name in ["Note", "Tip", "Important", "Warning", "Caution"] {
        for spelled in [name.to_uppercase(), name.to_lowercase(), name.to_owned()] {
            let text = format!("> [!{spelled}]\n> x\n");
            assert_eq!(class(&text).as_deref(), Some(name), "{text:?}");
        }
    }
    assert_eq!(
        rendered("> [!note]  \n> *x*\n>\n> y\n"),
        "<blockquote class=\"Note\">\n<p><em>x</em></p>\n<p>y</p>\n</blockquote>\n"
    );
    assert_eq!(class(">[!TIP]").as_deref(), Some("Tip"));
    for text in [
        "> [!OTHER]\n> x\n",
        "> [!NOTE] title\n> x\n",
        "> > [!NOTE]\n> > x\n",
        "- > [!NOTE]\n  > x\n",
        "> x\n> [!NOTE]\n",
        ">\n> [!NOTE]\n",
        "[!NOTE]\nx\n",
    ] {
        assert_eq!(class(text), None, "{text:?}");
        assert!(rendered(text).contains("[!"), "{text:?}");
    }
}

// ---- The rest of the recognition set ----

#[test]
fn the_named_gfm_examples() {
    let fixture = include_str!("../../../tests/fixtures/gfm-extensions/spec.txt");
    let examples = super::conformance::examples(fixture);
    assert_eq!(examples.len(), 23);
    for (markdown, html) in examples {
        assert_eq!(rendered(&markdown), html, "{markdown:?}");
    }
}

#[test]
fn footnotes() {
    // No definition: literal text.
    assert_eq!(rendered("a[^x]"), p("a[^x]"));
    // The first definition wins, and a later one is shown as it is written.
    let html = rendered("a[^x]\n\n[^x]: one\n\n[^x]: *two*\n");
    assert!(html.contains("<sup id=\"x\">1</sup>"), "{html}");
    assert!(html.contains("<p>one</p>"), "{html}");
    assert!(html.contains("<pre class=\"source\">[^x]: *two*"), "{html}");
}

#[test]
fn html_takes_effect_only_as_a_break_or_a_comment() {
    let shown = |text: &str| {
        let document = checked(text);
        let mut out = String::new();
        for block in document.blocks() {
            let source = &text[block.at as usize..][..block.body.len as usize];
            out += &block.body.displayed(source);
        }
        out
    };
    for tag in ["<br>", "<BR/>", "<br />"] {
        assert_eq!(shown(&format!("a{tag}b")), "a\nb");
    }
    assert_eq!(shown("a<br class=x>b"), "a<br class=x>b");
    assert_eq!(shown("a<!-- c -->b"), "ab");
    // Example 626: both short forms are whole comments.
    assert_eq!(shown("foo <!--> foo -->"), "foo  foo -->");
    assert_eq!(shown("foo <!---> foo -->"), "foo  foo -->");
    // The same in an HTML block, where the rest of the line stays visible.
    assert_eq!(shown("<!-- c --> x\n"), " x\n");
    assert_eq!(shown("<div><!-- a\nb --> x</div>\n"), "<div> x</div>\n");
    assert_eq!(shown("> <!-- a\n> b -->\n> x\n"), "\nx");
    assert_eq!(shown("<!--> x\n"), " x\n");
    // Not closed: all of it is visible.
    assert_eq!(shown("<!-- a\nb\n"), "<!-- a\nb\n");
}

#[test]
fn nul_is_not_the_replacement_character() {
    let document = checked("\0\u{fffd}");
    let body = &document.blocks()[0].body;
    assert_eq!(body.displayed(document.text()), "\u{fffd}\u{fffd}");
    let kinds: Vec<What> = body.spans.iter().map(|s| s.what).collect();
    assert_eq!(kinds, [What::Nul, What::Text]);
}

#[test]
fn a_wikilink_beside_a_definition_is_a_link_in_brackets() {
    assert_eq!(
        rendered("[[Note]]\n\n[Note]: x\n"),
        p("[<a href=\"x\">Note</a>]")
    );
    assert_eq!(rendered("[[Note]] ==h== %%c%%"), p("[[Note]] ==h== %%c%%"));
}

/// comrak's position of an inert byte is the position of the byte it hides.
#[test]
fn a_mask_moves_nothing() {
    let text = "中$\u{a0}x$y$";
    let masked = dialect::mask(text.to_owned(), &[3]);
    assert_eq!(masked, "中%\u{a0}x$y$");
    let (a, b) = (Arena::new(), Arena::new());
    let options = dialect::options();
    let at = |root: comrak::Node<'_>| root.data().sourcepos.end;
    assert_eq!(
        at(comrak::parse_document(&a, text, &options)),
        at(comrak::parse_document(&b, &masked, &options))
    );
}
