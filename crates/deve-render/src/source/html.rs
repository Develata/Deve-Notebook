//! HTML from our own blocks, for tests only.
//!
//! The conformance counts of ADR 0022 are taken on this output, so they judge
//! the blocks and spans that the product uses, and not comrak's tree. The form
//! is that of the CommonMark specification, with raw HTML passed through.

use std::fmt::Write;

use super::model::{Align, Body, Break, Container, Kind, Mark, MarkKind, What, Within};
use crate::document::Document;

pub(crate) fn html(document: &Document) -> String {
    let mut writer = Writer::default();
    for block in document.blocks() {
        let at = block.at as usize;
        let source = &document.text()[at..at + block.body.len as usize];
        writer.block(source, &block.body);
    }
    writer.close_to(0);
    writer.out
}

#[derive(Default)]
struct Writer {
    out: String,
    /// The end tags of the open containers. An item has the one of its list
    /// with it.
    open: Vec<Open>,
}

struct Open {
    end: &'static str,
    list: Option<&'static str>,
}

impl Writer {
    fn line(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
    }

    fn close_to(&mut self, depth: usize) {
        while self.open.len() > depth {
            let open = self.open.pop().expect("deeper than `depth`");
            self.close(open.end);
            if let Some(list) = open.list {
                self.close(list);
            }
        }
    }

    fn close(&mut self, end: &str) {
        if end != "</li>" {
            self.line();
        }
        self.out.push_str(end);
        self.out.push('\n');
    }

    fn containers(&mut self, body: &Body) {
        let Some(first) = body.path.iter().position(|c| c.opens) else {
            if !matches!(body.kind, Kind::Blank { .. }) {
                self.close_to(body.path.len());
            }
            return;
        };
        for (depth, container) in body.path.iter().enumerate().skip(first) {
            let same_list = depth == first
                && matches!(
                    container.kind,
                    Within::Item {
                        opens_list: false,
                        ..
                    }
                );
            if same_list {
                self.close_to(depth + 1);
                let open = self.open.pop().expect("an item before this one");
                self.close(open.end);
                self.line();
                self.out.push_str("<li>");
                self.open.push(open);
            } else {
                self.close_to(depth);
                self.enter(body, container);
            }
            if let Within::Item {
                task: Some(checked),
                ..
            } = container.kind
            {
                let checked = if checked { "checked=\"\" " } else { "" };
                write!(
                    self.out,
                    "<input {checked}disabled=\"\" type=\"checkbox\"> "
                )
                .unwrap();
            }
        }
    }

    fn enter(&mut self, body: &Body, container: &Container) {
        self.line();
        let (end, list) = match container.kind {
            Within::Quote { alert: None } => {
                self.out.push_str("<blockquote>\n");
                ("</blockquote>", None)
            }
            Within::Quote { alert: Some(alert) } => {
                writeln!(self.out, "<blockquote class=\"{alert:?}\">").unwrap();
                ("</blockquote>", None)
            }
            Within::Item { number: None, .. } => {
                self.out.push_str("<ul>\n<li>");
                ("</li>", Some("</ul>"))
            }
            Within::Item {
                number: Some((1, _)),
                ..
            } => {
                self.out.push_str("<ol>\n<li>");
                ("</li>", Some("</ol>"))
            }
            Within::Item {
                number: Some((n, _)),
                ..
            } => {
                write!(self.out, "<ol start=\"{n}\">\n<li>").unwrap();
                ("</li>", Some("</ol>"))
            }
            Within::Footnote { label, number } => {
                let label = body.get(label);
                writeln!(self.out, "<aside id=\"{label}\" class=\"{number:?}\">").unwrap();
                ("</aside>", None)
            }
        };
        self.open.push(Open { end, list });
    }

    fn block(&mut self, source: &str, body: &Body) {
        self.containers(body);
        // Extract::box_alone gives layout a paragraph for a detached box.
        // The item above already wrote it. An empty link also has no visible
        // span, but has its own mark and still needs its paragraph.
        if body.kind == Kind::Paragraph
            && matches!(body.marks.as_slice(), [mark] if mark.kind == MarkKind::Task)
            && matches!(body.spans.as_slice(), [span] if span.what == What::Hidden)
        {
            return;
        }
        let tight = matches!(
            body.path.last(),
            Some(Container {
                kind: Within::Item { tight: true, .. },
                ..
            })
        );
        if !(tight && body.kind == Kind::Paragraph) && !matches!(body.kind, Kind::Blank { .. }) {
            self.line();
        }
        match body.kind {
            Kind::Blank { .. } | Kind::Definition | Kind::FrontMatter | Kind::AlertMarker => {}
            Kind::Paragraph if tight => self.inlines(source, body),
            Kind::Paragraph => {
                self.out.push_str("<p>");
                self.inlines(source, body);
                self.out.push_str("</p>\n");
            }
            Kind::Heading { level } => {
                write!(self.out, "<h{level}>").unwrap();
                self.inlines(source, body);
                writeln!(self.out, "</h{level}>").unwrap();
            }
            Kind::Code { info, .. } => {
                let info = body.get(info);
                match info.split([' ', '\t']).next().filter(|w| !w.is_empty()) {
                    None => self.out.push_str("<pre><code>"),
                    Some(word) => {
                        self.out.push_str("<pre><code class=\"language-");
                        self.escape(word);
                        self.out.push_str("\">");
                    }
                }
                let mut code = String::new();
                for (range, what) in body.spans() {
                    body.display(source, range, what, &mut code);
                }
                if !code.is_empty() && !code.ends_with('\n') {
                    code.push('\n');
                }
                self.escape(&code);
                self.out.push_str("</code></pre>\n");
            }
            Kind::Math => {
                let tex = body.spans.iter().find_map(|s| match s.what {
                    What::Math { tex, .. } => Some(body.get(tex).to_owned()),
                    _ => None,
                });
                self.out
                    .push_str("<pre><code class=\"language-math\" data-math-style=\"display\">");
                self.escape(&tex.expect("a formula"));
                self.out.push_str("</code></pre>\n");
            }
            Kind::Html => {
                for (range, what) in body.spans() {
                    match what {
                        What::Comment => self.out.push_str(&source[range]),
                        _ => body.display(source, range, what, &mut self.out),
                    }
                }
                self.line();
            }
            Kind::Rule => self.out.push_str("<hr />\n"),
            Kind::Table { .. } => {
                self.out.push_str("<table>\n");
                self.inlines(source, body);
                self.out.push_str("</table>\n");
            }
            Kind::Source => {
                self.out.push_str("<pre class=\"source\">");
                self.escape(source);
                self.out.push_str("</pre>\n");
            }
        }
    }

    fn escape(&mut self, s: &str) {
        comrak::html::escape(&mut self.out, s).unwrap();
    }

    fn inlines(&mut self, source: &str, body: &Body) {
        let mut marks = body.marks.iter().copied().peekable();
        let mut open: Vec<Mark> = Vec::new();
        // The start of the `alt` text and the depth of the image, inside one.
        let mut table = TableState::default();
        let visible = body.spans().filter(|(_, what)| *what != What::Hidden);
        for (range, what) in visible.map(Some).chain([None]).map(|s| match s {
            Some((range, what)) => (range, Some(what)),
            None => (source.len()..source.len(), None),
        }) {
            while let Some(mark) = marks.next_if(|m| m.start as usize <= range.start) {
                let in_row = |m: &Mark| {
                    matches!(
                        (m.kind, mark.kind),
                        (MarkKind::Row { .. }, MarkKind::Cell { .. })
                    )
                };
                while let Some(last) = open.pop_if(|m| m.end <= mark.start && !in_row(m)) {
                    self.end(body, last, &open, &mut table);
                }
                self.start(body, mark, &open, &mut table);
                open.push(mark);
            }
            while let Some(last) = open.pop_if(|m| m.end as usize <= range.start) {
                self.end(body, last, &open, &mut table);
            }
            let Some(what) = what else { continue };
            let raw = open.iter().any(|m| m.kind == MarkKind::Html);
            let alt = in_image(&open);
            match what {
                What::Break(Break::Hard) if !alt => self.out.push_str("<br />\n"),
                What::Break(Break::Tag) | What::Comment if !alt => {
                    self.out.push_str(&source[range]);
                }
                What::Math { display, tex } if !alt => {
                    let style = if display { "display" } else { "inline" };
                    let tag = if source[range].starts_with("$`") {
                        "code"
                    } else {
                        "span"
                    };
                    write!(self.out, "<{tag} data-math-style=\"{style}\">").unwrap();
                    self.escape(body.get(tex));
                    write!(self.out, "</{tag}>").unwrap();
                }
                What::Math { tex, .. } => self.escape(body.get(tex)),
                What::Break(Break::Tag) => self.escape(&source[range]),
                What::Break(_) if alt && !raw => self.out.push(' '),
                What::Footnote { label, number } => {
                    write!(self.out, "<sup id=\"{}\">{number}</sup>", body.get(label)).unwrap();
                }
                _ => {
                    let mut shown = String::new();
                    body.display(source, range, what, &mut shown);
                    if raw && !alt {
                        self.out.push_str(&shown);
                    } else {
                        self.escape(&shown);
                    }
                }
            }
        }
        if table.body {
            self.out.push_str("</tbody>\n");
        }
    }

    fn start(&mut self, body: &Body, mark: Mark, open: &[Mark], table: &mut TableState) {
        if in_image(open) {
            return;
        }
        match mark.kind {
            MarkKind::Emph => self.out.push_str("<em>"),
            MarkKind::Strong => self.out.push_str("<strong>"),
            MarkKind::Strike => self.out.push_str("<del>"),
            MarkKind::Code => self.out.push_str("<code>"),
            MarkKind::Html | MarkKind::Task => {}
            MarkKind::Link { url, title } => {
                self.out.push_str("<a href=\"");
                self.target(body.get(url), body.get(title));
                self.out.push_str("\">");
            }
            MarkKind::Image { url, .. } => {
                self.out.push_str("<img src=\"");
                self.target(body.get(url), "");
                self.out.push_str("\" alt=\"");
            }
            MarkKind::Row { header } => {
                if header {
                    self.out.push_str("<thead>\n");
                } else if !table.body {
                    table.body = true;
                    self.out.push_str("<tbody>\n");
                }
                table.header = header;
                self.out.push_str("<tr>\n");
            }
            MarkKind::Cell { align } => {
                let tag = if table.header { "th" } else { "td" };
                let align = match align {
                    Align::None => "",
                    Align::Left => " align=\"left\"",
                    Align::Center => " align=\"center\"",
                    Align::Right => " align=\"right\"",
                };
                write!(self.out, "<{tag}{align}>").unwrap();
            }
        }
    }

    /// `open` are the marks around the one that ends.
    fn end(&mut self, body: &Body, mark: Mark, open: &[Mark], table: &mut TableState) {
        if in_image(open) {
            return;
        }
        match mark.kind {
            MarkKind::Emph => self.out.push_str("</em>"),
            MarkKind::Strong => self.out.push_str("</strong>"),
            MarkKind::Strike => self.out.push_str("</del>"),
            MarkKind::Code => self.out.push_str("</code>"),
            MarkKind::Html | MarkKind::Task => {}
            MarkKind::Link { .. } => self.out.push_str("</a>"),
            MarkKind::Image { title, .. } => {
                let title = body.get(title);
                if !title.is_empty() {
                    self.out.push_str("\" title=\"");
                    self.escape(title);
                }
                self.out.push_str("\" />");
            }
            MarkKind::Row { header } => {
                self.out.push_str("</tr>\n");
                if header {
                    self.out.push_str("</thead>\n");
                }
            }
            MarkKind::Cell { .. } => {
                let tag = if table.header { "th" } else { "td" };
                writeln!(self.out, "</{tag}>").unwrap();
            }
        }
    }

    fn target(&mut self, url: &str, title: &str) {
        comrak::html::escape_href(&mut self.out, url, false).unwrap();
        if !title.is_empty() {
            self.out.push_str("\" title=\"");
            self.escape(title);
        }
    }
}

#[derive(Default)]
struct TableState {
    header: bool,
    body: bool,
}

fn in_image(open: &[Mark]) -> bool {
    open.iter()
        .any(|m| matches!(m.kind, MarkKind::Image { .. }))
}
