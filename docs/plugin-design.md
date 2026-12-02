# Designing a plugin's panel

How a Meshgrove plugin's panel should look and behave, so that every plugin feels like one
program. Bingrove, Texgrove and Boxgrove follow it. [Writing plugins](plugins.md) explains the
API; this page explains how to use it.

**For AI agents:** read this page before you design or change a plugin's panel, and follow it
unless the user asks for something else. When the user only says "build a plugin that does X",
this page is the brief for how the panel should look. The checklist at the end is what to check
before you call the panel done.

## Contents

- [The shape of a panel](#the-shape-of-a-panel)
- [Steps](#steps)
- [The bottom bar](#the-bottom-bar)
- [Tidy rows](#tidy-rows)
- [Pictures before words](#pictures-before-words)
- [Words](#words)
- [Behaviour](#behaviour)
- [A page of its own](#a-page-of-its-own)
- [Testing a panel](#testing-a-panel)
- [Checklist](#checklist)

## The shape of a panel

A panel that makes or changes a model has two sides, in a `split` (the user can drag the border):

```
┌──────────────────────────────┬──────────────────────────────┐
│ [tools]                [⚙ ▾] │ 1 What  ✔ Size  3 Details  4 │  ← steps as tabs
│                              │                              │
│        the model             │  what this step decides      │  ← scrolls
│        (mesh_view)           │                              │
│                              │                              │
│ caption: how the tool works  │──────────────────────────────│
├──────────────────────────────┤ Makes 3 files into Box/…     │  ← summary
│ [all] [part 1] [part 2] …    │ ← Back  Next: Details →  Make│  ← bottom bar
└──────────────────────────────┴──────────────────────────────┘
```

- **Left: the model.** A `mesh_view` with `fit_model: true`, so the camera starts close on the
  model and the build volume or the space it must fit stays as lines round it. Keep its `key`
  per model and bump `revision` when it changes, so the camera stays where the user put it.
- **Over the model:** the plugin's own tools in `tools` (top left, one per line), for example
  "Assembled / On its bed" as a `radio`. Meshgrove's own buttons then move to the top right.
  `caption` (bottom left) says how the tool in hand works, in one line.
- **Sizes on the model:** `dimensions` on the `mesh_view` show the sizes of what is made where
  it is, and let the user type a new one there: in the step that sets the size, and in the
  others behind a "📏 Sizes" switch among the tools. Show the outside (what the edges measure)
  and turn a typed size into the step's own fields; a second set for the space it fits is
  dashed. None on a part shown alone on its bed.
- **Under the model:** when the result has several parts, a strip of `mesh_picture` tiles, one
  per part plus "All". Each tile has the part's name as `caption` and one `detail` line
  ("160 g · bed 1"). A click shows that part alone; a second click on the chosen one, or "All",
  shows the whole again.
- **Right: the steps** (see below), with the bottom bar under them.
- A panel with no model (a list, a search) leaves out the left side but keeps the steps or one
  page and the bottom bar.

## Steps

Most panels are a few decisions in a fixed order. Show them as steps, in a `tabs` node:

- **Three to five steps**, each named with one noun for what the user decides there: *What,
  Size, Details, Print* (Boxgrove), *Space, Plate, Contents, Print* (Bingrove), *Model,
  Texture, Where, Make* (Texgrove).
- **The tab label is the step's number and name** ("2 Size"). A step the user has been through
  shows a tick instead ("✔ Size"), also after going back, as long as it still has what it needs.
- **The first step picks what to make**, as pictures (see below), with the project's name.
- **The last step is about the output:** the printer, how parts are split for its bed, where the
  files go.
- **Every setting sits in the step where it takes effect.** The printer goes to where the bed
  size matters; a magnet size goes to where the magnet is. No "Advanced" checkbox and no tab of
  leftovers: a setting few people need goes under a "▸ More" button in its own step.
- **Steps never lock.** The user may click any tab at any time; a step that misses something
  says so in its own place (a `notice` or a `small` line under the field), not by greying out
  the others.

## The bottom bar

Every step ends the same way, kept in sight while the step above it scrolls (put the step's
content in a `scroll` without `max_height`, then a `separator`, the summary and the bar):

- **The summary:** one or two `small` lines on what the main button will do, for example
  "Makes 4 files into Boxgrove/Screws: 2 parts on 1 bed, 160 g". Warnings that stop it go here
  too.
- **The bar:** a `row` of `← Back` (not in the first step), `Next: <step> →` (not in the last
  one), a `spacer`, and the panel's one **primary** button on the right ("Make the files",
  "Apply"). It is there in every step, so the user who knows what they want never has to walk
  through all the steps.
- **One primary button per panel.** Other buttons are plain.

## Tidy rows

Meshgrove lines forms up (see [Widgets](plugins.md#widgets-and-when-they-send-events)): one label
column, fields that end at one x. Help it:

- **Use `form` rows** for settings: a short label on the left, the field on the right. Split a
  long page into several forms with a `label` (style `strong`) between them; they still line up.
- **Two to four options are a `radio`** (a row of buttons), never a `select`. A `select` is for
  long lists (printers, magnets, sets).
- **A size is one row:** `259.0 × 302.8 × 100.0` as a `row` of `number_input`s and `×` labels
  under one label ("Size"). Pairs too: `1 across × 2 deep`, `Ø 4.2 × 1.4 deep`.
- **Checkboxes only for real on/off extras**, one per line under one label.
- **What does not apply is hidden, not greyed out.** The lid's text shows only when there is a
  lid.
- **Short labels.** The explanation goes into a row of its own under the field: an empty label
  and a `small` label.
- **Numbers carry their unit:** `unit: "mm"` on `number_input` (Meshgrove shows inches when the
  user wants them), `°` for angles, `%` for shares.

## Pictures before words

Where the user picks from things they can see, show the things:

- **Kinds to choose from** ("Box, Shelf drawer, Drawer cabinet …") are `image` tiles with an
  `id`, a `caption` and `selected` on the chosen one, all of one width, in one row. Small PNGs
  (160 × 120, a few KB) built into the plugin are enough; one `small` line under the row says
  what the chosen one is for.
- **Parts and results** are `mesh_picture` tiles: Meshgrove renders them as its library does.
- **Variants** of a kind (card box: sleeves, deck boxes …) are a `radio` when there are few, a
  row of tiles when they look different.

## Words

- **Both languages.** Every text in German and in English, chosen by the host's language. Test
  that no text is left in the other language.
- **The user's words, not the code's.** "Shelf drawer", not "DrawerSpec"; "Make the files",
  not "Generate bundle".
- **Numbers in the user's style:** the decimal sign of the language (`1,9` / `1.9`), quotes of
  the language („…" / "…").
- **Say what will happen**, before it happens: where the files go and how many, in the summary.
- **Say what was assumed.** When the plugin guessed something (a sleeve thickness, a wall), one
  `small` line says so where the user can change it.
- **Signs** only from the list that shows on every system (see
  [Widgets](plugins.md#widgets-and-when-they-send-events)): ✔ ⚠ ← → ▸ ▾ • × are safe.

## Behaviour

- **Keep every number in its field's range.** Meshgrove shows `min`/`max`, but a typed or saved
  value can still be outside it: clamp it in `event()` too.
- **Never lose the user's work.** `snapshot()` keeps the whole state; a state saved by an older
  version of the plugin must still open (`#[serde(default)]` on new fields), at step 1 if
  nothing better fits.
- **Long work goes into a job** with a `progress` node, so the panel answers at once. Bump the
  3D view's `revision` only when the job is done.
- **The library changes only through a bundle**, which the user can undo, and only when they
  click the primary button. Previews and test runs write nothing.
- **A click on what is chosen again unchooses it** (a part in the strip, a row in a table), as
  Meshgrove's own lists do.

## A page of its own

A side task that is not one of the steps (calibrating a printer's fits, managing presets)
takes the whole right side as a page of its own, opened by a button in the step it belongs to:

- a heading with the page's name and, on the same line after a `spacer`, `← Back to <project>`;
- numbered parts in the order they are done ("1 · Print the test pieces", "2 · Which one
  fitted?");
- choices the user makes from what they printed are one click each (a `radio` per test, the
  value the test pieces were made around marked with •, explained in a `small` line), not dropdowns. Keep such labels
  short (the unit in the heading, not on every button), so the buttons get equal widths.

## Testing a panel

Panels are plain Rust and can be tested natively, without Meshgrove:

- **Every kind through every step and back**, with Next and Back, and the primary button in
  every step.
- **A random walk:** a few hundred clicks and changes on whatever the view offers (odd numbers,
  empty and long names too), asserting that the panel stays whole and that the walk reached
  every kind, every step and every page.
- **Both languages:** every text exists in both.
- **An old state opens.**
- Then look at it in Meshgrove, narrow and wide, in both languages and in a light and a dark
  theme. Don't click the primary button in a copy of Meshgrove that shares a real library.

## Checklist

Before a panel is done:

- [ ] The model on the left with `fit_model`, the steps on the right, parts as pictures under
      the model when there are several.
- [ ] Three to five steps with numbers and ticks; every setting in the step where it takes
      effect; no "Advanced".
- [ ] Every step ends with the summary and the bar: Back, Next, the one primary button on the
      right.
- [ ] Two to four options as a `radio`; sizes in one row; hidden, not greyed out; short labels
      with a `small` line under them.
- [ ] Kinds as picture tiles of one size.
- [ ] Every text in German and English; the decimal sign and quotes of the language.
- [ ] Numbers clamped to their range; old states open; long work in a job.
- [ ] Tests: every kind through every step, a random walk, both languages.
