#!/usr/bin/env python3
"""Check the reviewed ignore list of `.cargo/audit.toml` (HealthyMind CI).

Usage: hm-audit-ignores.py <audit.toml> [<unfiltered-report.json>]

* Every entry of `[advisories] ignore` must be a RustSec id written on its own
  line with a trailing `# reason` comment (the full review note goes in the
  comment block above it; see the file's header).
* With the JSON report of a `cargo audit --json` run that ignored nothing,
  every ignored id must still match an advisory in the lockfile: an entry
  whose crate was upgraded or dropped is stale and must be deleted, so the
  list only ever holds advisories somebody has looked at for this lockfile.

Exits non-zero with one line per problem.
"""

import json
import re
import sys
import tomllib

ID = re.compile(r"^RUSTSEC-\d{4}-\d{4}$")
LINE = re.compile(r'^\s*"(?P<id>[^"]+)"\s*,?\s*(?:#\s*(?P<reason>.*\S))?\s*$')


def main() -> int:
    if len(sys.argv) not in (2, 3):
        print(__doc__, file=sys.stderr)
        return 2
    path = sys.argv[1]
    text = open(path, encoding="utf-8").read()
    ignored = tomllib.loads(text).get("advisories", {}).get("ignore", [])
    problems = []

    # The literal lines of the ignore array, to see each id's comment.
    reasons = {}
    in_array = False
    for raw in text.splitlines():
        stripped = raw.strip()
        if not in_array:
            if re.match(r"^ignore\s*=\s*\[", stripped):
                in_array = True
                if stripped.endswith("]"):
                    problems.append("write the ignore list one id per line")
                    break
            continue
        if stripped.startswith("]"):
            break
        if not stripped or stripped.startswith("#"):
            continue
        match = LINE.match(raw)
        if not match:
            problems.append(f"unexpected line in the ignore list: {stripped}")
            continue
        reasons[match.group("id")] = match.group("reason")

    for advisory in ignored:
        if not ID.match(advisory):
            problems.append(f"{advisory}: not a RustSec advisory id")
        if not reasons.get(advisory):
            problems.append(
                f"{advisory}: ignored without a reason; add a trailing `# reason` "
                "and the review note above it"
            )
    if len(set(ignored)) != len(ignored):
        problems.append("an advisory id is listed twice")

    if len(sys.argv) == 3:
        report = json.load(open(sys.argv[2], encoding="utf-8"))
        found = {
            v["advisory"]["id"]
            for v in report.get("vulnerabilities", {}).get("list", [])
        }
        for kind in report.get("warnings", {}).values():
            for warning in kind:
                advisory = warning.get("advisory") or {}
                if advisory.get("id"):
                    found.add(advisory["id"])
        for advisory in ignored:
            if advisory not in found:
                problems.append(
                    f"{advisory}: ignored but no longer reported for Cargo.lock; "
                    "delete the stale entry"
                )

    for problem in problems:
        print(f"::error file={path}::{problem}")
    if not problems:
        print(f"{len(ignored)} reviewed ignore(s), each with a reason and still current")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
