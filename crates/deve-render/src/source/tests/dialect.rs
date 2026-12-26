//! The rules of ADR 0022 §4 that comrak does not follow by itself, and the
//! gate cases of that ADR which concern parsing.

use std::ops::Range;

use super::{checked, displayed, document, rendered};
use crate::source::{
    dialect,
    model::{Kind, MarkKind, What, Within},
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

#[test]
fn task_marker_requires_actual_whitespace_after_its_brackets() {
    for marker in ["[ ]", "[x]", "[X]"] {
        for prefix in ["- ", "> 2. ", "- a\n  * ", "-\n  ", "\u{feff}- "] {
            let text = format!("{prefix}{marker}");
            let doc = checked(&text);
            let last = doc.blocks().last().unwrap();
            assert_eq!(last.body.kind, Kind::Paragraph, "{text:?}");
            assert_eq!(displayed(&last.body, doc.source(last)), marker, "{text:?}");
            assert!(matches!(
                last.body.path.last().unwrap().kind,
                Within::Item { task: None, .. }
            ));
            assert!(!last.body.marks.iter().any(|m| m.kind == MarkKind::Task));
            for sep in [" ", "\t", "\n", "\r", "\r\n"] {
                let text = format!("{text}{sep}");
                let doc = checked(&text);
                assert!(
                    doc.blocks().iter().any(|b| {
                        b.body.marks.iter().any(|m| {
                            m.kind == MarkKind::Task
                                && (b.at + m.start) as usize == prefix.len()
                                && (b.at + m.end) as usize == prefix.len() + 3
                        })
                    }),
                    "{text:?}"
                );
            }
        }
        let text = format!("- {marker}");
        assert!(comrak_alone(&text).contains("type=\"checkbox\""));
        assert_eq!(rendered(&text), format!("<ul>\n<li>{marker}</li>\n</ul>\n"));
    }
}

#[test]
fn task_boxes_have_no_paragraph_of_their_own() {
    let plain = r#"<input disabled="" type="checkbox"> "#;
    let checked = r#"<input checked="" disabled="" type="checkbox"> "#;
    let text = "- [ ] \n\n- [X] \n\n  next\n\n- [x] \n\n- [x]";
    assert_eq!(
        rendered(text),
        format!(
            "<ul>\n<li>{plain}</li>\n<li>{checked}\n<p>next</p>\n</li>\n\
             <li>{checked}</li>\n<li>\n<p>[x]</p>\n</li>\n</ul>\n"
        )
    );
}

#[test]
fn a_loose_task_keeps_its_paragraph_even_with_an_empty_link() {
    let text = "- [x] [](/target)\n\n- [ ] words\n\n- [X] **done**";
    let html = rendered(text);
    assert!(html.contains("<p><a href=\"/target\"></a></p>"), "{html}");
    assert!(html.contains("<p>words</p>"), "{html}");
    assert!(html.contains("<p><strong>done</strong></p>"), "{html}");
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

/// How many blocks and cells the dialect's own reader read.
fn again(text: &str) -> u32 {
    document(text).work().again
}

fn a(url: &str, inner: &str) -> String {
    format!("<a href=\"{url}\">{inner}</a>")
}

#[test]
fn the_text_after_a_wrong_formula_is_read_again() {
    for (text, want) in [
        ("$\u{a0}x$y$", format!("$\u{a0}x{}", math("y"))),
        ("$x\u{a0}$y$", format!("$x\u{a0}{}", math("y"))),
        // The first `$` has failed at the second one; it must not pair with the
        // third when the second is text.
        ("$a $\u{a0}b$ c", "$a $\u{a0}b$ c".to_owned()),
        // What the wrong formula had swallowed.
        (
            "$\u{a0}*x*$y$ `z`",
            format!("$\u{a0}<em>x</em>{} <code>z</code>", math("y")),
        ),
        // A target that holds a `$`.
        ("$\u{a0}[a](u$v)", format!("$\u{a0}{}", a("u$v", "a"))),
        // An address before it that does.
        (
            "http://a.b/$\u{a0}> $\u{a0}x$",
            format!(
                "{} $\u{a0}x$",
                a("http://a.b/$%C2%A0%3E", "http://a.b/$\u{a0}&gt;")
            ),
        ),
        // The one before it is wrong as well.
        (
            "$\u{a0}`x$` $\u{a0}`y$` *z*",
            "$\u{a0}<code>x$</code> $\u{a0}<code>y$</code> <em>z</em>".to_owned(),
        ),
    ] {
        assert_eq!(rendered(text), p(&want), "{text:?}");
        assert_eq!(again(text), 1, "{text:?}");
    }
    assert_eq!(rendered("a $x$ b"), p(&format!("a {} b", math("x"))));
    assert_eq!(again("a $x$ b"), 0);
}

// The review of `ecb8b36c9` found the next five by reading: comrak was shown a
// copy of the text in which a byte was replaced, and the byte leaked.

#[test]
fn a_label_is_compared_as_it_is_written() {
    // B9. The byte was `%`, so this label became the other one.
    let text = "[$\u{a0}x$]\n\n[%\u{a0}x$]: u\n";
    assert_eq!(rendered(text), p("[$\u{a0}x$]"));
    let text = "[$\u{a0}x$]\n\n[$\u{a0}X$]: u\n";
    assert_eq!(rendered(text), p(&a("u", "$\u{a0}x$")));
    // A footnote, whose label comrak does not keep in its tree.
    let text = "[^$\u{a0}[$]\n\n[^$\u{a0}[$]: x\n";
    let html = rendered(text);
    assert!(html.starts_with(&p("[^$\u{a0}[$]")), "{html}");
}

#[test]
fn a_formula_is_given_as_it_is_written() {
    // B10. The colon of the wrong address stands in a formula once the `$`
    // before it has failed; the formula had `%` there.
    let text = "$\u{a0}x$a 1http://a.b/*c* z$";
    let want = format!("$\u{a0}x{}", math("a 1http://a.b/*c* z"));
    assert_eq!(rendered(text), p(&want));
    let text = "1http://a.b/$x$";
    assert_eq!(rendered(text), p(&format!("1http://a.b/{}", math("x"))));
}

#[test]
fn a_label_with_a_dollar_changes_nothing_after_it() {
    // B11. No byte of a label could be replaced, so what followed stayed text.
    let text = "[x $y] $\u{a0}*x*$y$\n\n[x $y]: /u\n";
    let want = format!("{} $\u{a0}<em>x</em>{}", a("/u", "x $y"), math("y"));
    assert_eq!(rendered(text), p(&want));
    let text = "[x $\u{a0}y$]\n\n[x $\u{a0}y$]: /u\n";
    assert_eq!(rendered(text), p(&a("/u", "x $\u{a0}y$")));
}

#[test]
fn any_number_of_wrong_formulas_is_read() {
    // B11. After eight parses the rest of the paragraph became text.
    let text = "$\u{a0}`x$` ".repeat(40) + "*y* $z$";
    let want = "$\u{a0}<code>x$</code> ".repeat(40) + "<em>y</em> " + &math("z");
    assert_eq!(rendered(&text), p(&want));
    // The block is read again once, and no other one is.
    assert_eq!(again(&text), 1);
    assert_eq!(again(&"$\u{a0}x$\n\nx\n\n".repeat(40)), 40);
}

#[test]
fn the_target_of_a_link_is_read_once() {
    // B12. Every `](` in a title was tried as the start of the target.
    let steps = |n: usize| {
        let title = "](".repeat(n);
        let text = format!("[$\u{a0}x$](u \"{title}\")");
        let want = format!("<a href=\"u\" title=\"{title}\">$\u{a0}x$</a>");
        assert_eq!(rendered(&text), p(&want));
        document(&text).work().steps
    };
    let (small, large) = (steps(1000), steps(10_000));
    assert!(large <= 10 * small, "{small} and {large}");
    assert!(small >= 2000, "{small}");
}

#[test]
fn backslashes_count_in_pairs_before_a_pipe() {
    // A paragraph that runs into a table loses the backslash of `\\|`, but not
    // one that is itself escaped.
    for (code, want) in [
        ("a\\\\|b", "a\\\\|b"),
        ("a\\|b", "a|b"),
        ("a\\\\\\|b", "a\\\\|b"),
    ] {
        let html = rendered(&format!("`{code}`\n|h|\n|-|\n"));
        assert!(
            html.starts_with(&p(&format!("<code>{want}</code>"))),
            "{html}"
        );
    }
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
pub(super) fn words(alphabet: &[char], max: u32) -> impl Iterator<Item = String> + '_ {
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
    for (text, want) in [
        ("1http://a.b/c", "1http://a.b/c"),
        ("1http://a.b/*c*", "1http://a.b/<em>c</em>"),
        ("1http://a.b/&amp;c", "1http://a.b/&amp;c"),
        ("\\[www.a.b/`c`", "[www.a.b/<code>c</code>"),
        ("x:y@a.b *c*", "x:y@a.b <em>c</em>"),
    ] {
        assert_eq!(rendered(text), p(want), "{text:?}");
        assert_eq!(again(text), 1, "{text:?}");
    }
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
            out += &displayed(&block.body, source);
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
    assert_eq!(displayed(body, document.text()), "\u{fffd}\u{fffd}");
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

/// The comments of `text`, which has no other syntax: they end at the first
/// `-->`. A direct search.
fn comments(text: &str) -> Vec<Range<usize>> {
    let (mut found, mut from) = (Vec::new(), 0);
    while let Some(open) = text[from..].find("<!--") {
        let start = from + open;
        let inner = &text[start + 4..];
        let short = [">", "->"].into_iter().find(|end| inner.starts_with(end));
        let end = short.map(str::len);
        let Some(end) = end.or_else(|| Some(inner.find("-->")? + 3)) else {
            break;
        };
        from = start + 4 + end;
        found.push(start..from);
    }
    found
}

/// The comments that `text` has as the product reads it.
fn hidden(text: &str) -> Vec<Range<usize>> {
    let mut hidden: Vec<Range<usize>> = Vec::new();
    for block in checked(text).blocks() {
        let at = block.at as usize;
        for (range, what) in block.body.spans() {
            let range = range.start + at..range.end + at;
            if what != What::Comment {
                continue;
            }
            // One that goes over a line end has several spans.
            let opens = text[range.clone()].starts_with("<!--");
            match hidden.last_mut() {
                Some(last) if last.end == range.start && !opens => last.end = range.end,
                _ => hidden.push(range),
            }
        }
    }
    hidden
}

/// CommonMark 0.31.2 §6.6. comrak passes an end with one more dash before it,
/// so it is no oracle here.
#[test]
fn a_comment_ends_at_the_first_end() {
    assert_eq!(rendered("foo <!-- a ---> bar").matches("bar").count(), 1);
    assert_eq!(hidden("foo <!-- a ---> bar").first(), Some(&(4..15)));
    assert_eq!(hidden("foo <!-- a ---> bar <!-- b --> c"), [4..15, 20..30]);
    let mut seen = 0;
    for word in words(&['o', 'c', '-', '>', 'a', 'n'], 5) {
        let word = word.replace('o', "<!--").replace('c', "-->");
        let word = word.replace('n', "\na");
        // Only a comment in a paragraph goes over a line end.
        for start in ["a", "<!--", "# a", "> - a", "|h|\n|-|\n|"] {
            if start != "a" && word.contains('\n') {
                continue;
            }
            let text = format!("{start}{word}");
            let hidden = hidden(&text);
            assert_eq!(hidden, comments(&text), "{text:?}");
            seen += hidden.len();
        }
    }
    assert!(seen > 5000, "{seen}");
}

/// The blocks of a text with a byte order mark are those of the text without.
#[test]
fn a_byte_order_mark_has_no_width() {
    for text in [
        "-   [ ] a\n\n       > $\u{a0}x$\n       > b\n",
        "[^a]: $\u{a0}x$\n    b\n",
        "> $\u{a0}x$\n> b\n",
    ] {
        assert_eq!(rendered(&format!("\u{feff}{text}")), rendered(text));
    }
}

/// CommonMark 0.31.2 §6.6: what stands in one of these is no emphasis.
#[test]
fn data_and_instructions_end_at_the_first_end() {
    for (open, close) in [("<![CDATA[", "]]>"), ("<?", "?>")] {
        let last = &close[..1];
        for before in ["", last, &last.repeat(2), &last.repeat(3)] {
            let html = format!("{open}*a*{before}{close}");
            let text = format!("x{html}*b*{close}");
            let close = close.replace('>', "&gt;");
            assert_eq!(
                rendered(&text),
                p(&format!("x{html}<em>b</em>{close}")),
                "{text}"
            );
        }
    }
}
