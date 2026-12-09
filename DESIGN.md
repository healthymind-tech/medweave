# MedWeave console design system

The rulebook for every page of the HFS console (`crates/ui`) and the
terminology console (`crates/hts-ui`). Target feel: a modern, information-dense
admin console in the family of Linear, Vercel, the Stripe dashboard and GitHub
settings — quiet surfaces, one accent, tight but legible density, no
decoration that does not carry information.

**Living reference:** `/ui/_design` (signed-in console, hidden from the nav)
renders every component below in every state, in light and dark, with strings
from all four locales. When this file and the gallery disagree, fix one of
them in the same change.

| Piece | Where |
|---|---|
| Component macros | `crates/ui-chrome/templates/ds/macros.html` (symlinked as `templates/ds` into both consoles) |
| Their view models | `helios_ui_chrome::ds` (`Tab`, `Crumb`, `Opt`, `Col`, `Sort`, `Row`, `Step`) |
| Component CSS | `crates/ui/assets/ds.css` — `@layer ds`, tokens only (see *Cascade layers* below) |
| Shell + base CSS | `crates/ui/assets/app.css` — tokens, element base, sidebar / topbar / pane / footer; no component or page rules |
| Colour, type, spacing tokens | `crates/ui/assets/app.css` `@layer tokens` (light `:root`, dark `[data-theme="dark"]`), typed mirror + contrast proofs in `crates/ui-chrome/src/tokens.rs` |
| Density / layout tokens | `ds.css` token block, mirrored as `tokens::DENSITY` |
| Gallery | `crates/ui/src/design_gallery.rs`, `crates/ui/templates/pages/design-gallery.html` |
| Enforcement | `scripts/ui-lint/` (lint + ratchets), `.github/workflows/hm-ui.yml` |

**Cascade layers (transitional).** The component rules moved out of
`app.css` in Phase C (C7) keep the precedence they had there, so nothing
repaints. That precedence is expressed with sublayers of `ds` and two
neighbours: `ds.legacy` (lowest: rules that sat in `app.css`'s own lower
layers), `ds.f2-base` / `ds.f2` / `ds.f4` / `ds.workbench` / `ds.g1` /
`ds.legacy` blocks inside `ds` (rules that used to lose or win against ds
primitives), `ds-top` (after `ds`: rules that were unlayered in `app.css`
and so beat every ds rule) and `ds-touch` (coarse pointers). They are a
migration state, not a design. C7 round 4 removed only what a computed-style
comparison of every route proves invisible (dead rules, duplicate selectors,
declarations always overridden, unused tokens); folding a sublayer into
plain `ds` changes which rule wins somewhere in each case, so the sublayers
stay until their blocks are rebuilt. New CSS goes into the plain
`@layer ds` component sections only, and the total CSS line count can only
go down (`css-total-lines` ratchet, § 8).

**Tracked follow-up: feature internals still to rebuild on primitives.**
These `ds.css` blocks style feature pages with their own vocabulary instead
of composing ds components; each is rebuilt on the primitives (and its
sublayer deleted) as its pages are next reworked. Sizes after C7 round 4:

| Block | Pages | Lines | Declarations |
|---|---|---|---|
| F1 workbench (`ds.workbench`) | resources, resource editor, history / diff, search builder, filter rail, typeahead | 3,213 | 1,716 |
| F3 | IdP console (access, scope builder, verify, clients), terminology explorer / workbench, capability cards (IG packages rebuilt on primitives: list template, facet rail, `dialog`, `wizard_steps`, `radio_cards`, `meter`) | ~2,800 | ~2,330 |
| F2 (`ds.f2-base`, `ds.f2`) | workspace split / rail, SQL on FHIR workbenches, CQL library / plan, charts | 2,265 | 1,055 |
| G2 legacy (`ds.legacy`) + `ds-top` | shared-primitive restatements from the old `app.css` layers | ~1,950 | — |
| F4 (`ds.f4`) | console and auth pages, data-tool residue (restates `ds-field`, `ds-check`, `ds-radio-card`) | 1,264 | 734 |
| G1 (`ds.g1`) | batch, validate, validation scan, provisioning, endpoint delete, job cards | 1,214 | 734 |
| H1 legacy | last moved app.css families | 399 | 205 |

## 1. Principles

1. **Compose, don't style.** A page is a sequence of `ds::` macro calls. If a
   page needs something the macros cannot express, add or extend a macro (and
   its states in the gallery) — never page CSS.
2. **Density with air.** 40 px table rows, 16 px card padding, 24 px between
   sections. Fit a full working set on a 1440 × 900 screen without scrolling
   the frame; never cram (text and controls stay ≥ 12 px from a card edge).
3. **One accent, semantic colour only.** Blue (`--accent*`) marks the primary
   action, links and selection. Green/amber/red appear only to mean ok / warn /
   danger, and always with an icon or text — never colour alone.
4. **Hierarchy by type and space, not boxes.** No card inside a card; use a
   divider or a `--surface-2` inset. One `<h1>` per page.
5. **Every state designed.** Empty, loading, error, disabled, long text,
   German, CJK, phone. The gallery shows each; a new component lands with all.
6. **Works without JS, accessible by default.** Tabs, filters and pagination
   are links/GET forms; WCAG 2.2 AA in both themes (axe gate).

## 2. Tokens

Use tokens by name; never copy their values. Source of truth in the table above.

- **Surfaces:** `--bg-content` (page), `--bg-frame` / `--bg` (sidebar, topbar),
  `--surface` (cards, inputs), `--surface-2` (insets, hover, header strips),
  `--popover` (menus, dialogs).
- **Borders:** `--border` / `--surface-border` (hairlines), `--border-strong`
  (inputs), `--divider`.
- **Text:** `--text` / `--text-strong` (primary), `--text-2` / `--muted`
  (secondary), `--text-3` (captions, table headers, meta).
- **Accent:** `--accent` (rules, focus ink), `--accent-strong` + `--on-accent-strong`
  (primary button), `--accent-soft` + `--accent-text` (selected item, info tint).
- **Status pairs:** `--ok-soft`/`--ok-text`, `--warn-soft`/`--warn-text`,
  `--danger-soft`/`--danger-text`, `--muted-soft`/`--muted-text`; strokes
  `--ok`, `--warn`, `--danger`.
- **Focus:** `--color-focus-ring` (2 px outline, 2 px offset).
- **Type:** `--fs-xs` 12 · `--fs-sm` 13 · `--fs-md` 14 · `--fs-lg` 16 ·
  `--fs-xl` 22 · `--fs-2xl` 28; `--font-mono`. Weights 400 / 500 / 600 only.
- **Spacing:** `--s1`…`--s7` = 4 · 8 · 12 · 16 · 24 · 32 · 48 (`--space-*` is the
  same scale, legacy name). 10, 14, 18, 20 px are drift.
- **Radius:** `--r-sm` 6 (inputs, tags), `--r-md` 10 (cards), `--r-full`.
- **Motion:** `--dur-1..4`, `--ease-*`; respect `prefers-reduced-motion`.
- **Dark mode:** the same names, re-declared under `[data-theme="dark"]`.
  Components never branch on theme; if a pair fails contrast in one theme,
  fix the token (and `tokens.rs` proves it).

## 3. Density

| Target | Value | Token |
|---|---|---|
| Table row | 40 px (dense 36 px) | `--ds-row-h`, `--ds-row-h-dense` |
| Table header row | 36 px, 12 px / 600, `--text-3` | `--ds-head-row-h` |
| Card padding | 16 px; 20 px for settings sections | `--ds-card-pad`, `--ds-card-pad-roomy` |
| Card head | ≥ 48 px, 12 × 16 px padding, 16 px / 600 title | |
| Badge | 20 px, 12 px / 600, pill shape | `--ds-badge-h` |
| KPI tile | ≤ 96 px tall | |
| Gap between sections / cards | 24 px (16 px inside a section) | `--ds-section-gap`, `--ds-section-gap-dense` |
| Page head | ≥ 56 px, ≤ 96 px at 1440; 22 px title, one-line lede (72 ch), 16 px below | `--ds-page-head-min-h`, `--ds-measure` |
| Form control | 36 px high, outlined, label above, hint below | `--ds-control-h` |
| Chip / segmented item | 30 px (segmented track 32 px) | `--ds-control-h-compact` |
| Button | 32 px, 13 px / 500 text, 6 px radius (`--r-sm`), 12 px side padding; icon-only 32 × 32. One size — the design-system guard enforces exactly these values | — |

**Geometry: no fixed heights on text containers; a composite is the sum of
its parts.** Heights live only on leaf controls (buttons, inputs, segments,
badges, the bare progress bar), from the tokens above. Anything that holds
text or other controls — a segmented track, a toolbar, a meter (label line
+ bar), a button group, a KPI tile — has no `height` of its own: it is its
children plus its padding (`--ds-segment-h` = `--ds-control-h-compact` +
2 × `--ds-border` − 2 × `--ds-track-pad`, so the track is 32 px and its items
sit centred). Never `overflow: hidden` on a box whose text could exceed it,
except a deliberate one-line ellipsis (`white-space: nowrap` +
`text-overflow: ellipsis`, with the full value reachable). The geometry
guard (`e2e/tests/geometry-guard.spec.ts`) checks clipping, centring and
containment on every route at 1440 and 390.

## 4. Layout

The shell (sidebar 248 px, topbar 52 px) is fixed; pages own only the content
column (24 / 32 px gutters from `.content`).

| Width | Content | Grids |
|---|---|---|
| ≥ 1600 (large monitors) | Every console page (List, Detail, Dashboard, workspaces, Settings, Wizard) uses every pixel between the gutters, with no cap (§ 4c); forms keep three field columns with capped field widths; a Message is one centred card. | dashboard four up from 1800 px of content · `grid(3/4)` and the facts grid add columns · rails keep their width |
| 1440 | ~1128 px between gutters. Every page type uses the full width (x 280 → 1408, § 6); inside a settings section the fields sit in a responsive grid (3 columns for short fields at 1440, 2 at 1024, 1 on phones); prose at 72 ch. | KPI row 4 · card grid 3–4 · `ds::split` main + 320 px aside |
| 834 (tablet) | Drawer nav, full-width content. | KPI 2 · grids 2 · split stacks (below 1100) · settings sections: header row over the fields at every width |
| 390 (phone) | 16 px gutters, no horizontal page scroll. Tables scroll inside their wrapper or become stacked cards (`stack=true`). | everything 1 column |

Breakpoints are exactly **480 / 640 / 900 / 1100** (plus the shell's 1024 rail switch,
the 1250 rail cap, the wide-desktop 1400 density step and the dashboard's 1800 px content step, § 4c); § 4a says what each one does. Any
other `max-width` in a stylesheet is drift.

Layout macros: `ds::sections()` (the page body, once), `ds::stack(gap)`,
`ds::cluster(gap, justify)`, `ds::grid(cols, gap)`, `ds::split(aside)`.
Askama cannot call a macro inside its own slot, so stack-in-stack is not
possible — use `sections` at page level and `stack` inside sections.

## 4a. Mobile & touch

Derived from the 2026-12 mobile audit (RWD-01…24, 156 pages × 6 devices).
The gallery shows each rule at `/ui/_design#mobile`; the Playwright guard
`tests/mobile-guard.spec.ts` holds every console route to the measurable ones
at 360 × 780 with touch emulation.

**Breakpoints.**

| Width | What changes |
|---|---|
| ≤ 480 | Dialogs become full-screen sheets; KPI tiles and `ds-metrics` keep 2 columns with tighter padding; `dl` terms stack over values. |
| ≤ 640 (phone) | One column, 16 px gutters, `stack=true` tables become cards, `steps` show numbers + the current label, breadcrumbs collapse to the parent crumb, the type rail becomes one scrolling row. |
| ≤ 900 | The shell switches to the drawer (sidebar off-canvas, topbar menu button); settings sections keep their header row (title above fields); wide technical tables keep a 600 px minimum inside their scroller. |
| 901–1024 (tablet landscape) | The shell shows the collapsed icon rail instead of the 248 px sidebar, and the topbar search field stays inline. |
| ≤ 1100 | `split` stacks; 4- and 3-column grids and the KPI row drop to 2 columns. |
| > 1100 | Desktop. |

**Touch layer** (`@media (pointer: coarse)`, the one block at the end of
`ds.css`; desktop density is unchanged):

- every interactive control is ≥ 40 px tall (buttons, segments, route tabs,
  chips, menu links, breadcrumbs, back link, pagination, table row links,
  footer links) and ≥ 8 px from its neighbour;
- icon-only buttons (copy, ×, ⋮, avatar, theme toggle) get a 40 × 40 hit area;
- checkboxes and radios sit in a ≥ 40 px label row;
- inputs, selects and textareas use 16 px text (iOS zooms into anything
  smaller and never zooms back); the 36 px control height is kept;
- nothing relies on hover or a `title` tooltip: truncated values wrap in
  stacked rows, and anything else that shortens a value has a visible way to
  read it in full.

**Navigation.** `route_tabs` are one row that scrolls sideways; the current
tab is scrolled into view on load and the edge fade shows only while there
is more to scroll (`ds.js`, `data-ds-overflow`). A detail page uses a back
link **or** breadcrumbs, never both; on phones breadcrumbs collapse to the
parent crumb.

**Page head.** Title; actions wrap below it; lede. Every `page_meta` item may
shrink (`min-width: 0`) and long values (URLs, ids, canonicals) break
anywhere — the page never scrolls sideways because of a fact row.

**Tables.** `table(stack=true)` for any list with ≥ 4 columns. Stacked: 35 %
label / 65 % value, badges and actions start in the value column, empty
cells are hidden, values wrap (no ellipsis — `td_trunc`/`td_link` show the
whole value). A technical table that keeps scrolling shows an edge shadow,
gives its identifying column ≥ ~40 % and never pushes its actions off-screen
(scrollers are `position: relative`).

**Segmented.** Never breaks inside a word (CJK keeps whole words too); a track
that overflows fades at the edge and scrolls the selected segment into view;
with more than 4 options on a phone prefer a `field_select`.

**Forms.** Label above, full width; no free-text field narrower than about
half the row; placeholder-only fields only for a single search box.

**Dialogs** (`ds::dialog`, the Resources editor, `HfsConfirm`): below 480 px a full-screen sheet, otherwise at most
`100dvh − 32px` tall; the head (title + ×) and the action row stay fixed and
only the body scrolls; scrim, Esc closes, focus moves into the dialog and is
trapped there, and returns to the trigger. Popovers are capped to the
viewport and scroll inside. Reference: the IdP user "Add resources" dialog.

**Charts and graphs.** Fit the width, or scroll inside a card with a visible
cue (edge fade + "scroll" hint); prefer a vertical layout on phones.

**Text.** Nothing under 12 px; `hyphens: auto` in narrow label columns (terms,
metric labels, checkbox labels — the `lang` attribute is set per locale);
`word-break: keep-all` for CJK in pills, segments and buttons;
`overflow-wrap: anywhere` for URLs and ids. The sticky topbar is accounted for
by `scroll-padding-top`, so focused fields and `#anchors` never land under it.

## 4b. No sparse columns, no empty regions

Space on a console page is for content. At 1440 (and 1024) px:

- **A column earns its width.** A column or side panel that shares its row
  with another fills at least ~40 % of the row height with content.
  Otherwise it moves into the page head bar (a compact control: a switcher,
  a badge with a popover), a dropdown, or a collapsible panel — the resource
  editor's version history is a head-bar version switcher, not a column.
- **No empty region larger than ~240 × 240 px** inside main, from the page
  head to the last content (the footer excluded). Deliberate empty states
  (`ds::empty_state`) are content.
- **Long rails scroll on their own.** A rail that lists more than fits (the
  resource-type rail) is sticky with its own scroll, so the page is as tall
  as its content column, not as tall as the rail.
- **Settings sections are a header row over full-width fields** (§ 6): the
  section title and description on top, a section-level control on the
  right, the fields in the responsive grid below — never a fixed label
  column beside a tall field area.
- **No orphan rows.** In a form grid of two or more columns a row of fields
  fills at least half its width: the settings grid has six tracks, a short
  field spans two (three to a row), a textarea spans four (two thirds: its
  edge lands on a third, and a short field beside it fills the row; a half
  row ended mid-column next to rows of thirds), and narrower sections go to
  two columns (short fields and textareas each half) and then one.

Content is measured, not boxes: a stretched card or panel background is not
content. Guarded by `tests/whitespace-guard.spec.ts` (manager leg, every
route of the inventory, 1440 and 1024, and 1920 / 2560 for large monitors,
§ 4c — there the empty-region bound is the same share of the wider content
column: 240 px of the 1128 px column at 1440); exceptions live in its
`ALLOW` list with a reason.

## 4c. Large monitors: every console page is fluid, forms add columns

The content width is a rule of the page type, never of a page.

| Page type | Width at ≥ 1600 px | Why |
|---|---|---|
| List, Detail, Dashboard (and the workspaces built on List / Detail: Resources, SQL on FHIR, CQL, terminology, validation scan) | **Fluid**: the whole column between the shell's gutters (sidebar 248 px, 24 / 32 px gutters), no cap | These are tools for scanning data. A cap brings back the defect this rule fixes (a results table scrolling sideways next to 500 px of blank margin on a 2560 / 3440 monitor). Prose inside them is still held to `--ds-measure` (72 ch), tables stretch their columns, and grids add columns instead of stretching cards, so a very wide window never yields one absurdly wide card or line. |
| Settings, Wizard | **Fluid**, the same column as a List page. The form fills it with the settings grid (below), not with stretched inputs | A left-aligned 1344 px column on a 2560 monitor reads as a broken page, and the width jumped when a route tab moved between endpoint home and its settings. |
| Message | Main is fluid; the head and the one card are a **centred column** of `--ds-dialog-md` (720 px) | One short statement and a way on: a card, not a page of columns. |
| Auth (sign-in, consent) | Centred card, unchanged | A single card is not a page column. |

The head, route tabs and body of a page share its width: a fluid page has a
fluid head (actions at the table's right edge), a message's head sits over
its card.

**Forms on a wide page.** Settings sections and wizard steps use one grid
(`.ds-settings__body`; a wizard step's `ds::card_body` joins it): six
tracks, a short field (one input or select) spans two — three to a row from
992 px of section width, two below, one on phones — a textarea spans
four (two thirds; half in two columns), everything that needs width (radio cards, groups, tables, notices,
verify panels, action rows) the whole row, and a `ds::grid` of fields
flows into the same tracks instead of forming a 2-up island. A field fills
its grid cell (the grid, not a per-field cap, sets its width), so the
column edges line up on every width; capping inputs inside wider cells left
a ragged gap after each field on large monitors (owner feedback 2026-12-09).
Prose (page ledes, settings section descriptions) stays at `--ds-measure`
(72 ch). The wizard's step bar and
its footer (Cancel · Back · Continue / Create at the right edge) span the
card, so the actions sit where the eye ends the row.

**The page type travels with the page.** `ds-pg--<type>` and
`data-page-type` sit on `<main>`, and the history snapshot htmx keeps for
Back / Forward is `<main>` itself (its host `#main-host` carries
`hx-history-elt`), so a restored page brings its own type, width, active
entry and nav key; shell.js writes the body classes onto `<main>` when the
snapshot is taken and puts them back on restore, and a back/forward-cache
restore (`pageshow` with `persisted`) clears any half-finished navigation.
Nothing that describes a page may live outside `<main>` unless shell.js
carries it the same way. Guarded by `tests/nav-state-guard.spec.ts`.

**Workspaces give the width to the data.** The rail (`--ds-pg-rail-w`,
260 px) and asides (`--ds-aside-w`, 320 px) keep their widths; the work
column (`.ds-pg-list__card`, `.ds-pg-col`) takes the rest.

**Tables use the width.** Columns stretch to the table's width
(`width: 100%`, automatic layout). A cell that may hold a long value
(JSON-ish identifiers, addresses, URLs) is a *shrinkable* one-line cell:
it asks for its whole text (up to `--ds-cell-max`, 480 px) when there is
room and gives way down to `--ds-cell-min` (12 ch) before the table
scrolls, ending in an ellipsis with the full value on hover / in the
cell's title. A table scrolls sideways only when even the shrunk columns
do not fit (phones, tablets, a narrow window) — never at ≥ 1920 px for a
default view; the wide-screen guard lists the justified exceptions.

**Grids add columns, never stretch one card across the screen.** The
dashboard grid (`.ds-pg-grid`) is two up up to 1800 px of content (every
laptop and 1920 monitors) and four up from there (2560 and wider) when it
holds four cards or more — never a three-track row that leaves an orphan
card or a half-empty row beside a short pair. `ds::grid(3|4)` and the detail
summary's fact grid keep exactly their column count up to 1440 and add
columns once a track would grow past `--ds-grid-track-max` (`auto-fill`, so
a short row stays left-aligned at its natural size). `ds::grid(2)` is a
pair (halves at every width). The KPI row stays one balanced row of up to
four tiles.

**Dialogs are sized by content, not by page** — `ds::dialog(…, size)`:

| Size | Width | For |
|---|---|---|
| `sm` (default) | 480 px | a confirmation, a short form (add tenant, delete with typed id) |
| `md` | 720 px | a form with several groups (start a validation scan) |
| `lg` | `min(76vw, 1280px)` | a dialog holding a table or a list (install package search, marketplace detail, remove with dependents) |
| `xl` | `min(90vw, 1760px)` | a multi-step task with trees, tables and logs (the install wizard), the Resources editor |

Every size is also capped at `100vw − 32px`; below 480 px every dialog is
the full-screen sheet (§ 4a). The head and the action row stay fixed and
only the body scrolls, so a long plan or log never scrolls the page behind;
tables and `pre` blocks inside take the dialog's full width.

Guarded by `tests/wide-guard.spec.ts` (manager leg, must pass): at 1920
and 2560 (3440 for the Resources workspace and the overview) every List /
Detail / Dashboard / Settings / Wizard route's head and body fill main's
content box, which fills the viewport minus the sidebar; every Message
route's head is the centred 720 px column; no `.ds-table-wrap`
scrolls sideways unless its `ALLOW` entry says why (the Resources results
table never may); and an `lg` / `xl` dialog is wider than `md` at 1920.

## 5. Component catalogue

`{% import "ds/macros.html" as ds %}` — parameters are documented above each
macro in the file. All take already-localized strings.

| Need | Macro |
|---|---|
| Page title, lede, primary action, back link | `page_head(title, lede, back_href, back_label, eyebrow, id, title_id)` + slot: actions; `page_meta()` right after it for a one-line facts row (status, URL, version) |
| Where am I (deep pages) | `breadcrumbs(items: [Crumb], label)` |
| The page head's context line (page templates) | `crumbs(label)` + slot: `crumb(text, href)` — parents only, never the current page |
| Sibling pages of a section | `route_tabs(items: [Tab], label)` (also rendered by the shell) |
| Switch the view of a card, or 2–5 filters of one list | `segmented(items: [Tab], label)` — links, `?tab=`; segments size to their label over a shared minimum width and never break inside a word; when they do not fit (phone, German) the track scrolls inside itself. With route_tabs, the only two switch components |
| A surface | `card(title, sub, id, dense, flush)`; with actions: `card()` + `card_head(title, sub, id, level)` + `card_body(dense)` + `card_foot()` |
| Filter bar | `toolbar(label)` + `search`, `filter_select(name, label, [Opt])`, `chip(label, href, active, count)`, `toolbar_spacer` |
| Tabular data | `table(cols: [Col], label, dense, stack, empty, empty_text)` + rows using `td_link`, `td_trunc` (one line), `td_clamp` (2 lines), `td_num`, `td_actions`; `pagination(...)` in `card_foot`; lists over 25 rows page |
| Status, kind, version, count | `badge(tone, text, icon_name)` — the one badge; ok / warn / danger always carry their icon |
| Headline numbers | `kpi_row()` + `kpi(label, value, sub, href, tone)` |
| Key → value details | `summary(rows: [Row], dense)`; rich values: `dl()` + `dl_row(term, mono)` |
| Nothing here yet | `empty_state(title, text, icon_name, compact)` + slot: the one action |
| Inline message | `alert(tone, title, text)` + slot (danger is `role="alert"`) |
| An explained failure: what happened, why, what to do | `explain(tone, title, cause, what_label, action, raw_label, raw)` + slot: the actions (retry, install without examples) — warn for skipped items, danger for failures; the raw messages sit in a disclosure. Pages that render results in a script use `assets/explain.js` (`HfsExplain.render` / `intoStatus`, strings from `partials/explain-messages.html`, `locales/*/explain.ftl`), which groups coded problems by cause and builds the same markup |
| Actions | `button(label, variant, kind, icon_name, icon_only, disabled, …)`, `link_button(label, href, variant, icon_name, icon_only, external)`; variants primary / secondary / ghost / danger |
| The one submit of a standalone sign-in card | add `ds-btn--block` to the `.btn` (full width, centred label; same 32 px scale) |
| Form fields | `field_input` (`short=true` → 16 ch for numbers, ports, minutes), `field_select`, `field_textarea`, `field_checkbox` (label, hint, error, required, disabled wired to ARIA); one outlined 36 px input style |
| Select (one value from a list) | `field_select` (form), `filter_select` (toolbar), or `select(name, label, id, look, required, disabled, search, form, describedby)` with the `<option>`s / `<optgroup>`s as its body; page scripts `HfsSelect.create({name, id, options, value, label, className, search})`. Never a native dropdown: `ds-select.js` (base layout) shows every SELECT as a button (value + chevron, the size of the field / filter it replaces) opening a listbox popover — keyboard (↑ ↓ Home End PageUp PageDown, type-ahead, Enter / Space choose, Escape, Tab), ARIA select-only combobox, a filter box past 10 options (or `search=true`), option groups, disabled options skipped, a top-layer popover (never clipped by a dialog or table) and a bottom sheet below 640 px. The native SELECT stays the form value: `change` / `input` fire on it, `select.value = …` updates the button, form reset restores it, and without JavaScript it is what people use. Tests drive it with `crates/ui/e2e/pages/ds-select.ts` (`dsSelect(native, value)`) |
| Facets beside a list | `ds-facet-split` inside the list card: a `ds-facets` rail (groups with a folding head, `ds-filter-rail__item` rows with right-aligned counts, the chosen one `aria-current`, "Clear filters" when any applies) left of the table, divided from it; below 960 px a `ds-facets-toggle` "Filters (n)" button in the toolbar opens the same facets as a dialog sheet. Applied facets live in the address |
| 2–4 explained choices | `radio_cards(name, legend, [Opt], hint)` |
| Settings topic | `settings_section(id, title, desc)` + slot: fields, then the save button; a section-level control (the inherit switch) carries `ds-settings__control` and sits on the right of the header row |
| Wizard progress | `steps(items: [Step], label)` |
| Wizard progress with links back to finished steps | `steps_links(items, label, summary)` — items with `label`, `state`, `href`; done steps link; below 640 px the labels give way to the `summary` line ("Step 4 of 7 · Apps") |
| Standalone actions (danger zone, rotate keys, sign everyone out) | `action_row(title, desc, id)` + slot: the control (form + button, optional type-to-confirm `field_input`); rows stack with dividers, the control centred against the text |
| Icons | `icon(name)` — `helios_ui_chrome::ds::ICONS` |
| Live filter (htmx) | `toolbar(…, id, hx_get, hx_target)` — every input / change (debounced) GETs `hx_get`, picks `hx_target` out of the response and swaps it; `action` stays the no-JS fallback. `search(…, id)` and `filter_select(…, id)` take an id |
| Less-used filters | `more_filters(label, count)` inside a `toolbar` — a "Filters" button; open (or when `count` is set) its fields join the toolbar on their own row |
| Version + date, size + note | `td_meta(text, sub, label)` — one line that never wraps; `td_trunc(…, title)` shows a shortened value with the full one in its tooltip |
| Progress | `progress(value, label, tone)` — a native `<progress>` 0–100 (jobs, scans, uploads); tones "" / accent / ok / warn / danger / muted |
| View switch that swaps in place | `tabs_segmented(items, label, hx_target)` — `segmented` whose links are htmx-boosted into `hx_target`; plain links without JS |
| Repeatable checkboxes | `field_checkbox(…, value)` — one name, several values |
| Tabs whose panes live client-side (Batch upload / paste, a dialog's views) | `segmented_tabs(label, id)` + `segmented_tab(label, id, controls, selected, data_name, data_value)` — the segmented look on a real ARIA tablist; the page script switches panels. Prefer `segmented` (links) whenever the view can be a URL |
| A table a script fills | `table_live(cols, label, body_id, dense, stack)` — the `table` head and wrapper with an empty `<tbody id>` (history feeds, package dependencies) |
| A card whose title opens the item (job cards) | `card_head_link(title, href, sub, id)` + slot: actions |

**Layout and content helpers** (classes in `ds.css`, used with the macros
above where a macro would add nothing): `ds-align-end` (a cluster of labelled
fields + its button, bottom-aligned), `ds-grow` (the one cluster item that
takes the free width), `ds-nowrap` (codes such as `code-invalid` never break),
`ds-facts` (key facts as a 4 / 3 / 2 / 1 column grid of `label + value` pairs,
`detail__field--wide` spans two), `ds-group-row` (a group header row inside a
`table`, e.g. issues by severity), `ds-glyph` (a one- or two-letter badge with
the full code in `title`), `ds-badge--link` (a badge that is a link),
`ds-subhead` (a small heading inside a card body), `ds-scroll-x` (a wide
drawing scrolls inside its card), `ds-table--fixed` (shared column widths
across several tables), `ds-rail` (the resource-type rail as a card; capped
and scrolling below 1250 px so the content comes first), `ds-form` (a form
that embeds a shared combobox: its `.field__input` controls take the one
outlined 36 px look), `ds-hint-disclosure` (a one-line collapsed operator
note inside a card, no box of its own), `ds-dialog` (the one dialog
surface, emitted by `dialog`; `ds-dialog--editor` sizes the Resources
editor; head and action row fixed, body scrolls, full-screen sheet below
480 px; § 4a),
`ds-dialog__flat` (a list inside a dialog that must not become a second
scroll box on phones), `ds-scroll-x--fit` (set by a drawing's script when it
re-laid itself out to fit the width — the CQL graph on phones),
`ds-touch-only` / `ds-hover-only` (wording that differs between touch and
mouse, e.g. "Tap to choose a file" vs "Drop a file here").

**Behaviours** (`assets/ds.js`, loaded by both consoles): scrolling strips
(`route_tabs`, `segmented`, `ds-scroll-x`, the phone type rail) scroll the
current item into view and set `data-ds-overflow` so only a continuing edge
fades; `HfsDialog.trap(panel)` / `HfsDialog.focusFirst(panel)` give any
dialog focus-in and a Tab trap (automatic for `dialog`); `HfsDialog.open/close`; empty
stacked-table cells get `data-ds-empty`.

**Admin-area additions** (appended for the console admin pages; gallery
`/ui/_design#admin`):

| Need | Macro |
|---|---|
| An entity in a grid of cards (endpoint, job) | `card_head_link(title, href, sub, id, level)` — card_head whose title is a link; cards in a `grid` line their body, metrics and foot up across a row |
| A figure that is not known yet | `kpi_unknown(label, sub, unknown_label, href)` — an em dash named for assistive tech, never a made-up zero |
| Compact figures inside a card | `metrics(label)` + `metric(label, value)` — 4 / 2 columns, pinned to the bottom of a grid card |
| One fact of a health strip | `status_item(tone, label, value)` in a `cluster` (wraps; ok / warn / danger carry their icon) |
| Progress of a job | `progress(label, percent, known, value_text)` — a native `<progress>`, indeterminate when not known; no inline widths |
| A ranked list with bars (top types) | `bar_list(label)` + `bar_row(name, href, value, percent)` |
| A search that filters as you type | `search_live(name, label, value, placeholder, id, get, target, swap, select, sync, push_url)` — `search` plus its htmx wiring |
| A JS stepper | `wizard_steps(items, label)` — `steps` whose steps are `data-wizard-go` buttons |
| A form's save bar | `save_bar(label)` (the endpoint settings float it until something changed; the form carries `ds-save-form` so its room is reserved only then) |
| A value to copy (base URL, password) | `copy_value(value, label)` |
| A modal dialog (add, edit, confirm with a typed id) | `dialog_trigger(label, id, variant, icon_name, icon_only, trigger_id)` + `dialog(id, title, close_label, open, marker, size)` (size `sm` / `md` / `lg` / `xl` by content, § 4c) — slot: one form ending in an `addbox__actions` row. A native `<dialog>` opened with `showModal()` (top layer, `::backdrop` scrim, page inert, Esc, focus moved in and trapped, back to the trigger on close, ask-before-discard for tracked forms); the trigger is a normal button that stays in place. Without JS the trigger links to `#id` and the dialog shows by `:target`; `open` renders it open (failed submit). Below 480 px a full-screen sheet with head and actions fixed. Never a `<details>` summary as the backdrop |

The console's own `partials/components.html` macros emit the same markup:
`form_section` is the `settings_section` layout (header row over the fields
right), `inherit_toggle` a `ds-switch` with its inherited-value inset,
`secret_field`, `job_progress`, `copy_field` and `verify_panel` the matching
ds pieces.

Tones: `ok | warn | danger | info | accent | muted` (`helios_ui_chrome::ds::TONES`). Buttons: at most one
primary per view; danger only for destructive actions (and those confirm via
`HfsConfirm`); ghost for row and toolbar actions; icon-only buttons always get
a label (it becomes `aria-label`).

Template gotchas: don't name a page field `tabs` (the base layout has a local
of that name); pass macro arguments as plain values or struct fields (not `~`
concatenations or loop references to `&str` — compute them in Rust).

## 6. Page templates

**Every console page extends exactly one page-type layout and only fills its
slots.** The layouts live in `crates/ui-chrome/templates/ds/pages/` (linked
into both consoles as `templates/ds/pages/`), each extends the console's own
`layouts/base.html` through `ds/pages/page.html`, and each declares its type
on `<main>` (`class="… ds-pg ds-pg--<type>" data-page-type="<type>"`). The
geometry is in `ds.css` § page templates and asserted per type on every route
by `crates/ui/e2e/tests/page-templates.spec.ts`; the design lint fails a
console page template that does not extend a page layout.

| Type | Layout | For |
|---|---|---|
| List | `ds/pages/list.html` | a collection: jobs, users, code systems, packages |
| Detail | `ds/pages/detail.html` | one thing: a job, a client, a code system, a resource |
| Settings | `ds/pages/settings.html` | configuration of one thing |
| Dashboard | `ds/pages/dashboard.html` | an overview of an area |
| Wizard | `ds/pages/wizard.html` | a task that ends in a submit (create, start, run) |
| Message | `ds/pages/message.html` | not found, no access, error, feature off |
| Auth | `layouts/auth.html` / the IdP layout | sign-in and hosted account pages (standalone card) |

**The head (every type, identical geometry).** Three fixed rows:

| Slot | Row | Content |
|---|---|---|
| `head_context` | 20 px | `ds::crumbs` + `ds::crumb`: the parent pages (a detail names its list); on a top-level page the endpoint in scope, else the sidebar section (`partials/shell/context.html` in the HFS console, `partials/hts-context.html` in terminology). Never the current page. |
| `head_title` + `head_actions` | 32 px | the one `<h1>` (one line, ellipsis) and the actions on its baseline — at most one primary |
| `head_sub` | 20 px | one line: the lede text, or a `ds::page_meta()` facts row (status, URL, version …; a long last fact ellipsizes). Reserved when empty. |

Then the section's route tabs (the shell, 16 px below the head; pages under
a parent override `{% block route_tabs %}` with nothing), then the body 24 px
below. On a sectioned page the title names the sidebar entry and the current
route tab names the page.

**Bodies.**

- **List** — `notices` · `kpis` (optional `ds::kpi_row`) · `rail` (optional
  type rail, 260 px, left) · **the list card, emitted by the layout**:
  `toolbar` (one `ds::toolbar` row; filters beyond three go in
  `ds::more_filters`), `table` (flush `ds::table` / rows partial / an
  `empty_state`), `foot` (pagination or a count) · `after` (secondary cards).
- **Detail** — `notices` · **the summary panel, emitted by the layout**:
  `summary` holds the key facts (`ds::summary`, `ds::dl` or `ds-facts`; all
  render as one 4 / 3 / 2 / 1-column fact grid there) · `views` (optional
  `ds::segmented`) · `main` (the workbench: a stack of cards). An optional
  `rail` (260 px, left, at the List rail's x 280) sits beside that column —
  the SQL on FHIR workbenches put their artifact rail there; the column
  (`.ds-pg-col`, `data-ws-center`) holds the summary, views and main.
- **Settings** — `notices` · `sections` (a stack of `ds::settings_section`:
  a **header row** — title with its description under it on the left, an
  optional section-level control on the right (`.ds-settings__control`,
  e.g. the inherit switch, written as the slot's first content; back in
  flow on phones) — over the **fields across the full card width** in a
  responsive grid (`--ds-settings-field-min` 320 px columns: three at a
  1440 px window, two at 1024, one on phones). A short field (one input /
  select, a checkbox) takes a column; textareas, radio cards, groups,
  tables, notices and action rows the row. A `ds::grid` of fields inside a
  section joins the section's columns; a fieldset of fields uses them too
  (subgrid); `ds-settings__pair` puts a switch in the first column and the
  options it governs beside it. Dangerous actions last) · `after` (save
  bar). Never a fixed label column beside a tall field area (§ 4b).
- **Dashboard** — `notices` · `kpis` (one `ds::kpi_row`) · `cards` (a
  card grid: two up, four up from 1800 px of content, § 4c;
  `ds-pg-span` spans the row) · `after` (full-width cards).
- **Wizard** — `notices` · **the wizard card, emitted by
  the layout**: `steps` (or a `ds-pg-steps` wrapper inside the form when a
  script needs the steps in it), `form` (the page's `<form>`: sections
  inside it lose their own card chrome — no card in a card — use the
  settings-section grid, and end with
  `ds::card_foot`: Cancel / Back / Continue) · `after` (the task's result).
- **Message** — no route tabs: the status code in
  `head_context`, the situation as the title, one card with a
  `ds::empty_state` (its slot: the way on).

Every type uses the same content width at every window size: the whole
column between the `.content` gutters (x 280 → 1408 at 1440), with no cap
on larger monitors; a Message centres its head and card in it (§ 4c). A page needing an extra class on
`<main>` fills `content_extra`; a List page whose rail and card share a
master-detail / workspace container puts its data hooks in `list_attrs`
(attributes only) and the card's in `card_attrs`; a Detail page with a
rail does the same with `list_attrs`. **The workspace** (`data-ws`,
workspace.js) is that container on either type: the rail collapses to a
44 px strip and back (its `[data-rail-toggle]`; remembered as
`hfs-ws-rail`, `data-rail-few` starts a short rail collapsed), an editor /
form pairing gets a draggable, keyboard-operable split (`hfs-ws-split`)
and a JSON / form / both view switch (`hfs-ws-view`); the page scrolls
like any other — no full-height app shell. Asserted by
`crates/ui/e2e/tests/workspace-split.spec.ts` (manager leg). Pages never
add page CSS: a variant the slots cannot express is a change to the layout
(and its guard), reviewed like any component.

## 6b. Back goes to the origin; history

**The origin travels with the link.** A link from a page's content to another
console page (a row, a card, an editor link, a "New" button) carries that
page's address — path, query (filters, sort, page, tab) and fragment — as
`return_to` (shell.js adds it on click; boosted requests follow the link as
it reads at click time). The server validates it
(`navigation::origin_in_query`: a same-origin `/ui` path only — never an
absolute URL, `//host`, a backslash, traversal out of `/ui`, or longer than
2 KB) and the page head shows **a back link to exactly that origin, first on
the context line** (`partials/page-back.html` via block `head_back` of
`ds/pages/page.html`; the resource editor overrides it with its own, which
also falls back to the resource's list). Without a valid origin there is no
back link; the crumbs beside it are **structural** (the parent pages) and
never take the origin. Links within a page (same path), the sidebar, route
tabs, crumbs and the back link itself carry nothing; a link to the page the
origin names lands on the origin itself. Opt a link out with
`data-no-origin`.

**Forms honour it.** A form posted from a page opened with an origin (Save,
Delete) whose answer redirects to the origin's page lands on the origin
itself, the redirect's own notice parameters (`done=`) added
(`navigation::land_on_origin`, from the posting page's same-origin
`Referer`); Cancel links point at the origin.

**History.** A route tab, a view tab (`ds::segmented` links), a page link or
an explicit submit **pushes** an entry. Typing in a live filter (the list
toolbar's `hx_get`, `ds::search_live(push_url=true)`, rail filters)
**replaces** the current entry with the filtered page address
(`data-url-state`), so the address bar, a reload, Back and a detail page's
back link all show the list as filtered — without an entry per keystroke.
Back / Forward restore the in-place page from htmx's history cache (or
reload it on a miss), with the URL-backed state.

Guarded by `tests/navigation-matrix.spec.ts` (manager leg, 1440 and 390).

## 6a. Audit patterns → components

The UI audit (2026-12, cross-cutting patterns X1–X14) maps onto exactly one
component each; a page that uses the component cannot reproduce the defect.

| Audit pattern | Solved by |
|---|---|
| X1 cards without inset | `card_body` / `card_head` / `card_foot` (16 px), `settings_section` (20 px); gallery guard: text ≥ 12 px from a card edge |
| X2 endless unpaged lists | `pagination` in `card_foot`, `toolbar` filters, `td_clamp` for long prose |
| X3 double-gutter table cards | `table` inside `card` runs flush; first/last cell carry the card inset |
| X4 4–6 badge styles | `badge` (one style; `.status-pill` and coloured text retire in Phase B) |
| X5 two input styles | `field_*` and `toolbar` controls: one outlined 36 px style |
| X6 tab / segmented variants | `route_tabs` (pages; one scrolling row, fades only an edge that continues) and `segmented` (views; label-sized segments over a shared minimum, scroll inside the track when too long) — nothing else |
| X7 phone stacked tables | `table(stack=true)` + `label` on cells: 35 % label / 65 % value grid, badges start-aligned |
| X8 dialog without scrim | `dialog` + `dialog_trigger` (native `<dialog>`, `::backdrop`); the Resources editor uses the same surface (`ds-dialog--editor`) |
| X9 page-head drift | `page_head` in `{% block page_head %}`: back link / breadcrumb, title + actions on one row, lede / `page_meta`, then the shell's route tabs (§ 6) |
| X10 wasted space | `settings_section` (header row over full-width fields), `grid(2)` field rows, `field_input(short=true)`, `kpi` ≤ 96 px, `summary` 32 % term column |
| X11 five empty states | `empty_state` (and `table(empty=true)` inside tables) |
| X12 i18n gaps | macros take localized strings only; the gallery shows en / es / de / zh-Hant side by side |
| X13 wrong active nav | shell: each route declares its nav item (Phase B, not a macro) |
| X14 fragments as pages | routing rule, not a macro (Phase B) |

## 7. Hard bans

Enforced by `scripts/ui-lint/ds_lint.py` (CI job "design lint") and the
Playwright guards; existing violations are baselined, new ones fail.

- No raw colours (`#hex`, `rgb()`, `hsl()`) outside the token layer.
- No raw `px` for margin / padding / gap / inset outside token blocks — use
  `--s*` / `--ds-*`.
- No `!important` (exceptions: `[hidden]`, reduced-motion).
- **No new page-specific CSS.** No new selector in app.css's `pages` layer or
  unlayered; `ds.css` rules target `.ds-*` classes only. Need a variant? Add it
  to a macro.
- No raw `<select>` (`tpl-select`) and no script-built SELECT (`js-select`):
  use the select macros / `HfsSelect.create` (§ 5 Select). Both zero
  baseline.
- No hand-written `<table>`, card (`class="card…"`), or tab markup
  (`role="tablist"`, `*-tabs`) in templates — use the macros. No inline
  `style=""`.
- No second spelling of an existing primitive; no `<h1>` other than
  `page_head`'s; no button geometry overrides.
- No hard-coded English in product pages (Fluent keys; `/ui/_design`'s
  explanatory prose is the one exception — it is a developer tool).

## 8. Enforcement and how to run it

| Check | Local command | CI (`hm-ui.yml`) |
|---|---|---|
| CSS + template lint (ratchet) | `python3 scripts/ui-lint/ds_lint.py` (`--summary`, `--update` after fixing) | job "design lint" |
| Total CSS never grows: `css-total-lines` (lines of every non-vendor stylesheet under `crates/*/assets`) is a NO_GROWTH metric in `baseline.json`; a change that adds CSS consolidates elsewhere first, and `--update` refuses to record growth | `python3 scripts/ui-lint/ds_lint.py` (`--update` records a smaller total) | job "design lint" |
| Page templates: every page template extends a page-type layout; page-specific CSS can never grow | `python3 scripts/ui-lint/ds_lint.py` (`tpl-page-layout`, zero baseline; `css-page-selector` refuses `--update` growth) | job "design lint" |
| Page-type geometry on every route + "no route without a page type" | manager leg `HFS_E2E_PORT=8090 HFS_E2E_MANAGER=1 node boot.mjs`, then `HFS_E2E_MANAGER_BASE_URL=http://127.0.0.1:8090 npx playwright test tests/page-templates.spec.ts --project=chromium` | job "browser checks" (must pass) |
| Phones and touch (§ 4a): 360 px coarse pointer on every route — no horizontal scroll, 16 px inputs, 40 px targets, 12 px text | manager leg, then `HFS_E2E_MANAGER_BASE_URL=http://127.0.0.1:8090 npx playwright test tests/mobile-guard.spec.ts --project=chromium` | job "browser checks" (must pass) |
| Geometry: no clipped text, centred segmented / tab / badge / button children, progress inside its box (1440 / 768 / 390) | same, `tests/geometry-guard.spec.ts` | job "browser checks" (must pass) |
| Whitespace (§ 4b): no sparse columns, no empty region ≥ 240 × 240 px inside main (1440 / 1024; 1920 / 2560 with the bound scaled to the column) | same, `tests/whitespace-guard.spec.ts` | job "browser checks" (must pass) |
| Large monitors (§ 4c): fluid pages, the centred message card, no sideways table scroll, dialog sizes (1920 / 2560 / 3440) | same, `tests/wide-guard.spec.ts` | job "browser checks" (must pass) |
| Navigation state (§ 4c): after in-place steps, Back / Forward and a back/forward-cache restore, main's box, the page head, `data-page-type`, the active entry, the title and the body classes equal a fresh load of the URL (1440 / 1920 / 2560) | same, `tests/nav-state-guard.spec.ts` | job "browser checks" (must pass) |
| Back goes to the origin (§ 6b): back link + Back / Forward return to the exact origin with its state; tabs push, live filters replace; hostile `return_to` refused (1440 / 390) | same, `tests/navigation-matrix.spec.ts` | job "browser checks" (must pass) |
| Macro rendering, density tokens | `cargo test -p helios-ui-chrome` | HealthyMind CI |
| Gallery route + locales | `cargo test -p helios-ui design_gallery` | HealthyMind CI |
| Gallery structure + visual regression | `npx playwright test tests/design-gallery.spec.ts --project=chromium` (in the Playwright container, see docs/ops/ci.md) | job "browser checks" |
| design-system + a11y guards, light + dark | `PLAYWRIGHT_JSON_OUTPUT_NAME=r.json npx playwright test tests/design-system.spec.ts tests/a11y.spec.ts --project=chromium --reporter=json` then `python3 scripts/ui-lint/pw_ratchet.py r.json` | job "browser checks" |

Ratchets: `scripts/ui-lint/baseline.json` (lint) lists today's known
violations; CI fails only on new ones and prints a notice when entries are
fixed — then run the `--update` command and commit the smaller baseline.
`crates/ui/e2e/ratchet-baseline.json` (Playwright findings) is empty and the
design-system + a11y step is must-pass: fix the page or the token, never list
a failure. Never grow a baseline to make a PR pass without review.

Visual baselines: `crates/ui/e2e/tests/design-gallery.spec.ts-snapshots/`,
Linux PNGs generated in `mcr.microsoft.com/playwright:v1.49.1-noble`. To
regenerate after an intended visual change: run the "HealthyMind UI" workflow
with `update_snapshots` (or let a run with a missing baseline write it), take
the `gallery-snapshots` artifact, copy it into that folder, commit. Never
commit snapshots rendered on a workstation.
