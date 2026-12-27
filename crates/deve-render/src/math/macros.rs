//! Commands that RaTeX lacks and that its macro table can express.
//!
//! They are set on the table and never put before the text of a formula. A
//! handler that cannot give what LaTeX gives draws the nearest thing and calls
//! [`mark`], so the formula keeps its error mark: nothing is wrong in silence.

use ratex_lexer::{Lexer, Token};
use ratex_parser::{
    Mode, ParseError, ParseResult,
    macro_expander::{MacroDefinition, MacroExpander},
};

use super::{
    formula::ERROR,
    names::{EQUATION, LABEL, REFERENCE},
    spread::{BETWEEN_ROWS, Wide},
};

type Expansion = ParseResult<Vec<Token>>;
type Handler = fn(&mut MacroExpander<'_>) -> Expansion;

// The macro table is all that a handler can store something in. A name with a blank is
// none that a formula can write.

/// Defined while a formula is expanded, if something in it is only near to what
/// LaTeX draws.
const MARKED: &str = "deve marked";

/// A command that draws an `x`.
pub(super) const PROBE: &str = r"\deve@probe";

const TEXTS: &[(&str, &str)] = &[
    // xfrac, esint, mathdots, amsmath, mathtools
    (
        r"\sfrac",
        r"\mathchoice{\deve@sfrac{\scriptstyle}{0.32em}{#1}{#2}}{\deve@sfrac{\scriptstyle}{0.32em}{#1}{#2}}{\deve@sfrac{\scriptscriptstyle}{0.2em}{#1}{#2}}{\deve@sfrac{\scriptscriptstyle}{0.2em}{#1}{#2}}",
    ),
    (
        r"\deve@sfrac",
        r"\raisebox{#2}{$#1 #3$}\mkern-2mu/\mkern-2mu{#1 #4}",
    ),
    (
        r"\fint",
        r"\mathrlap{\mathchoice{\mkern5mu\rule[0.23em]{0.45em}{0.045em}}{\mkern2.5mu\rule[0.23em]{0.4em}{0.04em}}{\mkern2.5mu\rule[0.23em]{0.4em}{0.04em}}{\mkern2.5mu\rule[0.23em]{0.4em}{0.04em}}}\int",
    ),
    (
        r"\iddots",
        r"\mathinner{\mkern1mu\raisebox{0.1em}{.}\mkern2mu\raisebox{0.4em}{.}\mkern2mu\raisebox{0.7em}{.}\mkern1mu}",
    ),
    (r"\iiiint", r"\mathop{\iint\mkern-11mu\iint}\nolimits"),
    (r"\idotsint", r"\mathop{\int\!\cdots\!\int}\nolimits"),
    (r"\coloneq", r"\coloneqq"),
    (r"\mspace", r"\mskip#1\relax"),
    (r"\mbox", r"\text{#1}"),
    (r"\strut", r"\rule[-0.3em]{0em}{1em}"),
    (r"\prescript", r"{\vphantom{#3}}^{#1}_{#2}{#3}"),
    // RaTeX charges the entire replacement before making copies of a
    // parameter. A Rust handler must move the arguments into these calls
    // only once. Its own Vec::clone would be outside that budget.
    (
        r"\deve@sideboth",
        r"\hphantom{{}#1}\mathop{\hphantom{{}#2}\mathllap{{\vphantom{#3}}#1}#3\nolimits#2}",
    ),
    (
        r"\deve@sideleft",
        r"\hphantom{{}#1}\mathop{\mathllap{{\vphantom{#2}}#1}#2\nolimits}",
    ),
    (r"\deve@sideright", r"\mathop{\hphantom{{}#1}#2\nolimits#1}"),
    // physics
    (r"\deve@ordered", r"\frac{#1^{#2}#3}{#1#4^{#2}}"),
    (r"\dd", r"\mathinner{\mathrm{d}#1}"),
    (r"\abs", r"\mathopen{}\mathclose{\left\lvert#1\right\rvert}"),
    (
        r"\norm",
        r"\mathopen{}\mathclose{\left\lVert#1\right\rVert}",
    ),
    (
        r"\order",
        r"\mathcal{O}\mathopen{}\mathclose{\left(#1\right)}",
    ),
    (r"\ev", r"\left\langle#1\right\rangle"),
    (r"\comm", r"\mathopen{}\mathclose{\left[#1,#2\right]}"),
    (r"\grad", r"\boldsymbol{\nabla}"),
    // Stands behind definitions, to see whether they leave it alone.
    (PROBE, "x"),
];

const HANDLERS: &[(&str, Handler)] = &[
    (r"\newcommand", new_command),
    (r"\renewcommand", new_command),
    (r"\providecommand", provide_command),
    (r"\deve@optional", optional_command),
    (r"\DeclareMathOperator", declare_operator),
    (r"\DeclarePairedDelimiter", declare_paired),
    (r"\deve@paired", paired),
    (r"\ensuremath", ensure_math),
    (r"\sideset", sideset),
    (r"\tensor", tensor),
    (r"\indices", indices),
    (r"\mathbb", double_struck),
    (r"\mathbbm", double_struck),
    (r"\mathds", double_struck),
    (r"\textsc", small_caps),
    (r"\label", label),
    (r"\tag", tag),
    (r"\notag", no_number),
    (r"\nonumber", no_number),
    (r"\ref", reference),
    (r"\eqref", equation),
    (r"\begin", begin),
    (r"\end", end),
    (r"\cline", cline),
    (r"\multicolumn", multicolumn),
    (r"\intertext", between_rows),
    (r"\shortintertext", close_between_rows),
    (r"\smashoperator", smash_operator),
    (r"\cfrac", continued_fraction),
    (r"\overbracket", over_bracket),
    (r"\underbracket", under_bracket),
    (r"\dv", derivative),
    (r"\pdv", partial_derivative),
    (r"\qty", quantity),
    (r"\braket", bracket),
];

/// An environment that RaTeX lacks, drawn as another one.
struct Alias {
    name: &'static str,
    other: &'static str,
    /// Changes its rows first.
    rows: Option<fn(&mut MacroExpander<'_>) -> ParseResult<()>>,
    /// Whether the result is only near to that of LaTeX.
    near: bool,
    /// Whether it has to be the whole of a display, and is set over the line.
    wide: Option<Wide>,
}

const fn over_line(name: &'static str, other: &'static str, wide: Wide) -> Alias {
    Alias {
        name,
        other,
        rows: None,
        near: false,
        wide: Some(wide),
    }
}

const fn same(
    name: &'static str,
    other: &'static str,
    rows: fn(&mut MacroExpander<'_>) -> ParseResult<()>,
) -> Alias {
    Alias {
        name,
        other,
        rows: Some(rows),
        near: false,
        wide: None,
    }
}

const ALIASES: &[Alias] = &[
    over_line("multline", "gather", Wide::Multline),
    over_line("multline*", "gather*", Wide::Multline),
    over_line("flalign", "align", Wide::Flalign),
    over_line("flalign*", "align*", Wide::Flalign),
    Alias {
        name: "multlined",
        other: "gathered",
        rows: None,
        near: true,
        wide: None,
    },
    same("eqnarray", "align", join_relation),
    same("eqnarray*", "align*", join_relation),
    same("cases*", "cases", second_is_text),
    same("dcases*", "dcases", second_is_text),
    same("rcases*", "rcases", second_is_text),
];

/// Commands that RaTeX or this table has and LaTeX has not, also not with the
/// packages of the dialect: short names of KaTeX, and those of `physics` and
/// `braket`. Made by `scripts/latex-lacks.py`.
pub(super) const LATEX_LACKS: &str = "\
    \\Alpha \\Beta \\Bra \\Braket \\Chi \\Complex \\Dagger \\Darr \\Epsilon \\Eta \\Harr \
    \\Iota \\KaTeX \\Kappa \\Ket \\Larr \\Lrarr \\Mu \\N \\Nu \\Omicron \\Overrightarrow \
    \\R \\Rarr \\Reals \\Rho \\Set \\Tau \\Uarr \\Z \\Zeta \\abs \\alef \\alefsym \\angl \
    \\angln \\approxcoloncolon \\arcctg \\arctg \\argmax \\argmin \\blue \\bra \\braket \
    \\bull \\centernot \\ch \\clubs \\cnums \\coloncolon \\coloncolonapprox \
    \\coloncolonequals \\coloncolonminus \\coloncolonsim \\colonequals \\colonminus \
    \\comm \\cosec \\cotg \\ctg \\cth \\dArr \\darr \\dd \\degree \\diamonds \\dotsx \\dv \
    \\equalscolon \\equalscoloncolon \\ev \\exist \\fCenter \\fint \\grad \\gray \
    \\green \\gt \\hArr \\harr \\hdashline \\hearts \\htmlClass \\htmlData \\htmlId \
    \\htmlStyle \\image \\imageof \\infin \\isin \\ket \\lArr \\lBrace \\lang \\larr \
    \\llbracket \\lrArr \\lrarr \\lt \\mathsfit \\minuscolon \\minuscoloncolon \
    \\minuso \\natnums \\norm \\notni \\oiiint \\oiint \\omicron \\orange \\order \
    \\origof \\overgroup \\overleftharpoon \\overlinesegment \\overrightharpoon \
    \\pdv \\phase \\pink \\plim \\plusmn \\purple \\qty \\rArr \\rBrace \\rang \\rarr \
    \\reals \\red \\rrbracket \\sdot \\sect \\set \\sh \\simcoloncolon \\sixptsize \
    \\slashed \\sout \\spades \\sub \\sube \\supe \\tg \\thetasym \\uArr \\uarr \
    \\undergroup \\underlinesegment \\utilde \\varvdots \\weierp \\widecheck \
    \\xleftequilibrium \\xlongequal \\xrightequilibrium \\xrightleftarrows \
    \\xtofrom \\xtwoheadleftarrow \\xtwoheadrightarrow";

fn alias(name: &str) -> Option<&'static Alias> {
    ALIASES.iter().find(|alias| alias.name == name)
}

/// Puts the table on a new expander. A definition in the formula replaces it.
pub(crate) fn install(gullet: &mut MacroExpander<'_>) {
    for (name, body) in TEXTS {
        gullet.set_text_macro(name, body);
    }
    for (name, handler) in HANDLERS {
        gullet.set_macro((*name).to_owned(), MacroDefinition::Function(*handler));
    }
}

/// Every command of the table.
#[cfg(test)]
pub(super) fn names() -> impl Iterator<Item = &'static str> {
    let texts = TEXTS.iter().map(|(name, _)| *name);
    texts.chain(HANDLERS.iter().map(|(name, _)| *name))
}

/// Makes an unknown command draw its own name as an error.
pub(crate) fn unknown(gullet: &mut MacroExpander<'_>, name: &str) {
    let tokens = Out::default().text(&red(name)).done();
    define(gullet, name.to_owned(), tokens, 0);
}

/// Whether a handler drew something only near to what LaTeX draws.
pub(crate) fn marked(gullet: &MacroExpander<'_>) -> bool {
    gullet.get_macro(MARKED).is_some()
}

fn mark(me: &mut MacroExpander<'_>) {
    me.set_macro_global(MARKED.to_owned(), MacroDefinition::Text(String::new()));
}

/// TeX that shows `source` as it is written, in the colour of errors. It can
/// stand wherever one group can, in both modes.
pub(crate) fn red(source: &str) -> String {
    let mut out = format!(r"{{\textcolor{{{ERROR}}}{{\texttt{{");
    let mut blank = false;
    for c in source.chars() {
        if c.is_whitespace() {
            if !blank {
                out += r"\ ";
            }
            blank = true;
            continue;
        }
        blank = false;
        match c {
            '\\' => out += r"\textbackslash{}",
            '^' => out += r"\textasciicircum{}",
            '~' => out += r"\textasciitilde{}",
            '{' | '}' | '$' | '%' | '#' | '&' | '_' => out.extend(['\\', c]),
            // Two of them would join into one glyph.
            '-' | '`' | '\'' => out.extend(['{', c, '}']),
            _ => out.push(c),
        }
    }
    out + "}}}"
}

// ---- Building an expansion ----

/// Tokens in reading order. RaTeX keeps them in reverse, as a stack.
#[derive(Default)]
struct Out(Vec<Token>);

impl Out {
    /// The tokens of `tex`. They have no place in the source of the formula, so
    /// they stand at 0, before everything that has one.
    fn text(mut self, tex: &str) -> Self {
        let mut lexer = Lexer::new(tex);
        loop {
            let token = lexer.lex();
            if token.is_eof() {
                return self;
            }
            self.0.push(Token::new(token.text, 0, 0));
        }
    }

    /// The beginning of a node with a key. Its body follows. The key is one
    /// token, so that no character of it has a meaning.
    fn name(self, mark: &str, key: &str) -> Self {
        let mut out = self.text(r"\htmlStyle{");
        out.0.push(Token::new(format!("{mark}{key}"), 0, 0));
        out.text("}")
    }

    /// A command of RaTeX itself that the table hides.
    fn native(mut self, name: &str) -> Self {
        let mut token = Token::new(name, 0, 0);
        token.noexpand = true;
        self.0.push(token);
        self
    }

    /// An argument, as RaTeX hands it over: reversed.
    fn argument(mut self, tokens: Vec<Token>) -> Self {
        self.0.extend(tokens.into_iter().rev());
        self
    }

    fn group(self, tokens: Vec<Token>) -> Self {
        self.text("{").argument(tokens).text("}")
    }

    fn done(mut self) -> Vec<Token> {
        self.0.reverse();
        self.0
    }
}

/// The next argument, reversed.
fn argument(me: &mut MacroExpander<'_>) -> Expansion {
    Ok(me.consume_arg(None)?.tokens)
}

/// `[…]`, reversed.
fn optional(me: &mut MacroExpander<'_>) -> ParseResult<Option<Vec<Token>>> {
    me.consume_spaces();
    if me.future().text != "[" {
        return Ok(None);
    }
    me.pop_token();
    Ok(Some(me.consume_arg(Some(&["]"]))?.tokens))
}

fn star(me: &mut MacroExpander<'_>) -> bool {
    let star = me.future().text == "*";
    if star {
        me.pop_token();
    }
    star
}

/// What `tokens`, which are reversed, say.
fn plain(tokens: &[Token]) -> String {
    #[cfg(test)]
    READ.with(|read| read.set(read.get() + tokens.len()));
    tokens.iter().rev().map(|t| t.text.as_str()).collect()
}

/// Whether `tokens`, which are reversed, say `text`. It stops at the first one that
/// does not go on with it: a formula can ask about a long definition at every
/// step, and nothing counts that.
fn says(tokens: &[Token], text: &str) -> bool {
    let mut rest = text;
    let mut tokens = tokens.iter().rev();
    tokens.all(|token| {
        #[cfg(test)]
        READ.with(|read| read.set(read.get() + 1));
        match rest.strip_prefix(token.text.as_str()) {
            Some(next) => {
                rest = next;
                true
            }
            None => false,
        }
    }) && rest.is_empty()
}

#[cfg(test)]
thread_local! {
    /// How many tokens [`plain`] and [`says`] have read.
    static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn count(tokens: &[Token]) -> ParseResult<usize> {
    let text = plain(tokens);
    match text.trim().parse() {
        Ok(n) if n < 10 => Ok(n),
        _ => Err(ParseError::new(
            format!("Invalid number: '{text}'"),
            tokens.last(),
        )),
    }
}

/// The command that a definition defines.
fn name(me: &mut MacroExpander<'_>) -> ParseResult<String> {
    let tokens = argument(me)?;
    match tokens.last() {
        Some(token) if token.text.starts_with('\\') => Ok(token.text.clone()),
        token => Err(ParseError::new("Expected a control sequence", token)),
    }
}

fn define(me: &mut MacroExpander<'_>, name: String, tokens: Vec<Token>, num_args: usize) {
    me.set_macro(name, MacroDefinition::Tokens { tokens, num_args });
}

// ---- Definitions ----

/// `\newcommand` and its relatives. RaTeX takes no default for the first
/// argument, and refuses names that it knows and a document may not, such as
/// `\R`.
fn new_command(me: &mut MacroExpander<'_>) -> Expansion {
    let command = Command::read(me)?;
    command.define(me);
    Ok(Vec::new())
}

/// `\providecommand` defines only what is not defined.
fn provide_command(me: &mut MacroExpander<'_>) -> Expansion {
    let command = Command::read(me)?;
    if !is_defined(me, &command.name) {
        command.define(me);
    }
    Ok(Vec::new())
}

/// Whether the document has defined `name`, or LaTeX has it.
fn is_defined(me: &MacroExpander<'_>, name: &str) -> bool {
    use MacroDefinition::{Function, Text, Tokens};
    let now = me.get_macro(name);
    if !LATEX_LACKS.split(' ').any(|n| n == name) {
        // See `unknown`.
        let is_unknown = matches!(now, Some(Tokens { tokens, .. }) if says(tokens, &red(name)));
        return me.is_defined(name) && !is_unknown;
    }
    // One of these is defined if its meaning is not the one it began with.
    let mut fresh = MacroExpander::new("", Mode::Math);
    install(&mut fresh);
    match (now, fresh.get_macro(name)) {
        (None, None) => false,
        (Some(Text(now)), Some(Text(before))) => now != before,
        (Some(Function(now)), Some(Function(before))) => !std::ptr::fn_addr_eq(*now, *before),
        _ => true,
    }
}

/// What stands after `\newcommand`: `*{name}[count][default]{body}`.
struct Command {
    name: String,
    count: usize,
    default: Option<Vec<Token>>,
    body: Vec<Token>,
}

impl Command {
    fn read(me: &mut MacroExpander<'_>) -> ParseResult<Self> {
        star(me);
        Ok(Self {
            name: name(me)?,
            count: match optional(me)? {
                Some(tokens) => count(&tokens)?,
                None => 0,
            },
            default: optional(me)?,
            body: argument(me)?,
        })
    }

    fn define(self, me: &mut MacroExpander<'_>) {
        let Self {
            name,
            count,
            default,
            body,
        } = self;
        let Some(default) = default else {
            return define(me, name, body, count);
        };
        // As LaTeX does it: the command looks for a `[`, then calls the body with
        // what it found or with the default. That stands in the replacement of the
        // command, so RaTeX counts each copy of it, and the handler moves it.
        //
        // No name in a formula has a blank, so none is that of the body.
        let own = Token::new(format!("{name} body"), 0, 0);
        define(me, own.text.clone(), body, count);
        let mut call = Out::default().text(r"\deve@optional");
        call.0.push(own);
        define(me, name, call.group(default).done(), 0);
    }
}

fn optional_command(me: &mut MacroExpander<'_>) -> Expansion {
    let body = me.pop_token();
    let default = argument(me)?;
    let first = optional(me)?.unwrap_or(default);
    let mut out = Out::default();
    out.0.push(body);
    Ok(out.group(first).done())
}

fn declare_operator(me: &mut MacroExpander<'_>) -> Expansion {
    let operator = match star(me) {
        true => r"\operatorname*",
        false => r"\operatorname",
    };
    let name = name(me)?;
    let body = argument(me)?;
    define(
        me,
        name,
        Out::default().text(operator).group(body).done(),
        0,
    );
    Ok(Vec::new())
}

fn declare_paired(me: &mut MacroExpander<'_>) -> Expansion {
    let name = name(me)?;
    let (left, right) = (argument(me)?, argument(me)?);
    let call = Out::default()
        .text(r"\deve@paired")
        .group(left)
        .group(right);
    define(me, name, call.done(), 0);
    Ok(Vec::new())
}

fn paired(me: &mut MacroExpander<'_>) -> Expansion {
    let (left, right) = (argument(me)?, argument(me)?);
    let stretch = star(me);
    let size = optional(me)?;
    let body = argument(me)?;
    let out = Out::default();
    let out = match size {
        _ if stretch => out
            .text(r"\mathopen{}\mathclose{\left")
            .argument(left)
            .argument(body)
            .text(r"\right")
            .argument(right)
            .text("}"),
        Some(size) => {
            let (before, after) = (sized(&size, 'l')?, sized(&size, 'r')?);
            out.argument(before)
                .argument(left)
                .argument(body)
                .argument(after)
                .argument(right)
        }
        None => out
            .text(r"\mathopen")
            .group(left)
            .argument(body)
            .text(r"\mathclose")
            .group(right),
    };
    Ok(out.done())
}

/// `\bigl` or `\bigr`, from `\big`.
fn sized(size: &[Token], side: char) -> Expansion {
    let mut tokens = size.iter().filter(|token| !token.is_space()).cloned();
    match (tokens.next(), tokens.next()) {
        (Some(mut token), None) if token.is_command() => {
            token.text.push(side);
            Ok(vec![token])
        }
        _ => Err(ParseError::new("Expected a size", size.last())),
    }
}

fn ensure_math(me: &mut MacroExpander<'_>) -> Expansion {
    let body = argument(me)?;
    let out = Out::default();
    let out = match me.mode {
        Mode::Text => out.text("$").argument(body).text("$"),
        Mode::Math => out.group(body),
    };
    Ok(out.done())
}

// ---- Symbols ----

/// Scripts at the four corners of a large operator. The space of the right ones
/// is repeated on the left, so that limits stay centred below the operator.
fn sideset(me: &mut MacroExpander<'_>) -> Expansion {
    let (left, right, operator) = (argument(me)?, argument(me)?, argument(me)?);
    let out = Out::default();
    let call = match (left.is_empty(), right.is_empty()) {
        (false, false) => out.text(r"\deve@sideboth").group(left).group(right),
        (false, true) => out.text(r"\deve@sideleft").group(left),
        (true, false) => out.text(r"\deve@sideright").group(right),
        (true, true) => {
            return Ok(out
                .text(r"\mathop{")
                .argument(operator)
                .text(r"\nolimits}")
                .done());
        }
    };
    Ok(call.group(operator).done())
}

/// Indices one after the other, none above another.
fn tensor(me: &mut MacroExpander<'_>) -> Expansion {
    let base = argument(me)?;
    let mut out = indices(me)?;
    out.extend(Out::default().group(base).done());
    Ok(out)
}

fn indices(me: &mut MacroExpander<'_>) -> Expansion {
    let mut out = Out::default();
    let mut depth = 0;
    for token in argument(me)?.into_iter().rev() {
        match token.text.as_str() {
            "{" => depth += 1,
            "}" => depth -= 1,
            "^" | "_" if depth == 0 && !out.0.is_empty() => out = out.text("{}"),
            _ => {}
        }
        out.0.push(token);
    }
    Ok(out.done())
}

/// The fonts have hollow capitals and a `k`. Every other letter and digit
/// becomes its own Unicode character: the 1 is ours, and the rest comes from
/// the host's fonts or is shown as missing.
fn double_struck(me: &mut MacroExpander<'_>) -> Expansion {
    fn flush(native: &mut Vec<Token>, out: Out) -> Out {
        if native.is_empty() {
            return out;
        }
        native.reverse();
        out.native(r"\mathbb").group(std::mem::take(native))
    }
    let mut out = Out::default();
    let mut native = Vec::new();
    let mut depth = 0;
    for token in argument(me)?.into_iter().rev() {
        depth += i32::from(token.text == "{") - i32::from(token.text == "}");
        let other = match *token.text.as_bytes() {
            _ if depth > 0 => None,
            [b'k'] => None,
            [c @ b'0'..=b'9'] => char::from_u32(0x1D7D8 + u32::from(c - b'0')),
            [c @ b'a'..=b'z'] => char::from_u32(0x1D552 + u32::from(c - b'a')),
            _ => None,
        };
        match other {
            Some(c) => {
                out = flush(&mut native, out);
                out.0.push(Token::new(c, token.loc.start, token.loc.end));
            }
            None => native.push(token),
        }
    }
    Ok(flush(&mut native, out).done())
}

/// Small capitals: capitals of a smaller size. The fonts have no others.
fn small_caps(me: &mut MacroExpander<'_>) -> Expansion {
    let mut out = Out::default().text(r"\text{");
    let mut small = false;
    for mut token in argument(me)?.into_iter().rev() {
        let capital = capital(&token.text);
        let lower = capital.is_some();
        if lower != small {
            out = out.text(if lower { r"{\footnotesize " } else { "}" });
            small = lower;
        }
        if let Some(capital) = capital {
            token.text = capital;
        }
        out.0.push(token);
    }
    Ok(out.text(if small { "}}" } else { "}" }).done())
}

/// The capital of a token that is a small letter.
fn capital(token: &str) -> Option<String> {
    let mut chars = token.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let capital: String = c.to_uppercase().collect();
    (c.is_lowercase() && capital.chars().count() == 1).then_some(capital)
}

// ---- References ----

/// A label leaves a mark with its key, which draws nothing and has no space.
fn label(me: &mut MacroExpander<'_>) -> Expansion {
    let key = plain(&argument(me)?);
    Ok(Out::default().name(LABEL, &key).text("{}").done())
}

/// RaTeX wants it at the end of its row, and a label often stands behind it.
fn tag(me: &mut MacroExpander<'_>) -> Expansion {
    me.consume_spaces();
    let star = if star(me) { "*" } else { "" };
    me.consume_spaces();
    if me.future().text != "{" {
        // RaTeX says better what is missing.
        return Ok(Out::default().native(r"\tag").text(star).done());
    }
    let content = argument(me)?;
    let out = labels(me)?.native(r"\tag").text(star);
    Ok(out.group(content).done())
}

fn no_number(me: &mut MacroExpander<'_>) -> Expansion {
    Ok(labels(me)?.native(r"\notag").done())
}

/// The labels that follow.
fn labels(me: &mut MacroExpander<'_>) -> ParseResult<Out> {
    let mut out = Out::default();
    loop {
        me.consume_spaces();
        if me.future().text != r"\label" {
            return Ok(out);
        }
        me.pop_token();
        let key = plain(&argument(me)?);
        out = out.name(LABEL, &key).text("{}");
    }
}

/// A reference leaves a node with its key, in which stands what is shown if there
/// is no such label.
fn reference(me: &mut MacroExpander<'_>) -> Expansion {
    let key = plain(&argument(me)?);
    let shown = Out::default().name(REFERENCE, &key).text("{");
    Ok(shown.text(&red(&key)).text("}").done())
}

fn equation(me: &mut MacroExpander<'_>) -> Expansion {
    let key = plain(&argument(me)?);
    let shown = Out::default().name(EQUATION, &key).text("{");
    Ok(shown.text(&red(&format!("({key})"))).text("}").done())
}

// ---- Environments and tables ----

/// `\begin`, with another name for an environment that RaTeX lacks, and without
/// the parts of its arguments that RaTeX does not read.
fn begin(me: &mut MacroExpander<'_>) -> Expansion {
    let name = argument(me)?;
    let text = plain(&name);
    let is_outer = open_environments(me).is_empty();
    open_environment(me, &text);
    let is_array = matches!(text.as_str(), "array" | "darray");
    if is_array || matches!(text.as_str(), "aligned" | "alignedat" | "gathered") {
        drop_position(me);
    }
    let out = Out::default().native(r"\begin");
    if let Some(alias) = alias(&text) {
        if alias.near || (alias.wide.is_some() && !is_outer) {
            mark(me);
        }
        if alias.wide.is_some() {
            me.set_macro_global(WIDE.to_owned(), MacroDefinition::Text(text));
        }
        if let Some(rows) = alias.rows {
            rows(me)?;
        }
        keep_last_row(me)?;
        return Ok(out.text(&format!("{{{}}}", alias.other)).done());
    }
    if is_outer && matches!(text.as_str(), "align" | "align*") {
        me.set_macro_global(WIDE.to_owned(), MacroDefinition::Text(text));
    }
    let out = out.group(name);
    if !is_array {
        keep_last_row(me)?;
        return Ok(out.done());
    }
    let columns = argument(me)?;
    let columns = columns_of(me, columns)?;
    keep_last_row(me)?;
    Ok(out.group(columns).done())
}

/// `\end`. RaTeX compares the names of the two ends after an alias has changed
/// them, so two that differ only as they were written are refused here.
fn end(me: &mut MacroExpander<'_>) -> Expansion {
    let name = argument(me)?;
    let text = plain(&name);
    let drawn = |name: &str| alias(name).map(|alias| alias.other);
    if let Some(begun) = close_environment(me)
        && begun != text
        && drawn(&begun).unwrap_or(&begun) == drawn(&text).unwrap_or(&text)
    {
        return Err(ParseError::new(
            format!(r"Mismatch: \begin{{{begun}}} matched by \end{{{text}}}"),
            name.last(),
        ));
    }
    let out = Out::default().native(r"\end");
    let out = match drawn(&text) {
        Some(other) => out.text(&format!("{{{other}}}")),
        None => out.group(name),
    };
    Ok(out.done())
}

/// The name of the last environment that is set over the line.
const WIDE: &str = "deve wide";

/// What the last of these environments is. If it is not the whole formula, the
/// formula is wrong in LaTeX.
pub(super) fn wide(gullet: &MacroExpander<'_>) -> Option<Wide> {
    match gullet.get_macro(WIDE)? {
        MacroDefinition::Text(name) if matches!(name.as_str(), "align" | "align*") => {
            Some(Wide::Align)
        }
        MacroDefinition::Text(name) => alias(name)?.wide,
        _ => None,
    }
}

/// The names of the open environments as they were written, the innermost last,
/// each as a token without a place.
const OPEN: &str = "deve open";

fn open_environments<'a>(me: &'a MacroExpander<'_>) -> &'a [Token] {
    match me.get_macro(OPEN) {
        Some(MacroDefinition::Tokens { tokens, .. }) => tokens,
        _ => &[],
    }
}

fn set_open_environments(me: &mut MacroExpander<'_>, tokens: Vec<Token>) {
    let names = MacroDefinition::Tokens {
        tokens,
        num_args: 0,
    };
    me.set_macro_global(OPEN.to_owned(), names);
}

fn open_environment(me: &mut MacroExpander<'_>, name: &str) {
    let mut names = open_environments(me).to_vec();
    names.push(Token::new(name, 0, 0));
    set_open_environments(me, names);
}

/// The name of the innermost open environment, which is open no longer.
fn close_environment(me: &mut MacroExpander<'_>) -> Option<String> {
    let mut names = open_environments(me).to_vec();
    let name = names.pop()?.text;
    set_open_environments(me, names);
    Some(name)
}

/// Drops the `[t]` that moves an environment against the line. Another `[` is
/// the beginning of its first cell.
fn drop_position(me: &mut MacroExpander<'_>) {
    let mut taken = Vec::new();
    for expected in [&["["][..], &["t", "c", "b"], &["]"]] {
        taken.push(me.pop_token());
        let last = taken.last().map_or("", |token| token.text.as_str());
        if !expected.contains(&last) {
            taken.reverse();
            me.push_tokens(taken);
            return;
        }
    }
    if taken[1].text != "c" {
        mark(me);
    }
}

/// Finds the addresses of `\href` and `\url` in a row of tokens. In them `%` is
/// an ordinary character, as it is where RaTeX reads them itself.
#[derive(Default)]
pub(super) struct Addresses {
    depth: i32,
    /// The depth around the address that is read.
    around: Option<i32>,
}

impl Addresses {
    /// Takes the next token. The category code of `%` in the one after it.
    pub fn percent_after(&mut self, token: &str) -> u8 {
        const ACTIVE: u8 = 13;
        const COMMENT: u8 = 14;
        self.depth += i32::from(token == "{") - i32::from(token == "}");
        if matches!(token, r"\href" | r"\url") {
            self.around = Some(self.depth);
        } else if token != " " && self.around >= Some(self.depth) {
            self.around = None;
        }
        self.around.map_or(COMMENT, |_| ACTIVE)
    }
}

/// Changes the cells of an environment up to its end. `f` gets every cell in
/// reading order, and what ends it: `&`, `\\`, `\cr`, or the end of them all.
///
/// If the environment has no end, that is the end of the input. Everything goes
/// back to where it was read from.
///
/// An end that comes out of a macro is not seen, so each of many environments could
/// read all that is left. What they read together is limited by [`MOST_AHEAD`].
fn cells(
    me: &mut MacroExpander<'_>,
    mut f: impl FnMut(&mut Vec<Token>, &mut Token),
) -> ParseResult<()> {
    let (mut out, mut cell, mut depth) = (Vec::new(), Vec::new(), 0);
    let mut read = 0;
    let mut addresses = Addresses::default();
    loop {
        let mut token = me.pop_token();
        read += 1;
        let percent = addresses.percent_after(&token.text);
        me.lexer.set_catcode('%', percent);
        let text = token.text.as_str();
        let last = token.is_eof() || (depth == 0 && matches!(text, r"\end" | "}"));
        if last || (depth == 0 && (text == "&" || is_row_end(text))) {
            f(&mut cell, &mut token);
            out.append(&mut cell);
            out.push(token);
            if last {
                break;
            }
            continue;
        }
        // The braces around the name of an environment cancel out.
        depth += i32::from(matches!(text, "{" | r"\begin"));
        depth -= i32::from(matches!(text, "}" | r"\end"));
        cell.push(token);
    }
    out.reverse();
    me.push_tokens(out);
    let before = match me.get_macro(AHEAD) {
        Some(MacroDefinition::Tokens { num_args, .. }) => *num_args,
        _ => 0,
    };
    let read = before + read;
    if read > MOST_AHEAD {
        // Not a second time with a repair: see `Trouble`.
        return Err(ParseError::msg("Macro resource limit: tokens read ahead"));
    }
    let note = MacroDefinition::Tokens {
        tokens: Vec::new(),
        num_args: read,
    };
    me.set_macro_global(AHEAD.to_owned(), note);
    Ok(())
}

/// How many tokens were read ahead for the ends of environments, as the count of
/// arguments of a macro.
const AHEAD: &str = "deve ahead";

/// Four times the most tokens that a formula of 64 KiB can have. A usual environment
/// reads its own two or three times, and those around it do so again.
const MOST_AHEAD: usize = 4 * (64 << 10);

fn is_row_end(token: &str) -> bool {
    matches!(token, r"\\" | r"\cr")
}

/// RaTeX drops a last row whose last cell is empty, whatever its other cells
/// hold. So that cell gets a group without content.
fn keep_last_row(me: &mut MacroExpander<'_>) -> ParseResult<()> {
    let mut is_first = true;
    cells(me, |cell, end| {
        if !is_first && end.text == r"\end" && cell.iter().all(Token::is_space) {
            cell.extend(Out::default().text("{}").0);
        }
        is_first = is_row_end(&end.text);
    })
}

/// `eqnarray` has the relation in a column of its own.
fn join_relation(me: &mut MacroExpander<'_>) -> ParseResult<()> {
    let mut column = 0;
    cells(me, |_, end| {
        column = if end.text == "&" { column + 1 } else { 0 };
        if column == 2 {
            r"\relax".clone_into(&mut end.text);
        }
    })
}

/// `cases*` has text in its second column.
fn second_is_text(me: &mut MacroExpander<'_>) -> ParseResult<()> {
    let mut column = 0;
    cells(me, |cell, end| {
        if column == 1 {
            let blanks = cell.iter().take_while(|token| token.text == " ").count();
            cell.drain(..blanks);
            cell.splice(0..0, Out::default().text(r"\text{").0);
            cell.extend(Out::default().text("}").0);
        }
        column = if end.text == "&" { column + 1 } else { 0 };
    })
}

/// The next group of `rest`, a stack, without its braces and reversed.
fn next_group(rest: &mut Vec<Token>) -> Vec<Token> {
    let mut depth = 0;
    let mut group = Vec::new();
    while let Some(token) = rest.pop() {
        depth += i32::from(token.text == "{") - i32::from(token.text == "}");
        group.push(token);
        if depth == 0 {
            break;
        }
    }
    if group.first().is_some_and(|t| t.text == "{") {
        group.pop();
        group.remove(0);
    }
    group.reverse();
    group
}

/// `rest`, a reversed column specification, with `*{n}{…}` written out. What
/// RaTeX cannot read is dropped and marked.
///
/// Ends: a step takes a token, and only a repetition adds some, at most
/// [`MOST_COLUMNS`] in total, where each 32 bytes of a long one count as one.
fn columns_of(me: &mut MacroExpander<'_>, mut rest: Vec<Token>) -> Expansion {
    let mut added = 0;
    let mut out = Vec::new();
    while let Some(token) = rest.pop() {
        match token.text.as_str() {
            "@" | "!" | ">" | "<" => {
                next_group(&mut rest);
                mark(me);
            }
            "p" | "m" | "b" => {
                next_group(&mut rest);
                mark(me);
                out.push(Token::new("l", token.loc.start, token.loc.end));
            }
            "*" => {
                let times = plain(&next_group(&mut rest));
                let columns = next_group(&mut rest);
                let times: usize = times.trim().parse().map_err(|_| {
                    ParseError::new(format!("Invalid number: '{times}'"), Some(&token))
                })?;
                let size: usize = columns.iter().map(|t| 1 + t.text.len() / 32).sum();
                added = size.max(1).saturating_mul(times).saturating_add(added);
                if added > MOST_COLUMNS {
                    return Err(ParseError::new("Too many columns", Some(&token)));
                }
                for _ in 0..times {
                    rest.extend(columns.iter().cloned());
                }
            }
            _ => out.push(token),
        }
    }
    out.reverse();
    Ok(out)
}

const MOST_COLUMNS: usize = 256;

/// Not drawn: RaTeX has only lines over the whole width.
fn cline(me: &mut MacroExpander<'_>) -> Expansion {
    argument(me)?;
    mark(me);
    Ok(Vec::new())
}

/// The content goes into the first of the cells.
fn multicolumn(me: &mut MacroExpander<'_>) -> Expansion {
    let cells = count(&argument(me)?)?;
    argument(me)?;
    let body = argument(me)?;
    mark(me);
    // As `keep_last_row` does, which does not see these.
    let rest = "&{}".repeat(cells.saturating_sub(1));
    Ok(Out::default().group(body).text(&rest).done())
}

// In LaTeX the space around a text is `\belowdisplayskip`, 1 em, or for the short
// one 0.3 em. The rows beside it are closer by `\jot`, 0.3 em, than others.

/// The environments that may have a text between two rows, without their stars.
const WITH_TEXTS: [&str; 4] = ["align", "alignat", "flalign", "gather"];

fn between_rows(me: &mut MacroExpander<'_>) -> Expansion {
    text_between_rows(me, 0.7)
}

fn close_between_rows(me: &mut MacroExpander<'_>) -> Expansion {
    text_between_rows(me, 0.0)
}

/// A text at the end of a row, which `Spread::take` takes out of it. `gap` is
/// the space above and below it.
fn text_between_rows(me: &mut MacroExpander<'_>, gap: f64) -> Expansion {
    let around = open_environments(me).last();
    if !around.is_some_and(|name| WITH_TEXTS.contains(&name.text.trim_end_matches('*'))) {
        mark(me);
    }
    let body = argument(me)?;
    me.consume_spaces();
    // LaTeX has an empty row after a text at the end, and a `[` begins the next
    // row and is no distance.
    let next = match me.future().text.as_str() {
        r"\end" | "[" => "{}",
        _ => "",
    };
    let out = Out::default().text(&format!(r"\htmlStyle{{{BETWEEN_ROWS}{gap}}}{{\text"));
    Ok(out.group(body).text(r"}\\").text(next).done())
}

/// The limits keep their width.
fn smash_operator(me: &mut MacroExpander<'_>) -> Expansion {
    optional(me)?;
    let body = argument(me)?;
    mark(me);
    Ok(Out::default().argument(body).done())
}

/// A command whose options only move or measure a part of it. RaTeX does not
/// read them.
fn without_options(me: &mut MacroExpander<'_>, name: &str) -> Expansion {
    while optional(me)?.is_some() {
        mark(me);
    }
    Ok(Out::default().native(name).done())
}

fn continued_fraction(me: &mut MacroExpander<'_>) -> Expansion {
    without_options(me, r"\cfrac")
}

fn over_bracket(me: &mut MacroExpander<'_>) -> Expansion {
    without_options(me, r"\overbracket")
}

fn under_bracket(me: &mut MacroExpander<'_>) -> Expansion {
    without_options(me, r"\underbracket")
}

// ---- physics ----

fn derivative(me: &mut MacroExpander<'_>) -> Expansion {
    quotient(me, r"\mathrm{d}")
}

fn partial_derivative(me: &mut MacroExpander<'_>) -> Expansion {
    quotient(me, r"\partial ")
}

/// `\dv[n]{f}{x}`, or `\dv{x}` for the operator alone.
fn quotient(me: &mut MacroExpander<'_>, d: &str) -> Expansion {
    let order = optional(me)?;
    let first = argument(me)?;
    let (function, variable) = match me.future().text == "{" {
        true => (first, argument(me)?),
        false => (Vec::new(), first),
    };
    let out = Out::default();
    let fraction = match order {
        Some(n) => out
            .text(r"\deve@ordered{")
            .text(d)
            .text("}")
            .group(n)
            .group(function)
            .group(variable),
        None => out
            .text(r"\frac{")
            .text(d)
            .argument(function)
            .text("}{")
            .text(d)
            .argument(variable)
            .text("}"),
    };
    Ok(fraction.done())
}

/// `\braket{a|b}` of the package braket, or `\braket{a}{b}` of physics.
fn bracket(me: &mut MacroExpander<'_>) -> Expansion {
    let left = argument(me)?;
    let out = Out::default();
    Ok(match me.future().text == "{" {
        true => {
            let right = argument(me)?;
            let out = out.text(r"\left\langle").argument(left);
            out.text(r"\middle\vert")
                .argument(right)
                .text(r"\right\rangle")
        }
        false => {
            let out = out.text(r"\mathinner{\langle").group(left);
            out.text(r"\rangle}")
        }
    }
    .done())
}

/// `\qty(…)`: brackets of the right size around everything up to their pair.
fn quantity(me: &mut MacroExpander<'_>) -> Expansion {
    me.consume_spaces();
    let open = me.pop_token();
    let close = match open.text.as_str() {
        "(" => ")",
        "[" => "]",
        "|" => "|",
        r"\{" => r"\}",
        _ => return Err(ParseError::new("Expected a bracket", Some(&open))),
    };
    let unclosed = || ParseError::new(format!("Expected '{close}'"), Some(&open));
    let (mut braces, mut depth) = (0, 0);
    let mut out = Out::default()
        .text(r"\mathopen{}\mathclose{\left")
        .text(&open.text);
    loop {
        let token = me.pop_token();
        match token.text.as_str() {
            _ if token.is_eof() => return Err(unclosed()),
            "{" => braces += 1,
            "}" if braces == 0 => return Err(unclosed()),
            "}" => braces -= 1,
            text if braces == 0 && text == close => {
                if depth == 0 {
                    return Ok(out.text(r"\right").text(close).text("}").done());
                }
                depth -= 1;
            }
            text if braces == 0 && text == open.text => depth += 1,
            _ => {}
        }
        out.0.push(token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_arguments_spend_the_parsers_copy_budget() {
        // Test the expander alone. Each individual call fits. Reading a
        // small series of them on the same expander must exhaust its
        // allowance for copies, well before its allowance for calls.
        let arg = "x".repeat(3000);
        for call in [
            format!(r"\sideset{{{arg}}}{{}}\sum"),
            format!(r"\sideset{{}}{{{arg}}}\sum"),
            format!(r"\sideset{{a}}{{b}}{{{arg}}}"),
            format!(r"\dv[{arg}]{{x}}"),
            format!(r"\pdv[{arg}]{{f}}{{x}}"),
        ] {
            let mut me = MacroExpander::new("", Mode::Math);
            install(&mut me);
            let mut read = || -> ParseResult<()> {
                me.push_tokens(Out::default().text(&call).done());
                while !me.expand_next_token()?.is_eof() {}
                Ok(())
            };
            read().unwrap();
            let result: ParseResult<()> = (1..40).try_for_each(|_| read());
            assert!(result.unwrap_err().message.contains("resource limit"));
        }
    }

    /// Also if the body has no use for the argument, so that nothing else would
    /// count the copies.
    #[test]
    fn a_default_spends_the_parsers_copy_budget_at_each_call() {
        let long = "x".repeat(3000);
        for definition in [
            format!(r"\newcommand{{\a}}[1][{long}]{{y}}"),
            format!(r"\newcommand{{\a}}[2][{long}]{{#2}}"),
            format!(r"\newcommand{{\a}}{{{long}}}"),
        ] {
            let mut me = MacroExpander::new("", Mode::Math);
            install(&mut me);
            let mut read = |tex: &str| -> ParseResult<()> {
                me.push_tokens(Out::default().text(tex).done());
                while !me.expand_next_token()?.is_eof() {}
                Ok(())
            };
            read(&definition).unwrap();
            read(r"\a z").unwrap();
            let result: ParseResult<()> = (1..40).try_for_each(|_| read(r"\a z"));
            let error = result.expect_err(&definition[..24]);
            assert!(error.message.contains("resource limit"));
        }
    }

    /// The end of an environment can come out of a macro, where nobody sees it ahead.
    #[test]
    fn looking_ahead_for_the_end_of_an_environment_is_limited() {
        let hidden = r"\def\e{\end{matrix}}".to_owned();
        let text = hidden + &r"\begin{matrix}x\e ".repeat(100);
        assert!(expanded(&(text.clone() + "x")).is_ok());
        let error = expanded(&(text + &"x".repeat(30_000))).unwrap_err();
        assert!(error.message.contains("resource limit"), "{error:?}");
        // Usual ones, of the longest text that is read.
        let row = "a&b&c\\\\".repeat(20);
        let one = format!(r"\begin{{cases*}}{row}\end{{cases*}}");
        let many = one.repeat((64 << 10) / one.len());
        assert!(expanded(&many).is_ok());
        let deep = r"\begin{matrix}".repeat(32) + &"a&b".repeat(1_000);
        assert!(expanded(&(deep + &r"\end{matrix}".repeat(32))).is_ok());
    }

    /// A formula can write any name of letters and `@`.
    #[test]
    fn no_definition_of_a_formula_is_a_note_of_the_table() {
        for note in [MARKED, WIDE, OPEN, AHEAD] {
            let read = Out::default().text(note).0;
            assert!(read.iter().all(|token| token.text != note), "{note}");
            // The name that is defined is that of one token.
            for command in ["new", "renew", "provide"] {
                for name in [note.to_owned(), format!(r"\{note}")] {
                    let tex = format!(r"\{command}command{{{name}}}[1][multline]{{multline}}");
                    let operator = format!(r"\DeclareMathOperator{{{name}}}{{multline}}");
                    let paired = format!(r"\DeclarePairedDelimiter{{{name}}}{{(}}{{)}}");
                    for tex in [tex, operator, paired] {
                        let mut me = MacroExpander::new(&tex, Mode::Math);
                        install(&mut me);
                        while me.expand_next_token().is_ok_and(|token| !token.is_eof()) {}
                        assert!(me.get_macro(note).is_none(), "{tex}");
                    }
                }
            }
        }
        for name in [r"\deve@open", r"\deve@wide", r"\deve@marked"] {
            let mut me = MacroExpander::new("", Mode::Math);
            install(&mut me);
            let tokens = Out::default().text("multline").done();
            me.set_macro(
                name.to_owned(),
                MacroDefinition::Tokens {
                    tokens,
                    num_args: 0,
                },
            );
            me.set_text_macro(r"\deve@wide", "multline");
            assert_eq!(open_environments(&me).len(), 0, "{name}");
            assert!(wide(&me).is_none() && !marked(&me), "{name}");
        }
    }

    /// What is left of `tex` when nothing in it can be expanded any more.
    fn expanded(tex: &str) -> ParseResult<String> {
        let mut me = MacroExpander::new(tex, Mode::Math);
        install(&mut me);
        let mut out = String::new();
        loop {
            let token = me.expand_next_token()?;
            if token.is_eof() {
                return Ok(out);
            }
            out += &token.text;
        }
    }

    #[test]
    fn no_name_of_a_formula_is_one_that_a_default_needs() {
        for other in ["short", "body", "default"] {
            let own = format!(r"\newcommand{{\a@{other}}}{{\a[z]}}");
            for tex in [
                format!(r"\newcommand{{\a}}[1][x]{{#1}}{own}\a[y]\a\a@{other}"),
                format!(r"{own}\newcommand{{\a}}[1][x]{{#1}}\a[y]\a\a@{other}"),
            ] {
                assert_eq!(expanded(&tex).unwrap(), "yxz", "{tex}");
            }
        }
    }

    /// RaTeX expands 1,000 macros in a formula. A call with a default is three.
    #[test]
    fn a_command_with_a_default_can_be_called_333_times() {
        for call in [r"\a", r"\a[y]"] {
            let calls = |n| r"\newcommand{\a}[1][]{b}".to_owned() + &call.repeat(n);
            // The definition is one too.
            assert_eq!(expanded(&calls(333)).unwrap(), "b".repeat(333));
            let error = expanded(&calls(334)).unwrap_err();
            assert!(error.message.contains("Too many expansions"));
        }
    }

    #[test]
    fn a_definition_is_read_only_as_far_as_it_agrees() {
        let says = |tokens: &[&str], text| {
            let tokens = tokens.iter().rev().map(|token| Token::new(*token, 0, 0));
            says(&tokens.collect::<Vec<_>>(), text)
        };
        assert!(says(&[r"\a", "b", "c"], r"\abc"));
        assert!(!says(&[r"\a", "b"], r"\abc"));
        assert!(!says(&[r"\a", "b", "c", "d"], r"\abc"));
        assert!(says(&[], "") && !says(&[], "a"));
        // What an unknown command draws is not a definition, and all else is one.
        let mut me = MacroExpander::new("", Mode::Math);
        install(&mut me);
        unknown(&mut me, r"\foo");
        assert!(!is_defined(&me, r"\foo"));
        let long = red(r"\foo") + "x";
        for body in ["y", &long, &red(r"\fo")] {
            define(&mut me, r"\foo".into(), Out::default().text(body).done(), 0);
            assert!(is_defined(&me, r"\foo"));
        }
        // The question itself reads no more, however long the definition is.
        let start = red(r"\foo");
        let most = Out::default().text(&start).0.len() + 1;
        for (body, most) in [("a".repeat(30_000), 1), (start + &"a".repeat(30_000), most)] {
            define(
                &mut me,
                r"\foo".into(),
                Out::default().text(&body).done(),
                0,
            );
            READ.set(0);
            assert!(is_defined(&me, r"\foo"));
            assert_eq!(READ.get(), most);
        }
    }

    #[test]
    fn a_long_column_is_not_repeated_often() {
        let columns = |tex: &str| {
            let mut me = MacroExpander::new("", Mode::Math);
            let tokens = Out::default().text(tex).done();
            columns_of(&mut me, tokens).map(|columns| plain(&columns))
        };
        let long = format!(r"\{}", "x".repeat(40_000));
        for (times, column) in [
            (256, &*long),
            (2, &long),
            (257, "c"),
            (257, ""),
            (9, r"*{9}{*{9}{c}}"),
        ] {
            let error = columns(&format!("*{{{times}}}{{{column}}}")).unwrap_err();
            assert_eq!(error.message, "Too many columns");
        }
        assert_eq!(columns(r"*{2}{\cols}").unwrap(), r"\cols\cols");
        assert_eq!(columns("*{256}{c}").unwrap(), "c".repeat(256));
        let usual = r"*{20}{>{\centering\arraybackslash}p{3cm}}|";
        assert_eq!(columns(usual).unwrap(), "l".repeat(20) + "|");
    }

    /// Whatever is made here and not read from the formula has no place in it.
    #[test]
    fn what_is_made_has_no_place() {
        let made = Out::default().text(&red(&"x".repeat(5000)));
        assert!(made.0.len() > 5000);
        assert!(made.0.iter().all(|token| token.loc.start == 0));
        let mut me = MacroExpander::new("", Mode::Math);
        open_environment(&mut me, "a");
        let open = open_environments(&me);
        assert_eq!((open[0].text.as_str(), open[0].loc.start), ("a", 0));
    }
}
