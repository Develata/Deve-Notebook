# Issues for RaTeX upstream

> Historical record. For current scope and status see [work/6a-render.md](../../work/6a-render.md).

Posted on 2026-12-21 with the owner's approval: 1 is [#207](https://github.com/erweixin/RaTeX/issues/207), 2 is [#208](https://github.com/erweixin/RaTeX/issues/208), 3 is [#209](https://github.com/erweixin/RaTeX/issues/209), 4 is [#210](https://github.com/erweixin/RaTeX/issues/210). Each also carries the versions it was checked on.

Target: <https://github.com/erweixin/RaTeX>. Each draft was reproduced on `main` at `e907689a9` (2026-12-21) and on 0.1.16. Searches of the tracker on that day found no duplicate.

RaTeX has no written rule on AI-assisted posts. Its repository carries an `AGENTS.md`, and disclosed AI-assisted pull requests (#180, #181) were merged. Each issue therefore ends with this line, which is true only once the owner has read the draft:

> AI disclosure: this report was prepared with an AI coding assistant (Claude). I have read it and am responsible for its accuracy.

Not drafted, because upstream already has them: placement of `\tag` ([#175](https://github.com/erweixin/RaTeX/issues/175)) and recovery from parse errors ([#199](https://github.com/erweixin/RaTeX/issues/199), open pull request [#200](https://github.com/erweixin/RaTeX/pull/200)).

## 1. `\newcommand` with an optional argument is accepted but parsed wrongly

`\newcommand{\foo}[1][x]{#1^2}\foo+\foo[y]`

- **Expected (LaTeX):** `x^2 + y^2`.
- **Actual:** `parse()` returns `Ok`, and the result shows the pieces of the definition: `x]#1^2[[y]`. KaTeX 0.19.1 rejects the same input with a parse error.
- **Cause, from reading the source:** `handle_newcommand` in `macro_expander.rs` reads `[1]` and then calls `consume_arg` for the body. With a default value present, the next token is `[`, so `[` becomes the body and `x]{#1^2}` is left in the input.

Supporting the default value would be best. Until then, an error would be safer than a wrong formula, because the caller cannot tell that anything went wrong.

## 2. `\boldsymbol` and `\bm` leave `\nabla` and other symbols regular

`\nabla\ \boldsymbol{\nabla}\ \mathbf{\nabla}`

- **Expected:** the second nabla is bold. LaTeX does this, and KaTeX 0.19.1 gives it the `mathbf` class.
- **Actual:** the second nabla is the regular glyph, and only `\mathbf{\nabla}` is bold. In my output `\partial`, `\infty`, `+` and `\le` also stay regular under `\boldsymbol`.
- **Likely cause, from reading the source:** `boldsymbol` maps to `MathBoldItalic` only. When that font lacks the glyph, layout falls back to the regular rendering and does not try `Main-Bold`.

## 3. A character that no font covers is drawn as empty space, with no signal

`a\,𝟙_{A}\,b` (U+1D7D9, the usual indicator function in probability)

- **Setup:** `ratex-render` with `embed-fonts` on macOS; the fallback font found was Arial Unicode.
- **Actual:** the space for the character is reserved but nothing is drawn, and rendering returns `Ok`. `𝟘` and `𝟚` behave the same way; `𝔸`, `𝒜` and `𝕜` are fine.
- **Expected:** a visible placeholder, or a way for the caller to learn that a glyph is missing. In mathematics a silently missing symbol changes the meaning of the formula.

`layout_with_fallback_provider` on `main` lets a host supply the glyph, which helps, but a host first has to know that one is missing.

## 4. Feature request: common amsmath and mathtools syntax

I compared RaTeX with pdfLaTeX on 115 formulas from ordinary mathematical writing. Most matched well. These commands are rejected (KaTeX 0.19.1 rejects them too):

- environments: `multline`, `flalign`;
- inside alignments and arrays: `\intertext`, `\cline`, `\multicolumn`, `@{...}` column specifications;
- commands: `\DeclareMathOperator`, `\DeclarePairedDelimiter`, `\sideset`, `\prescript`, `\sfrac`, `\fint`, `\mspace`, `\ensuremath`, `\iddots`;
- double-struck digits: `\mathbbm{1}`, `\mathds{1}`.

One difference is by KaTeX's design rather than an omission: `\mathop{\mathrm{ess\,sup}}_{x}` in display style puts the subscript at the side, while LaTeX puts it below.

RaTeX already goes beyond KaTeX with `\slashed`, `\centernot` and `prooftree`. Which of these would be in scope?
