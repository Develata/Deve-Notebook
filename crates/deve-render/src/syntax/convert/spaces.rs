//! Whether the spaces and line breaks at the seams of a join mean nothing.
//!
//! TeX reads a line break as a space, and in math mode a space does nothing.
//! There are three exceptions, and for each a rule that keeps it out:
//!
//! 1. **Text.** A space is seen in `\text{…}` and in the cells of some
//!    environments. So a seam lies outside of all braces and environments.
//! 2. **A command that reads what follows by itself,** such as `\verb`, a
//!    definition, or a command that was defined with a delimiter. The others
//!    skip spaces before an argument, and what they do does not depend on one.
//!    So every command of the formula is one of the tables below, and none that
//!    the macros of the settings mention.
//! 3. **A token that a space ends or is a part of:** a control space, a
//!    comment, and an accent after `=`. So no token reaches into a seam, and
//!    the formula has neither comments nor such accents. The end of a command
//!    is no matter, since `=` is not a letter.

use std::ops::Range;

/// Commands that take nothing, by the name after the backslash.
const SIGNS: &str = "\
    alpha beta gamma delta epsilon varepsilon zeta eta theta vartheta iota kappa \
    varkappa lambda mu nu xi pi varpi rho varrho sigma varsigma tau upsilon phi \
    varphi chi psi omega Gamma Delta Theta Lambda Xi Pi Sigma Upsilon Phi Psi Omega \
    le leq leqslant ge geq geqslant ne neq ll gg equiv sim simeq approx cong propto \
    prec succ preceq succeq subset supset subseteq supseteq subsetneq supsetneq in ni \
    notin mid nmid parallel perp models vdash dashv \
    to gets mapsto leftarrow rightarrow leftrightarrow Leftarrow Rightarrow \
    Leftrightarrow longleftarrow longrightarrow longleftrightarrow Longleftarrow \
    Longrightarrow Longleftrightarrow longmapsto hookrightarrow hookleftarrow \
    uparrow downarrow Uparrow Downarrow implies impliedby iff \
    pm mp times div cdot ast star circ bullet cap cup setminus sqcup sqcap wedge vee \
    land lor lnot neg oplus ominus otimes odot dots ldots cdots vdots ddots colon \
    sum prod coprod int iint iiint oint bigcup bigcap bigsqcup bigoplus bigotimes \
    bigvee bigwedge \
    sin cos tan cot sec csc arcsin arccos arctan sinh cosh tanh coth log ln lg exp \
    lim limsup liminf sup inf max min arg deg det dim ker gcd hom Pr \
    infty partial nabla forall exists nexists emptyset varnothing ell hbar imath jmath \
    Re Im aleph angle prime top bot triangle square therefore because \
    langle rangle lvert rvert lVert rVert vert Vert lfloor rfloor lceil rceil lbrace \
    rbrace lbrack rbrack \
    quad qquad displaystyle textstyle scriptstyle scriptscriptstyle";

/// Commands with one argument.
const ONE: &str = "\
    sqrt hat widehat check tilde widetilde bar vec dot ddot acute grave breve \
    overline underline overbrace underbrace overrightarrow overleftarrow \
    mathrm mathbf mathit mathsf mathtt mathnormal mathcal mathbb mathfrak mathscr \
    boldsymbol operatorname text textrm textbf textit";

/// Commands with two arguments.
const TWO: &str = "frac dfrac tfrac cfrac binom dbinom tbinom overset underset stackrel";

/// Commands with a delimiter.
const SIZES: &str = "\
    left right middle big Big bigg Bigg bigl Bigl biggl Biggl bigr Bigr biggr Biggr \
    bigm Bigm biggm Biggm";

/// Commands that stand after a large operator.
const LIMITS: &str = "limits nolimits";

const ENVIRONMENTS: &str = "\
    matrix pmatrix bmatrix Bmatrix vmatrix Vmatrix smallmatrix array cases aligned \
    alignedat gathered split";

/// Commands of one sign that take nothing.
const SYMBOLS: &str = "{}|,:;!%_&#";

/// The other signs of ASCII that are tokens of their own. `%`, `#` and `$` are
/// not among them, since they begin a comment, a parameter and a formula.
const PLAIN: &str = " \t\r\n+-*/=()[].,:;<>|!?'^_~";

/// Whether taking `seams` out of `tex` leaves its meaning, whatever commands the
/// text `macros` defines. The seams are ranges of spaces and line breaks beside
/// a `=`, in their order.
///
/// Without `macros` nothing is known of them, and no command is safe.
///
/// O(length of the formula + its commands · length of the macros).
pub(super) fn mean_nothing(
    tex: &str,
    seams: impl Iterator<Item = Range<usize>>,
    macros: Option<&str>,
) -> bool {
    read(tex, seams, macros).is_some()
}

fn read(tex: &str, seams: impl Iterator<Item = Range<usize>>, macros: Option<&str>) -> Option<()> {
    let is_listed = |name: &str| {
        let lists = [SIGNS, ONE, TWO, SIZES, LIMITS];
        let mut names = lists.iter().flat_map(|list| list.split(' '));
        names.any(|n| n == name)
    };
    let is_free = |name: &str| macros.is_some_and(|macros| !mentions(macros, name));
    let mut seams = seams.peekable();
    let mut depth = 0_u32;
    let mut at = 0;
    while let Some(sign) = tex[at..].chars().next() {
        if seams.next_if(|seam| seam.start == at).is_some() && depth > 0 {
            return None;
        }
        at += sign.len_utf8();
        match sign {
            '{' => depth += 1,
            '}' => depth = depth.checked_sub(1)?,
            '&' if depth > 0 => {}
            '\\' => {
                let rest = &tex[at..];
                let word = rest.len()
                    - rest
                        .trim_start_matches(|c: char| c.is_ascii_alphabetic())
                        .len();
                let name = &rest[..word.max(rest.chars().next()?.len_utf8())];
                at += name.len();
                let is_known = match name {
                    "begin" | "end" => {
                        let group = tex[at..].strip_prefix('{')?;
                        let kind = &group[..group.find('}')?];
                        at += kind.len() + 2;
                        depth = match name {
                            "begin" => depth + 1,
                            _ => depth.checked_sub(1)?,
                        };
                        ENVIRONMENTS.split(' ').any(|n| n == kind) && is_free(kind)
                    }
                    // The end of a row, which has a meaning only in an environment.
                    "\\" => depth > 0,
                    " " | "\t" | "\r" | "\n" => true,
                    _ if word > 0 => is_listed(name),
                    _ => SYMBOLS.contains(name),
                };
                if !is_known || !is_free(name) {
                    return None;
                }
            }
            // An accent is one token with the sign before it.
            '\u{300}'..='\u{36f}' => return None,
            _ if !sign.is_ascii() || sign.is_ascii_alphanumeric() || PLAIN.contains(sign) => {}
            _ => return None,
        }
        // The last token went into a seam.
        if seams.peek().is_some_and(|seam| seam.start < at) {
            return None;
        }
    }
    (depth == 0).then_some(())
}

/// Whether the command stands anywhere in `macros`. Then it may be defined there.
/// Whether it is only used cannot be told without running them.
fn mentions(macros: &str, name: &str) -> bool {
    let is_word = name.starts_with(|c: char| c.is_ascii_alphabetic());
    macros.match_indices('\\').any(|(at, _)| {
        let after = macros[at + 1..].strip_prefix(name);
        after.is_some_and(|rest| {
            !(is_word && rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '@'))
        })
    })
}

#[cfg(test)]
mod tests;
