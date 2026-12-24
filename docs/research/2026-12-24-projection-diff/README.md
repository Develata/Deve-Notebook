# From a file saved outside to an edit: which diff, and against which version

**Result.** Three choices for Phase 3's spec (`docs/work/3-intake.md`), all proposed.

1. **The diff compares lines first, then the characters inside the lines that differ.** Diff v1 (`docs/work/2-p5.md`, 6b) gives up on two saves that people make: changing all line breaks of a long file, and indenting 2,000 lines. It then replaces the whole text, and every character loses its identity and its author. Lines first keeps all of them, with no second search algorithm: the same search runs over lines and then over characters.
2. **The version to compare with is the nearest of those the file held recently, not always the last.** Comparing always with the last version silently took the host's own edits back in 92 % of the histories in which the writer had loaded an older one. The rule proposed here took none back in 1,500 of them. It asked in 5 %.
3. **The host must notice when it no longer knows the old version.** With a list that had dropped it, the nearest version was a wrong one, and 85 % of the histories lost an edit of the host's. The rule asks there instead: 95 %, with 3 % still undone.

Both scripts are models in Python. Nothing here is product code, and no times are given (D68): work is counted in steps of the search.

| File | What |
|---|---|
| `diffs.py` | Three ways to compare, on 21 cases whose true history is known. Run: `python3 -I diffs.py [case ...]`, half a minute |
| `bases.py` | Three rules for the version to compare with, on random histories. Run: `python3 -I bases.py [histories]`, two minutes for the 1,500 below |

## Which diff

Each case is built from characters that carry identities, so that the script can count what a diff gets wrong. **Lost** is a character that was kept and that the diff deletes and enters again: its identity and author change. The three ways:

- **`chars`** is diff v1: Myers' search over characters, with the bounds `D_max = 10⁴` and `W_max = 10⁷` that 6b proposes. If a bound is reached, the middle is replaced whole. The script first checks this copy against the reference implementation on 3,000 random pairs.
- **`lines`** runs the same search over lines, where two lines count as equal if they differ only in spaces, tabs or the line break. Inside each pair of such lines, and inside each block that has no partner, it runs `chars`. A block whose kept runs are shorter than 4 characters on average is replaced whole, because such runs are letters that two unrelated sentences share.
- **`histogram`** is `lines` with git's rule for the lines: begin at the rarest line that both have.

| Case (characters) | `chars`: lost, changes, work | `lines`: lost, changes, work |
|---|---|---|
| LF to CRLF, 26,436 breaks (1,385,717) | **1,385,648**, 1, gave up | 0, 26,436, 0 |
| LF to CRLF, 3,066 breaks (160,209) | 0, 3,066, 4,861,852 | 0, 3,066, 0 |
| 2,000 lines indented differently (76,511) | **68,501**, 1, gave up | 0, 2,000, 42,412 |
| One word replaced 900 times (192,995) | **187,746**, 1, gave up | 0, 1,378, 406,398 |
| Trailing spaces removed (146,443) | 0, 750, 1,342,453 | 0, 750, 0 |
| A paragraph moved (13,252) | 8, 12, 174,111 | 3, 2, 49 |
| A section of 8 KB written anew (19,744) | 0, 1, gave up | 3, 24, 1,776,258 |
| A Chinese section written anew (7,794) | 0, 167, 2,039,953 | 2, 8, 253,954 |
| A table of 500 rows gets a column (11,252) | 0, 500, 2,110,505 | 0, 500, 2,486,256 |
| A new text of 100 KB (97,691) | 0, 1, gave up | 0, 300, gave up in 150 blocks |

The other cases (one word, one paragraph, the last line break, an item in a list of equal items, both ends of 1 MB and so on) come out alike in all three. `python3 -I diffs.py` prints them all.

- **ADR 0022 asks** that a change of line breaks changes nothing but line breaks. The script asserts this of `lines` in all five such cases. `chars` fails it for a long file.
- **`histogram` is not worth a second algorithm.** Its results are those of `lines`, except for the new text of 100 KB, where it gives up at once and replaces the whole.
- **A text written anew costs the most.** The bound on the work holds there: what is left when it is reached is replaced whole, block by block.

**Not covered:** the cases are made by a generator with an even mix of words, not taken from real notes. The bound of 4 characters was chosen by looking at these cases.

## Against which version

A program loads a version, the host then publishes others, and the program saves over the last one. Its text lacks what the host brought. Nothing in the file says whether the writer deleted that or never saw it. `docs/work/3-intake.md` states the rule in full; `proposed` here is that rule without its time limits.

1,500 histories for each kind of writer, over one to four versions of a text of six paragraphs, 40 % of them in Chinese. The outcome is compared with the merge from the version that was truly loaded.

| The writer | Rule | Right | Asked | The host's edit undone | A deletion not carried out | Other |
|---|---|---|---|---|---|---|
| had loaded an older version | always the last | 0.1 % | – | **92.4 %** | 0.9 % | 6.7 % |
| | the nearest | 99.5 % | – | 0.1 % | 0.3 % | 0.2 % |
| | **proposed** | 94.7 % | 5.1 % | 0 | 0.1 % | 0.1 % |
| had loaded an older version, which has left the host's list | always the last | 0.1 % | – | **92.4 %** | 0.9 % | 6.7 % |
| | the nearest | 0.1 % | – | **85.1 %** | 1.9 % | 12.9 % |
| | **proposed** | 0.1 % | 95.4 % | 2.9 % | 0.3 % | 1.3 % |
| had loaded the last version | always the last | 100 % | – | – | – | – |
| | the nearest | 99.9 % | – | – | 0.1 % | – |
| | **proposed** | 99.9 % | 0.1 % | – | – | – |
| had loaded the last, and cuts 30 % or more of what the host wrote last | always the last | 100 % | – | – | – | – |
| | the nearest | 64.5 % | – | – | **35.5 %** | – |
| | **proposed** | 65.1 % | 34.1 % | – | 0.9 % | – |
| had loaded the last, and deletes all that the host wrote last | always the last | 100 % | – | – | – | – |
| | the nearest | 20.1 % | – | – | **79.9 %** | – |
| | **proposed** | 39.6 % | 26.1 % | – | 34.3 % | – |

- **No rule can be right in the first and the last kind at once.** A writer who loaded the old version and changes a word elsewhere saves the same bytes as one who loaded the new version, deletes all of what the host brought, and changes that word. The proposed rule reads such a text as the first. The text of the host then stays although the writer deleted it, and the spec puts a mark there. The other reading loses a confirmed edit without a word.
- **Half of the last two kinds is a deletion and nothing else.** Where it is a deletion of all, the text saved is exactly an older version. That is taken as a deliberate return, and here it is right. A program that saves an old buffer unchanged makes the same bytes, which this script does not try. The spec puts that choice to the owner.
- **What is left of the second kind** (2.9 % and 1.3 %) are small changes of the host's, a letter or a few, that E holds by chance or lacks only in part. Only the mark tells of them.
- **These shares are not frequencies.** The kinds of writer are not equally common, and the script says nothing about how common they are. The last two are made so as to hit the rule where it is weakest.

**Not covered:** several writers at once and the order of the host's steps. Those are in the model of the publish (`../2026-12-24-projection-publish/`), which in turn knows no characters.
