#!/usr/bin/env python3
"""Design-system lint with a ratchet (DESIGN.md § Enforcement).

Scans the console stylesheets and templates for off-system styling and
compares the findings with the committed baseline (baseline.json next to this
file). Existing violations are recorded there; CI fails only on NEW ones and
prints a reminder when baseline entries have been fixed and can be removed.

Rules
  css-color-literal    hex / rgb() / hsl() outside the token layer
  css-raw-px-spacing   px values in margin / padding / gap / inset outside the token layer
  css-important        !important (allowed: [hidden], prefers-reduced-motion)
  css-page-selector    a selector in the `pages` layer or outside any layer:
                       page-specific CSS; new ones are not allowed
  ds-css-scope         ds.css `@layer ds` selectors must target a .ds-* class
                       (exception: the touch layer — `@layer ds-touch`, whose
                       rules must sit inside `@media (pointer: coarse)`; they
                       size every control, so they may name base elements and
                       the shared control classes)
  tpl-table            hand-written <table> outside the ds macros
  tpl-card             hand-written card markup (class token `card`)
  tpl-tabs             hand-written tab markup (role="tablist" or a *tabs class)
  tpl-inline-style     style="…" attribute
  css-vendor-list      a vendor pseudo-element in a selector list with another
                       engine's or a plain selector (the browser drops the whole
                       rule) — zero baseline
  tpl-script-swap      a page's <script src> without data-swap-safe: the
                       persistent shell would drop the in-place swap and load
                       the page as a full document (crates/ui/assets/shell.js).
                       Layout templates (the document <head>) are exempt.
                       Zero baseline: every page script is lifecycle-clean.
  tpl-page-layout      a console page template (crates/ui/templates/pages,
                       crates/hts-ui/templates/pages) that does not extend one
                       of the page-type layouts (ds/pages/*.html) or an auth
                       layout — zero baseline (DESIGN.md § 6)

  tpl-select           a <select> that is not the design-system select: every
                       one is written with ds::select / ds::field_select /
                       ds::filter_select, or (a page hook the macros cannot
                       carry) marked `data-ds-select` — zero baseline
  js-select            a page script that builds a SELECT itself
                       (createElement("select") / h("select", …)) instead of
                       HfsSelect.create (crates/ui/assets/ds-select.js) — zero
                       baseline

ds.css and ds/ templates have a zero baseline: any finding there fails.

Metric (NO_GROWTH, baseline.json "metrics"):
  css-total-lines      lines of every non-vendor stylesheet under
                       crates/*/assets; fails when it grows, and --update
                       refuses to record growth.

Usage
  python3 scripts/ui-lint/ds_lint.py             # check against the baseline
  python3 scripts/ui-lint/ds_lint.py --update    # rewrite the baseline (after fixing,
                                                 #   or with review approval to accept)
  python3 scripts/ui-lint/ds_lint.py --summary   # counts per rule

Findings are keyed by content (file, rule, selector/property/value), not by
line number, so unrelated edits that move lines do not trip the ratchet.
Python 3 standard library only.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BASELINE = Path(__file__).resolve().parent / "baseline.json"

CSS_FILES = ["crates/ui/assets/app.css", "crates/ui/assets/search.css", "crates/ui/assets/ds.css"]
ZERO_BASELINE_CSS = {"crates/ui/assets/ds.css"}
TEMPLATE_ROOTS = ["crates/ui/templates", "crates/hts-ui/templates", "crates/ui-chrome/templates"]
# The macro library itself (and its symlinked copies) is where the markup is
# allowed to live.
TEMPLATE_EXCLUDE = ("crates/ui-chrome/templates/ds/",)

RULES = {
    "css-color-literal": "colour literal outside the token layer — use a colour token (DESIGN.md § Colour)",
    "css-raw-px-spacing": "raw px spacing — use --s1…--s7 / --ds-* tokens (DESIGN.md § Spacing)",
    "css-important": "!important — fix the cascade instead",
    "css-page-selector": "new page-specific selector — compose the ds macros instead (DESIGN.md § Hard bans)",
    "ds-css-scope": "ds.css rule must target a .ds-* class",
    "tpl-table": "hand-written <table> — use ds::table",
    "tpl-card": "hand-written card markup — use ds::card",
    "tpl-tabs": "hand-written tabs — use ds::tabs / ds::route_tabs / ds::segmented",
    "tpl-inline-style": "inline style attribute — use a ds macro or class",
    "tpl-script-swap": "page <script src> without data-swap-safe — make the script lifecycle-clean (HM.page) and mark it",
    "tpl-page-layout": "page template must extend a page-type layout (ds/pages/*.html) or an auth layout (DESIGN.md § 6)",
    "tpl-select": "raw <select> — use ds::select / ds::field_select / ds::filter_select (the design-system select, DESIGN.md § Select)",
    "js-select": "a script builds a <select> itself — use HfsSelect.create (ds-select.js)",
    "css-vendor-list": "a vendor pseudo (::-webkit-* / ::-moz-* / :-ms-*) shares a selector list with another engine's or a plain selector — browsers drop the whole rule; give each engine its own rule",
}

VENDOR_PSEUDO_RE = re.compile(r"::?-(moz|webkit|ms)-")

SCRIPT_SRC_RE = re.compile(r"<script\b[^>]*\bsrc\s*=[^>]*>", re.I)

# Page templates: every one extends exactly one page-type layout.
PAGE_ROOTS = ("crates/ui/templates/pages/", "crates/hts-ui/templates/pages/")
PAGE_LAYOUT_RE = re.compile(r'\{%-?\s*extends\s+"(ds/pages/(?:list|detail|settings|dashboard|wizard|message)\.html|layouts/auth\.html)"')
# Not pages: the developer gallery (declares data-page-type="gallery"), the
# embedded-terminology host frame and the copy-me scaffold (not compiled).
PAGE_EXEMPT = {
    "crates/ui/templates/pages/design-gallery.html",
    "crates/ui/templates/pages/shell-frame.html",
    "crates/ui/templates/pages/_scaffold.html",
}
# Rules that may never grow, not even through --update.
NO_GROWTH = ("css-page-selector",)

COLOR_RE = re.compile(r"#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?)\(")
PX_RE = re.compile(r"(?<![\w.-])(?!0px)\d*\.?\d+px\b")
SPACING_PROP_RE = re.compile(
    r"^(?:margin|padding|gap|row-gap|column-gap|inset|scroll-margin|scroll-padding)(?:-[a-z-]+)?$"
)


# --------------------------------------------------------------------- CSS


def strip_comments(text: str) -> str:
    """Blank out comments, keeping newlines so line numbers survive."""
    return re.sub(r"/\*.*?\*/", lambda m: re.sub(r"[^\n]", " ", m.group(0)), text, flags=re.S)


def norm(s: str) -> str:
    return re.sub(r"\s+", " ", s).strip()


def walk_css(text: str):
    """Yield (kind, context, prelude_or_decl, line) for rules and declarations.

    context is the list of enclosing preludes (at-rules and selectors).
    """
    text = strip_comments(text)
    stack: list[str] = []
    buf: list[str] = []
    line = 1
    buf_line = 1
    i = 0
    quote = None
    paren = 0
    while i < len(text):
        ch = text[i]
        if ch == "\n":
            line += 1
        if quote:
            buf.append(ch)
            if ch == "\\" and i + 1 < len(text):
                buf.append(text[i + 1])
                i += 2
                continue
            if ch == quote:
                quote = None
            i += 1
            continue
        if ch in "\"'":
            quote = ch
            buf.append(ch)
        elif ch == "(":
            paren += 1
            buf.append(ch)
        elif ch == ")":
            paren = max(0, paren - 1)
            buf.append(ch)
        elif ch == "{" and paren == 0:
            prelude = norm("".join(buf))
            yield ("open", list(stack), prelude, buf_line)
            stack.append(prelude)
            buf = []
            buf_line = line
        elif ch == "}" and paren == 0:
            decl = norm("".join(buf))
            if decl:
                yield ("decl", list(stack), decl, buf_line)
            if stack:
                stack.pop()
            buf = []
            buf_line = line
        elif ch == ";" and paren == 0:
            decl = norm("".join(buf))
            if decl:
                yield ("decl", list(stack), decl, buf_line)
            buf = []
            buf_line = line
        else:
            if not buf and ch.isspace():
                buf_line = line + (0 if ch != "\n" else 0)
            else:
                if not buf:
                    buf_line = line
                buf.append(ch)
        i += 1


def layer_of(ctx: list[str]) -> str:
    for p in reversed(ctx):
        if p.startswith("@layer"):
            return p.split(None, 1)[1].strip() if " " in p else ""
    return ""


def selector_of(ctx: list[str]) -> str:
    for p in reversed(ctx):
        if not p.startswith("@"):
            return p
    return ""


def media_of(ctx: list[str]) -> str:
    return " | ".join(p for p in ctx if p.startswith("@") and not p.startswith("@layer"))


def scan_css(rel: str, text: str, out: list):
    for kind, ctx, item, line in walk_css(text):
        layer = layer_of(ctx)
        if kind == "open":
            if item.startswith("@"):
                continue
            in_keyframes = any(p.startswith("@keyframes") or p.startswith("@font-face") for p in ctx)
            if in_keyframes:
                continue
            parts = [p.strip() for p in item.split(",")]
            engines = {m for p in parts for m in VENDOR_PSEUDO_RE.findall(p)}
            if engines and len(parts) > 1 and (len(engines) > 1 or any(not VENDOR_PSEUDO_RE.search(p) for p in parts)):
                out.append((rel, "css-vendor-list", f"{media_of(ctx)} :: {norm(item)}", line))
            if rel in ZERO_BASELINE_CSS:
                touch_layer = any("pointer: coarse" in p for p in ctx)
                if layer == "ds-touch" and not touch_layer:
                    out.append((rel, "ds-css-scope", f"ds-touch outside @media (pointer: coarse) :: {item}", line))
                # ds, its sublayers (ds.f2, ds.legacy: rules moved in from app.css)
                # and ds-top (the formerly unlayered app.css overrides, above ds)
                if layer in ("ds", "ds-top") or layer.startswith("ds."):
                    for sel in item.split(","):
                        if ".ds-" not in sel:
                            out.append((rel, "ds-css-scope", f"{media_of(ctx)} :: {norm(sel)}", line))
                        if "#" in sel:
                            out.append((rel, "ds-css-scope", f"id selector {norm(sel)}", line))
                continue
            if layer in ("pages", ""):
                out.append((rel, "css-page-selector", f"{layer or '(unlayered)'} | {media_of(ctx)} :: {item}", line))
            continue
        # declarations
        if ":" not in item or item.startswith("@"):
            continue
        prop, value = item.split(":", 1)
        prop, value = prop.strip().lower(), value.strip()
        if any(p.startswith("@font-face") for p in ctx):
            continue
        sel = selector_of(ctx)
        where = f"{layer or '(unlayered)'} | {media_of(ctx)} :: {sel} {{ {prop}: {value} }}"
        if layer != "tokens" and COLOR_RE.search(value):
            out.append((rel, "css-color-literal", where, line))
        if layer != "tokens" and SPACING_PROP_RE.match(prop) and PX_RE.search(value):
            out.append((rel, "css-raw-px-spacing", where, line))
        if "!important" in value:
            allowed = sel.strip() == "[hidden]" or any("prefers-reduced-motion" in p for p in ctx)
            if not allowed:
                out.append((rel, "css-important", where, line))


# --------------------------------------------------------------- templates

CLASS_ATTR_RE = re.compile(r"""\bclass\s*=\s*(["'])(.*?)\1""", re.S)
TABLE_RE = re.compile(r"<table\b", re.I)
SELECT_TAG_RE = re.compile(r"<select\b[^>]*>", re.I | re.S)
JS_SELECT_RE = re.compile(r"""createElement\(\s*["']select["']\s*\)|\bh\(\s*["']select["']""")
JS_SELECT_OWNER = "crates/ui/assets/ds-select.js"
TABLIST_RE = re.compile(r"""role\s*=\s*["']tablist["']""")
STYLE_RE = re.compile(r"""\sstyle\s*=\s*["']""")
CARD_TOKEN_RE = re.compile(r"(?<![\w-])card(?![\w-])")
TABS_TOKEN_RE = re.compile(r"(?<![\w-])[\w-]*tabs(?![\w-])")


def scan_template(rel: str, text: str, out: list):
    def line_at(pos: int) -> int:
        return text.count("\n", 0, pos) + 1

    if "/layouts/" not in rel:
        for m in SCRIPT_SRC_RE.finditer(text):
            if not re.search(r"\sdata-swap-safe(?=[\s>=/])", m.group(0)):
                src = re.search(r"src\s*=\s*\"([^\"]*)\"", m.group(0))
                out.append((rel, "tpl-script-swap", src.group(1) if src else m.group(0), line_at(m.start())))

    if rel.startswith(PAGE_ROOTS) and rel not in PAGE_EXEMPT and not PAGE_LAYOUT_RE.search(text):
        out.append((rel, "tpl-page-layout", "extends", 1))

    for m in TABLE_RE.finditer(text):
        out.append((rel, "tpl-table", "<table>", line_at(m.start())))
    for m in SELECT_TAG_RE.finditer(text):
        if not re.search(r"\sdata-ds-select(?=[\s>=/])", m.group(0)):
            out.append((rel, "tpl-select", "<select>", line_at(m.start())))
    for m in TABLIST_RE.finditer(text):
        out.append((rel, "tpl-tabs", 'role="tablist"', line_at(m.start())))
    for m in STYLE_RE.finditer(text):
        out.append((rel, "tpl-inline-style", "style=", line_at(m.start())))
    for m in CLASS_ATTR_RE.finditer(text):
        value = re.sub(r"\{\{.*?\}\}|\{%.*?%\}", " ", m.group(2), flags=re.S)
        if CARD_TOKEN_RE.search(value):
            out.append((rel, "tpl-card", 'class="card"', line_at(m.start())))
        for t in TABS_TOKEN_RE.findall(value):
            if t.startswith("ds-"):
                continue
            out.append((rel, "tpl-tabs", f"class {t}", line_at(m.start())))


# ------------------------------------------------------------------ driver


def collect() -> list:
    out: list = []
    for rel in CSS_FILES:
        p = ROOT / rel
        if p.exists():
            scan_css(rel, p.read_text(encoding="utf-8"), out)
    for root in TEMPLATE_ROOTS:
        base = ROOT / root
        for dirpath, dirnames, filenames in os.walk(base):  # does not follow symlinks
            for name in sorted(filenames):
                if not name.endswith(".html"):
                    continue
                rel = str((Path(dirpath) / name).relative_to(ROOT))
                if rel.startswith(TEMPLATE_EXCLUDE):
                    continue
                scan_template(rel, (Path(dirpath) / name).read_text(encoding="utf-8"), out)
    for p in sorted(ROOT.glob("crates/*/assets/**/*.js")):
        rel = str(p.relative_to(ROOT))
        if "vendor" in p.parts or rel == JS_SELECT_OWNER or p.is_symlink():
            continue
        text = p.read_text(encoding="utf-8", errors="replace")
        for m in JS_SELECT_RE.finditer(text):
            out.append((rel, "js-select", m.group(0), text.count("\n", 0, m.start()) + 1))
    return out


def css_total_lines() -> int:
    """Lines of every non-vendor stylesheet under crates/*/assets (the e2e
    test CSS excluded): the NO_GROWTH `css-total-lines` metric."""
    total = 0
    for p in sorted(ROOT.glob("crates/*/assets/**/*.css")):
        if "vendor" in p.parts:
            continue
        total += p.read_text(encoding="utf-8").count("\n")
    return total


def key(f) -> str:
    rel, rule, what, _line = f
    return f"{rule}\t{rel}\t{what}"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--update", action="store_true", help="rewrite baseline.json from the current findings")
    ap.add_argument("--summary", action="store_true", help="print counts per rule and exit 0")
    args = ap.parse_args()

    findings = collect()
    counts = Counter(key(f) for f in findings)
    by_key = defaultdict(list)
    for f in findings:
        by_key[key(f)].append(f)

    zero = [f for f in findings if f[0] in ZERO_BASELINE_CSS or f[1] in ("ds-css-scope", "tpl-page-layout", "tpl-script-swap", "css-vendor-list")]

    per_rule = Counter(f[1] for f in findings)
    if args.summary:
        for rule in RULES:
            print(f"{rule:22} {per_rule.get(rule, 0):6}")
        return 0

    css_lines = css_total_lines()
    old_metrics = json.loads(BASELINE.read_text(encoding="utf-8")).get("metrics", {}) if BASELINE.exists() else {}
    if args.update:
        old_totals = json.loads(BASELINE.read_text(encoding="utf-8")).get("totals", {}) if BASELINE.exists() else {}
        if css_lines > old_metrics.get("css-total-lines", css_lines):
            print(f"refusing to grow css-total-lines ({old_metrics['css-total-lines']} -> {css_lines}): "
                  "consolidate into the ds components instead of adding CSS (DESIGN.md § 8)")
            return 1
        grown = [r for r in NO_GROWTH if per_rule.get(r, 0) > old_totals.get(r, per_rule.get(r, 0))]
        if grown:
            print(f"refusing to grow {', '.join(grown)}: page-specific CSS is banned outright (DESIGN.md § 7)")
            return 1
        if zero:
            for f in zero:
                print(f"{f[0]}:{f[3]}: {f[1]}: {f[2]}")
            print("refusing to baseline findings in ds.css / ds macros (zero baseline)")
            return 1
        data = {
            "_comment": "Generated by scripts/ui-lint/ds_lint.py --update. Existing design-system violations; "
            "CI fails on anything not listed here. Shrink it, never grow it without review.",
            "totals": {r: per_rule.get(r, 0) for r in RULES},
            "metrics": {"css-total-lines": css_lines},
            "counts": dict(sorted(counts.items())),
        }
        BASELINE.write_text(json.dumps(data, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"baseline written: {sum(counts.values())} findings in {len(counts)} keys")
        return 0

    base = json.loads(BASELINE.read_text(encoding="utf-8")).get("counts", {}) if BASELINE.exists() else {}
    gha = os.environ.get("GITHUB_ACTIONS") == "true"
    new = []
    for k, n in counts.items():
        allowed = 0 if k.split("\t")[1] in ZERO_BASELINE_CSS else base.get(k, 0)
        if n > allowed:
            new.append((k, n, allowed))
    fixed = [(k, n, counts.get(k, 0)) for k, n in base.items() if counts.get(k, 0) < n]

    for k, n, allowed in sorted(new):
        rule, rel, what = k.split("\t", 2)
        for f in by_key[k]:
            msg = f"{RULES[rule]} ({n - allowed} new): {what}"
            if gha:
                print(f"::error file={rel},line={f[3]},title=ds-lint {rule}::{msg}")
            else:
                print(f"{rel}:{f[3]}: {rule}: {msg}")
    if fixed:
        total = sum(n - c for _, n, c in fixed)
        msg = (f"{total} baselined design-system violation(s) are fixed — run "
               f"`python3 scripts/ui-lint/ds_lint.py --update` and commit baseline.json to lock that in.")
        print(f"::notice title=ds-lint ratchet::{msg}" if gha else f"note: {msg}")
    print("ds-lint: " + ", ".join(f"{r}={per_rule.get(r, 0)}" for r in RULES) + f", css-total-lines={css_lines}")
    grew = "css-total-lines" in old_metrics and css_lines > old_metrics["css-total-lines"]
    if grew:
        print(f"ds-lint: FAILED — css-total-lines grew from {old_metrics['css-total-lines']} to {css_lines}: "
              "consolidate into the ds components instead of adding CSS (DESIGN.md § 8).")
        return 1
    if "css-total-lines" in old_metrics and css_lines < old_metrics["css-total-lines"]:
        msg = (f"css-total-lines shrank ({old_metrics['css-total-lines']} -> {css_lines}) — run "
               "`python3 scripts/ui-lint/ds_lint.py --update` and commit baseline.json to lock that in.")
        print(f"::notice title=ds-lint ratchet::{msg}" if gha else f"note: {msg}")
    if new:
        print(f"ds-lint: FAILED — {sum(n - a for _, n, a in new)} new violation(s). "
              "Use the ds macros / tokens (DESIGN.md); see /ui/_design.")
        return 1
    print("ds-lint: OK (no new violations)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
