# From a file saved outside to an edit: which diff, and against which version

> Historical record. For current scope and status see [work/3.md](../../work/3.md).

**Result.** Three choices for Phase 3's spec (`docs/work/3-intake.md`), approved by the owner (D125, amended by D151).

1. **The diff compares lines first, then the characters inside the lines that differ.** Diff v1 (`docs/work/2-p5.md`, 6b) gives up on two saves that people make: changing all line breaks of a long file, and indenting 2,000 lines. It then replaces the whole text, and every character loses its identity and its author. Lines first keeps all of them, with no second search algorithm: the same search runs over lines and then over characters.
2. **Nothing in a saved file says which version its writer had loaded.** The rule takes the nearest of the versions that lay in the file. Taking always the last one undid the host's own edits in every such history. The rule undid one in 0.3 % and asked in 5 %.
3. **Whatever a save takes back is marked.** In all 88,992 small histories, and in all random ones, a piece that came to the file and is gone from the document after the save has a mark. Without a mark went only a deletion of the host's that came back in part, in 0.1 %. Where one publish brings text of several writers, that takes a finer cut, and [a small hole is left](#several-writers-in-one-publish).
4. **The host must notice when it no longer knows the old version,** and ask. Without that rule 94 % of such histories undo an edit, more than half of them with no mark.

*Revised on 2026-12-25 after three reviews.* The first: `diffs.py` found more changes than needed where a line break was replaced by a longer run of them, and `bases.py` is new. The second: a version counts as the last one if only saves lie between them, and that comes before the question which is nearest, in the text as it always did in the script; a deletion that comes back is measured on the characters; [three more small cases](#small-cases); and the limit of the comparison of breaks has a check. The third: a change of breaks alone is the smallest up to a distance of 10,000 in each gap, where before the work of the save cut in at about a third of that; and the marks are taken from the document after the save, not from the saved text alone.

*Revised on 2026-12-27,* after the review of Phase 3's first code: [the work](#the-work) has two budgets in place of one, reading is not counted, a version that cannot be the nearest is not compared, and there are more small cases (D151). No share in the tables below changed. The same day, after two random walks over the code of M3 (seeds 19 and 2006) lost a passage without a mark: [several writers in one publish](#several-writers-in-one-publish), with `marks.py`.

The scripts are models in Python. Nothing here is product code, and no times are given (D68): work is counted in steps of the search.

| File | What |
|---|---|
| `diffs.py` | Three ways to compare, on 21 cases whose true history is known. Run: `python3 -I diffs.py [case ...]`, a minute and a half |
| [`diff_v1.py`](../2026-12-15-p5-diff/diff_v1.py) | Diff v1 as P5 defines it, in another folder. Both scripts use its search and its slide |
| `bases.py` | The rule for the version to compare with: on five sequences with two possible writers, on every small history, and on random ones, with one part left out at a time. Run: `python3 -I bases.py [histories]`, seven minutes on four cores for the 1,500 below. `python3 -I bases.py work` prints the tables of [the work](#the-work) |
| `marks.py` | How to cut what one publish brings, in five ways. Run: `python3 -I marks.py [histories]`, some minutes on two cores for the 400 below. `python3 -I marks.py before` counts the marks on the random histories of `bases.py`, in four and a half |

## Which diff

Each case is built from characters that carry identities, so that the script can count what a diff gets wrong. **Lost** is a character that was kept and that the diff deletes and enters again: its identity and author change. The three ways:

- **`chars`** is diff v1: Myers' search over characters, with the bounds `D_max = 10⁴` and `W_max = 10⁷` that 6b proposes. If a bound is reached, the middle is replaced whole. The script first checks this copy against the reference implementation on 3,000 random pairs.
- **`lines`** runs the same search over lines. A line owns the whole run of line breaks after it, and two lines count as equal if they differ only in spaces, tabs or that run. Texts that differ in line breaks alone are compared break by break: without a search where one run of breaks lies in the other, as in every conversion, and else by the same search with no bound but the distance of 10⁴ (`exact`). It needs one bit for each point that it visits. Inside each pair of such lines, and inside each block that has no partner, it runs `chars`. A block whose kept runs are shorter than 4 characters on average is replaced whole, because such runs are letters that two unrelated sentences share.
- **`histogram`** is `lines` with git's rule for the lines: begin at the rarest line that both have.

| Case (characters) | `chars`: lost, changes, work | `lines`: lost, changes, work |
|---|---|---|
| LF to CRLF, 26,436 breaks (1,385,717) | **1,385,648**, 1, gave up | 0, 26,436, 0 |
| LF to CRLF, 3,066 breaks (160,209) | 0, 3,066, 4,861,852 | 0, 3,066, 0 |
| 2,000 lines indented differently (76,511) | **68,501**, 1, gave up | 0, 2,000, 42,412 |
| One word replaced 900 times (192,995) | **187,746**, 1, gave up | 0, 1,378, 604,894 |
| Trailing spaces removed (146,443) | 0, 750, 1,342,453 | 0, 750, 0 |
| A paragraph moved (13,252) | 8, 12, 174,111 | 3, 2, 23 |
| A section of 8 KB written anew (19,744) | 0, 1, gave up | 0, 1, gave up |
| A Chinese section written anew (7,794) | 0, 167, 2,039,953 | 2, 1, 2,040,103 |
| A table of 500 rows gets a column (11,252) | 0, 500, 2,110,505 | 0, 500, 2,486,256 |
| A new text of 100 KB (97,691) | 0, 1, gave up | 0, 1, gave up |

The other cases (one word, one paragraph, the last line break, an item in a list of equal items, both ends of 1 MB and so on) come out alike in all three. `python3 -I diffs.py` prints them all.

- **ADR 0022 asks** that a change of line breaks changes nothing but line breaks. The script asserts this of `lines` in all five such cases, and that the change is the smallest there is: for every pair of runs of up to four breaks, and for 3,000 random texts. `chars` fails it for a long file.
- **One limit, also with a check:** 5,000 CR and then 5,000 LF, in one gap between two letters, become 5,000 LF and then 5,000 CR by the smallest change, which is 10,000 characters. With 5,001 of each it is above the bound, and the run is replaced whole. Nothing but breaks changes there either.
- **The work of the save does not bound this search.** If it did, 3,000 of each would be replaced whole, 12,000 characters in place of 6,000: the search takes 1.8·10⁷ steps. The script keeps that rule as a control. The [limit of a save](../../work/3.md#decided) (D132) is the sum of CR and LF insertions and deletions over searched gaps. A search that gives up counts as 10,000. A gap needing no search adds zero. `exact` finds the same moves as diff v1's search on the 3,000 random pairs.
- **`histogram` is not worth a second algorithm.** Its results are those of `lines` in every case, at half the work in some.
- **A text written anew costs the most.** The bound on the work holds there: what is left when it is reached is replaced whole.

**Not covered:** the cases are made by a generator with an even mix of words, not taken from real notes. The bound of 4 characters was chosen by looking at these cases.

### The search limit for one save

Run `python3 -I -B -c 'import runpy; runpy.run_path("diffs.py")["check_save_break_limit"]()'` in this directory. In each of 4,999 gaps, ten CR followed by ten LF become ten LF followed by ten CR. The longest common subsequence has length ten, so each gap contributes 20. In the last gap, nine, ten or eleven LF precede the ten CR, giving distances of 19, 20 and 21. A separate insertion of 100,001 CR before an LF needs no search.

At sums of **99,999 and 100,000**, replay gave the exact saved UTF-8 bytes, including a BOM and the letters between runs. Only CR and LF changed. At **100,001** the model raised `TooManyChanges` without returning a partial edit. Five controls failed as expected when we rejected equality, allowed one extra change, counted only the last gap, counted the direct conversion or returned only the first edit.

This checks the diff. The model has no folder or durable store. [Phase 3's planned `folder_too_many_changes` row](../../work/3-rows.md#what-this-spec-adds) will check that only this document's projection pauses and that the saved file and export retain the bytes after restart.

## Against which version

A program loads a version, the host then publishes others, and the program saves over the last one. Its text lacks what the host brought. Nothing in the file says whether the writer deleted that or never saw it. [`3-intake.md`](../../work/3-intake.md#which-version-it-is-an-edit-of) derives the rule from what can be known, and `bases.py` carries it out.

1,500 histories for each kind of writer, over one to four versions of a text of six paragraphs, 40 % of them in Chinese. In three of ten, `MAIN` is one edit ahead of the file. The outcome is compared with the merge from the version that was truly loaded.

- **Undone:** something that the writer never saw is taken back.
- **Kept:** something that the writer saw and deleted is still there.

| The writer had loaded | Rule | Right | Asked | Undone, of these without a mark | Kept |
|---|---|---|---|---|---|
| an older version, of the app | always the last | 0.1 % | – | **99.9 %**, 0.1 % | – |
| | only "the nearest" | 98.9 % | 0.1 % | 0.2 %, 0.1 % | 0.3 % |
| | **the rule** | 94.3 % | 5.3 % | 0.3 %, 0.1 % | 0.1 % |
| an older version, which has left the list | always the last | 0.1 % | – | **99.9 %, 52.8 %** | – |
| | only "the nearest" | 0.3 % | 0.3 % | **99.3 %, 52.8 %** | – |
| | **the rule** | 0.2 % | 99.3 % | 0.5 %, 0.1 % | – |
| an older one, and another program has saved since | only "the nearest" | 98.9 % | 0.1 % | 0.2 %, 0.1 % | 0.3 % |
| | **the rule** | 0.1 % | 1.9 % | **98.0 %**, 0.1 % | – |
| | the rule without "the last save stands" | 94.3 % | 5.3 % | 0.3 %, 0.1 % | 0.1 % |
| the last version | **the rule** | 99.4 % | 0.5 % | – | – |
| the last, and cuts 30 % or more of what the app wrote last | only "the nearest" | 64.2 % | 12.7 % | – | 23.0 % |
| | **the rule** | 65.0 % | 34.5 % | – | 0.5 % |
| the last, and deletes all that the app wrote last | only "the nearest" | 6.1 % | 14.1 % | – | **79.8 %** |
| | **the rule** | 39.9 % | 26.1 % | – | 34.1 % |
| the last, and deletes all that it saved last itself | only "the nearest" | 6.1 % | 14.1 % | – | **79.8 %** |
| | **the rule** | 98.4 % | 1.5 % | – | 0.1 % |
| | the rule without "the last save stands" | 39.9 % | 26.1 % | – | 34.1 % |
| the last, saved since, and deletes a passage of the app from before | **the rule** | 79.9 % | 19.8 % | – | 0.3 % |

**One part left out at a time.** Each is there for one kind of writer:

| Left out | What gets worse | With it | Without |
|---|---|---|---|
| A text that is exactly an older one is a return to it | Right, where all that the app wrote last is deleted | 39.9 % | 6.1 % |
| What only later saves brought is an edit of the last version | Right, where a program deletes what it saved last itself | 98.4 % | 39.9 % |
| 24 bytes that came later rule out a version | Asked, where a passage of the app from before is deleted | 19.8 % | 28.9 % |
| An edit of an older version touches nothing that changed since, else the host asks | Kept, where 30 % or more is cut | 0.5 % | 5.8 % |
| Where the list was cut, the host asks | Undone, where the version has left the list | 0.5 % | 93.8 % |

- **No rule can be right for every writer at once.** Who loaded the old version and changes a word elsewhere saves the same bytes as who loaded the last one, deletes all of what came since, and changes that word. If the app wrote that, the rule keeps it. If a save from outside wrote it, the rule takes the new save as it stands. Both put a mark.
- **The third kind is the price of the second row.** Two programs on one file, one with an old buffer, look like one editor that rewrites its own save. The rule undoes the other program's save there, with a mark. The owner has accepted that (D125, Q2).
- **These shares are not frequencies.** The kinds of writer are not equally common, and the script says nothing about how common they are. The last four are made so as to hit the rule where it is weakest.

### Small cases

Each is a check in `bases.py`. `N` is the last version that the file held.

| The file held | `MAIN` | Saved | What comes out | What it shows |
|---|---|---|---|---|
| `abcdef`, then `Xabcdef` by the app | `Xabcdef1234` | `abcdef123` | asked | The text is not taken for an edit of `MAIN`, which was never in the file |
| The same, and `Xabcdef1234` is on the list although it was never in the file | the same | the same | `abcdef123`, with marks: `X` and `4` are gone | Why a publish that did not get to its swap must not put its version on the list. **The random histories do not show this:** the shares were the same with and without it, so that kind was left out |
| `ab`, then `ac` by the app | `ac` | `ad` | asked | Equally near to two versions |
| `ab`, then `ac` by a save | `ac` | `ad` | `ad`, with a mark | Only a save lies between, so both answers are the same |
| `a`, then `a`, 24 × `x`, `b` by the app | `ab` | `a`, 24 × `x` | `a`, with a mark | The save shows the piece, but the app has deleted the `x` meanwhile, and nothing of it is left |
| `ab`; a program has read `abXY`, and a loss of power took that out of the file and off the list | `abXY` | `abXYc` | asked | `XY` would stand twice. Where the text differs more, the question can be missed |
| `ab`, then `aXY` by the app | `aXY` | `abXY` | `abXY`, with a mark | A limit: a program that still has `ab` typed `XY` after `b`. The right text would be `aXYXY` or a question |

| `start`, `q`, `rest`, and then the same with a passage of 24 characters at its end, which the app deleted again | `q` is gone | the passage, with `q` in its middle | the passage, with a mark | Its halves stand side by side in the document, though not in the saved text |
| The same | an `X` in place of `q` | the same | the halves around the `X`, without a mark | "In a row" is meant in the document |
| `abcd`, then `Sabcd` by a save, then `SabPcd` by the app | the last version | `abcdW` | `SabPcdW`, with two marks `Kept` | `Kept` is also for what a save brought |
| One line of 32 characters | the same | another line, with a search of 50 steps at most | the new line | Used-up work against `N` does not make it asked |
| The same with another line of the app's before it, which came later | the last version | the first line as it is, and the second anew | the saved text | The older version is not compared, since nothing of the app's goes |
| One line of 32 characters, of which the app had added the first four | the last version | the same | asked | Used-up work for the older versions does |

**Every small history:** all histories of two edits, each by the app or by a save, with `MAIN` at the last version or one edit ahead of it, and then one edit by a program that had loaded any of the three versions. From `a` 10,500, from `aa` 51,324, and from `a` with an insertion of two characters, where one byte in a row already shows a piece, 27,168. In that last kind the control fails: if the marks go by the saved text alone, a piece is gone without one.

### The work

`python3 -I bases.py work` counts what [the two budgets](../../work/3-intake.md#the-work-of-one-save) of 10⁷ steps are asked for.

| Written anew in one save, against `N` | English: steps | Chinese: steps |
|---|---|---|
| 1,000 characters | 583,617 | 1,233,766 |
| 2,000 characters | 2,181,064 | 4,864,175 |
| 3,000 characters | 4,995,471 | used up |
| 4,000 characters | 8,516,622 | used up |
| 5,000 characters | used up | used up |

The list then has 256 versions, as typing in the app makes them: 20 to 60 characters for each publish, for some time in one place. The save changes the place where the app wrote last.

| Text | The save | Against `N`: steps | Older versions compared | Steps for these |
|---|---|---|---|---|
| 20,000, English | 12 characters go, a sentence comes elsewhere | 49 | 0 | 0 |
| | 300 characters are written anew | 60,080 | 6 | 222,005 |
| | 1,500 characters are written anew | 1,286,287 | 9 | used up: asked |
| 100,000, English | 12 characters go, a sentence comes elsewhere | 93 | 1 | 1,846 |
| | 300 characters are written anew | 56,010 | 9 | 378,157 |
| | 1,500 characters are written anew | 1,281,386 | 9 | used up: asked |
| 20,000, Chinese | 12 characters go, a sentence comes elsewhere | 28 | 0 | 0 |
| | 300 characters are written anew | 111,235 | 13 | 999,481 |
| | 1,500 characters are written anew | 2,786,066 | 4 | used up: asked |
| 100,000, Chinese | 12 characters go, a sentence comes elsewhere | 327 | 0 | 0 |
| | 300 characters are written anew | 113,614 | 16 | 1,210,257 |
| | 1,500 characters are written anew | 2,744,644 | 4 | used up: asked |

- **Few versions are compared,** since most differ from the saved text in length by more than the nearest one differs in all. In every history above, the rule gives the same with and without this shortcut (an assertion).
- **Would a larger bound help?** Lists of 40 versions of 6,000 characters, 12 of each. With 300 characters written anew the bound is never reached. With 800 it is in 7, and all 7 are asked without a bound too, for a conflict. With 1,500 this was not computed: without a bound it takes too long.
- **One made text for each row,** so these are sizes and no averages.

### Several writers in one publish

In the histories above each version came by one edit. So none of them shows what happens when the host enters the save of an old file and publishes it together with edits of the app. Then the program that made the save goes on with its buffer. `marks.py` has the two walks in which a passage went without a mark, all small histories of this kind, and random ones, under five ways to cut what came side by side:

- **whole:** not at all, as the rule was before D151.
- **writers:** at the borders between writers. The host does not store them, so this is only a measure.
- **insertions:** at every border between insertions.
- **the rule:** an insertion of 24 bytes or more alone, shorter neighbours together.
- **strict:** the rule, and a piece of several insertions is also taken back if 24 bytes in a row of it are gone.

**The two walks:** the passage is gone from the document in both. Whole, it has no mark; under the rule it has.

**Small histories.** One publish brings a save of two characters and one or two insertions of the app's, in both orders. Then a program that had made the save, or loaded the publish or the version before, makes one edit. Two bytes show a piece.

| | Number | Gone without a mark: whole, the rule | Asked: whole, the rule | Marks: whole, the rule |
|---|---|---|---|---|
| `ab`, the app inserts 1 | 33,384 | **946**, 0 | 10,094, 10,094 | 16,022, 18,340 |
| `ab`, the app inserts 2 | 42,624 | **1,496**, 0 | 12,044, 12,164 | 18,804, 23,708 |
| `a`, the app inserts 1 and 1 | 34,128 | **1,332**, 0 | 11,908, 11,908 | 10,428, 17,228 |

**Random histories,** 400 of each kind. "Silent" is a history in which text that the writer never saw goes without a mark, and then the most bytes in a row. The marks are for 100 saves that were entered.

| The writer | Cut | Asked | Silent | Marks |
|---|---|---|---|---|
| goes on with its own save; the app wrote passages | whole | 30.0 % | **44.5 %**, 597 | 269 |
| | the rule | 30.0 % | 0.2 %, 20 | 343 |
| | strict | 30.0 % | 0.2 %, 20 | 343 |
| the same; the app typed, one to six characters for each insertion | whole | 28.2 % | **40.8 %**, 314 | 269 |
| | the rule | 28.2 % | 0.2 %, 2 | 333 |
| | strict | 28.2 % | 0.2 %, 2 | 333 |
| the same, after two saves of 2 to 8 characters side by side | whole | 73.8 % | **10.5 %**, 234 | 266 |
| | writers | 83.8 % | – | 322 |
| | the rule | 74.5 % | **4.2 %**, 234 | 293 |
| | strict | 74.5 % | 1.0 %, 15 | 306 |
| loaded the publish, any edit | whole | 1.2 % | – | 9 |
| | the rule | 1.2 % | – | 10 |
| loaded the publish, cuts 30 % or more of what came | whole | 30.2 % | – | 120 |
| | the rule | 31.0 % | – | 158 |
| the same; the app typed | whole | 27.0 % | – | 128 |
| | the rule | 27.2 % | – | 156 |
| | strict | 27.2 % | – | 174 |
| corrects what was typed in the app over ten publishes | whole | 7.2 % | – | 38 |
| | insertions | 12.0 % | – | 146 |
| | the rule | 7.2 % | – | 38 |
| | strict | 7.2 % | – | 77 |

- **What it costs:** more marks where a publish brought several insertions and the writer deletes a good part of them. The same histories look at older versions a little more often, and more of them are asked: 31.0 % in place of 30.2 %, and 67.5 % in place of 68.2 % come out right. Where each version came by one edit there are none: the 88,992 small histories have 60,791 marks before and after, the 12,000 random ones of `bases.py` 10,687, and every share is the same.
- **The work:** hardly more. On a list of 256 publishes with typing and passages side by side there are 374 pieces in English and 389 in Chinese in place of 255, and the older versions take the same number of steps. In the random histories older versions are compared a little more often. The mean rises by 333 steps at most, from 5,960 to 6,293 of the 10⁷.
- **What is left:** the hole in the third kind. Short insertions of two writers count as one piece, and what stays of the program's own shows it. It takes 24 bytes in a row from short saves of old files that stand side by side. The one silent history of the first kind is the same: the app wrote 20 bytes into the middle of the save's text, and what was left of that on each side was shorter than 24.
- **The one silent history of the second kind is another thing.** The program's next save has a paragraph of its own where the app's passage of 65 bytes stood. The diff found 59 of its letters in that paragraph, more than 24 of them in a row in `N`, but with other text between them in the saved one. An insertion does not end a run, here and in the code of M3. If it did, this one would have a mark (tried in a copy of the script, on 400 histories of each of the 15 kinds that keep the whole list: 3 more marks in all, and no save more or less was asked). The spec says that it ends one, and [the script does not have it](#where-the-script-differs-from-the-spec).
- **What shows that a version is impossible** is looked for in the pieces after the cut. Looked for in the whole runs, 5 of 3,200 histories came out otherwise (the same copy): asked with the cut, and not without it.
- **A deletion that the writer never saw** came back in part without a mark in up to 5.5 % of the first three kinds, by at most 8 bytes in a row, with the old cut and the new one alike.
- **These histories are made to hit the case,** so the shares say nothing about how common it is.

**Another way, computed, not in the spec and not decided: the version of such a save on the document's list too.** Today it is on that of the old file only. In the first three kinds the app's text is then taken back in 69.5 %, 71.8 % and 25.5 %, and almost nothing comes out right. With the version on both lists 92.8 %, 94.5 % and 93.0 % come out right, since the program's own version is the nearest. The price: a writer who had loaded the publish and cuts 30 % or more of it is asked in 43.0 % in place of 31.0 %. It would change what the list is, "the versions that the file has held".

### Where the script differs from the spec

| [`3-intake.md`](../../work/3-intake.md#the-rule) | `bases.py` |
|---|---|
| Point 1: any text that the notebook has | The text of `MAIN` only. The rest is in the model of a publish, and so is that the list has only versions that the file held |
| Pieces are looked for only near the changes | In the whole text. That both give the same count is a check of its own, on 20,000 random pairs (`near`) |
| Of the versions that left the list the record keeps the oldest, so nobody knows who brought what came after it | It has them all, and asks only if the app's is taken back |
| A run of 24 bytes ends where the save inserts something | Only where it deletes. In [6,000 random histories](#several-writers-in-one-publish) that is 3 marks fewer |
| Candidates | "Asked" is the end |
| A mark has the range of its piece, and neighbours with one reason share one | `decide` returns the pieces, and `marks_of` joins them |

**Not covered:** the order of the host's steps. That is in [the model of a publish](../2026-12-24-projection-publish/README.md), which knows no characters. What joins the two: that model shows that each save is handed over once, or lies in a file; this one starts with a save and a list of versions, whatever they are.
