#!/usr/bin/env python3
"""Documentation and corpus integrity checks for artidir.

Checks, using the standard library, and for the schemas of 4 and 6 the
optional `jsonschema` package, which CI (`CI` set) requires:
  1. Every relative Markdown link and image resolves, inside the
     repository; every #anchor exists.
  2. Each entry of docs/decisions.md has a number of its own, in order.
  3. Every JSON file parses (except conformance/fixtures, which may hold
     deliberately invalid files).
  4. Conformance cases: with `jsonschema`, each fits
     conformance/case.schema.json. And what no schema of one case can
     say: its id matches its file name, no other case has it, and it
     starts with the case's level; its fixture, guest entry, and every
     cited spec anchor exist; each step is a kind its level has, and a
     level C call is the shell's.
  5. Methods in spec/schemas/api.v1.json and the table in spec/api.md agree.
  6. Manifest examples: valid-* declare arti 2; with `jsonschema`, valid-*
     pass and invalid-* fail spec/schemas/arti.v2.schema.json. Run record
     examples (spec/examples/runs): each invalid-* has a row in their
     README saying whether the schema or the prose alone refuses it; with
     `jsonschema`, valid-* pass spec/schemas/run.v1.schema.json and
     invalid-* fail it or pass it as their row says. The outbox, receipts,
     and waiting examples (spec/examples/shapes) are held the same way,
     each to the schema the second word of its name says.
  7. No machine-specific absolute paths (home directories) appear in text
     files, so the repository stays portable between machines.
  8. Every relative href and src in the documentation's HTML pages (docs/)
     resolves, inside the repository, and every #anchor names an id there
     or a Markdown heading.
  9. A site sample of `artidir contract | head -N`, in a page's markup, shows
     the first N lines of the contract's golden, which the CLI's tests hold
     to the binary; the reference page has one.
 10. Each limit the site's reference page (tools.html) shows has the value
     spec/limits.md gives it, and the page shows some. A limit another page
     of the site shows is marked with its name (data-limit), and has that
     value too.
 11. Every text file, code and configuration as well as documents, names
     no milestone, such as M10: ROADMAP.md names its items in words, so
     the name would point at nothing here.
 12. The public site builds (script/site.py, into a scratch folder): the
     build holds the pages to what it writes from them, such as the
     mark's colors, a page in English (every run of the Arabic page's
     words has its translation in the table beside it,
     docs/site/<name>.en.json, or in common.en.json, and none is left
     over), each page's share tags, and llms.txt.
 13. A script that a text file names by its path, such as script/verify.sh,
     is a file script/ holds. A script is named to be run and is never
     linked, so the checks of links do not see it.

Exit status is 0 when everything passes, 1 otherwise.
"""

from __future__ import annotations

import functools
import html
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKIP_DIRS = {".git", ".venv", "node_modules", "dist", "bin", "build", "target",
             ".build", ".swiftpm", "DerivedData", "xcuserdata", ".claude"}

errors: list[str] = []


def fail(msg: str) -> None:
    errors.append(msg)


def rel(p: Path) -> str:
    return p.relative_to(ROOT).as_posix()


def inside(dest: Path) -> bool:
    """Whether `dest`, resolved, is the repository's root or under it. A
    link that leaves it resolves only where another checkout happens to
    sit beside this one."""
    return dest == ROOT or ROOT in dest.parents


def tree_files() -> list[Path]:
    """Every file under ROOT, sorted, never descending into SKIP_DIRS: a
    skipped folder may be a build output another process is changing."""
    found = []
    for dirpath, dirnames, filenames in os.walk(ROOT):
        dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
        found.extend(Path(dirpath) / name for name in filenames)
    return sorted(found)


def walk(suffix: str):
    for p in tree_files():
        if p.name.endswith(suffix):
            yield p


FENCE = re.compile(r"^(```|~~~)")
INLINE_CODE = re.compile(r"`[^`]*`")
LINK = re.compile(r"!?\[(?:[^\]\\]|\\.)*\]\(([^)\s]+)(?:\s+\"[^\"]*\")?\)")
HEADING = re.compile(r"^(#{1,6})\s+(.*?)\s*#*\s*$")


def slugify(text: str) -> str:
    text = text.strip().lower().replace("`", "")
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    text = re.sub(r"[^\w\- ]", "", text)
    return text.replace(" ", "-")


_anchor_cache: dict[Path, set[str]] = {}


def anchors(md: Path) -> set[str]:
    if md in _anchor_cache:
        return _anchor_cache[md]
    found: set[str] = set()
    counts: dict[str, int] = {}
    in_fence = False
    for line in md.read_text(encoding="utf-8").splitlines():
        if FENCE.match(line.strip()):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        m = HEADING.match(line)
        if not m:
            continue
        base = slugify(m.group(2))
        n = counts.get(base, 0)
        found.add(base if n == 0 else f"{base}-{n}")
        counts[base] = n + 1
    _anchor_cache[md] = found
    return found


def check_links() -> None:
    for md in walk(".md"):
        in_fence = False
        for lineno, line in enumerate(md.read_text(encoding="utf-8").splitlines(), 1):
            if FENCE.match(line.strip()):
                in_fence = not in_fence
                continue
            if in_fence:
                continue
            for target in LINK.findall(INLINE_CODE.sub("", line)):
                if re.match(r"^[a-z][a-z0-9+.-]*:", target):  # http:, https:, mailto:
                    continue
                path_part, _, anchor = target.partition("#")
                dest = md if not path_part else (md.parent / path_part).resolve()
                where = f"{rel(md)}:{lineno}"
                if path_part and not inside(dest):
                    fail(f"{where}: link target {target} leaves the repository")
                    continue
                if not dest.exists():
                    fail(f"{where}: broken link target {target}")
                    continue
                if anchor:
                    if dest.is_dir() or dest.suffix != ".md":
                        fail(f"{where}: anchor on non-Markdown target {target}")
                    elif anchor not in anchors(dest):
                        fail(f"{where}: missing anchor #{anchor} in {rel(dest)}")


HTML_REF = re.compile(r'\b(?:href|src)="([^"]*)"')
HTML_ID = re.compile(r'\bid="([^"]+)"')
_id_cache: dict[Path, set[str]] = {}


def html_ids(page: Path) -> set[str]:
    if page not in _id_cache:
        text = page.read_text(encoding="utf-8")
        _id_cache[page] = set(HTML_ID.findall(text))
    return _id_cache[page]


def check_html_links() -> None:
    docs = ROOT / "docs"
    for page in walk(".html"):
        if docs not in page.parents:
            continue
        text = page.read_text(encoding="utf-8")
        for m in HTML_REF.finditer(text):
            target = html.unescape(m.group(1))
            # A URL, or a link the page's script builds.
            if (not target or "${" in target or target.startswith("$")
                    or re.match(r"^[a-z][a-z0-9+.-]*:", target)):
                continue
            where = f"{rel(page)}:{text.count(chr(10), 0, m.start()) + 1}"
            path_part, _, anchor = target.partition("#")
            path_part = path_part.split("?", 1)[0]
            dest = page if not path_part else (page.parent / path_part).resolve()
            if path_part and not inside(dest):
                fail(f"{where}: link target {target} leaves the repository")
            elif not dest.exists():
                fail(f"{where}: broken link target {target}")
            elif anchor and dest.suffix == ".md":
                if anchor not in anchors(dest):
                    fail(f"{where}: missing anchor #{anchor} in {rel(dest)}")
            elif anchor and dest.suffix == ".html":
                if anchor not in html_ids(dest):
                    fail(f"{where}: no id {anchor} in {rel(dest)}")


# A code sample in a page's markup: the command's line, then what it printed,
# up to the end of the code element, with the page's character references.
CONTRACT_SAMPLE = re.compile(r"\$ artidir contract \| head -(\d+)\n(.*?)</code>", re.S)


def check_cli_samples() -> None:
    golden = ROOT / "hosts" / "cli" / "testdata" / "golden" / "contract.md.snap"
    # An insta snapshot: its header between two `---` lines, then the output.
    body = golden.read_text(encoding="utf-8").split("---\n", 2)[2]
    docs = ROOT / "docs"
    found = 0
    for page in walk(".html"):
        if docs not in page.parents:
            continue
        text = page.read_text(encoding="utf-8")
        for m in CONTRACT_SAMPLE.finditer(text):
            found += 1
            shown = html.unescape(m.group(2)).rstrip("\n")
            want = "\n".join(body.splitlines()[: int(m.group(1))])
            if shown != want:
                where = f"{rel(page)}:{text.count(chr(10), 0, m.start()) + 1}"
                fail(f"{where}: the sample differs from the first {m.group(1)} lines of {rel(golden)}")
    if not found:
        fail("docs/site/tools.html: no sample of `artidir contract | head -N` to hold to the golden")


def check_decisions() -> None:
    text = (ROOT / "docs" / "decisions.md").read_text(encoding="utf-8")
    last = 0
    for number, title in re.findall(r"^## (?:(\d+)\. )?(.+)$", text, re.MULTILINE):
        if not number or int(number) <= last:
            fail(f"docs/decisions.md: '{title}' needs a number of its own, above {last}")
        else:
            last = int(number)


def check_json() -> None:
    fixtures = ROOT / "conformance" / "fixtures"
    for p in walk(".json"):
        if fixtures in p.parents:
            continue
        try:
            json.loads(p.read_text(encoding="utf-8"))
        except json.JSONDecodeError as exc:
            fail(f"{rel(p)}: invalid JSON: {exc}")


# The kinds of step a case has, by level: level A calls through a principal
# (spec/conformance.md §3); level C adds tool, list, and read steps, and its
# calls are the shell's (§3.2). A level B case runs a scripted guest instead
# (§3.1). The schema holds a step to one kind, but not to its level's.
STEP_KINDS = ("call", "act", "await", "tool", "list", "read")
LEVEL_STEPS = {"A": {"call", "act", "await"}, "C": {"call", "act", "tool", "list", "read"}}


@functools.cache
def jsonschema_package():
    """The optional `jsonschema` package, or None without it. CI validates
    every schema, so there its absence fails; a local run says once what it
    skipped."""
    try:
        import jsonschema  # type: ignore
    except ImportError:
        if os.environ.get("CI"):
            fail("jsonschema is not installed; CI validates spec/examples and cases")
        else:
            print("note: jsonschema not installed; skipped schema validation of spec/examples and cases")
        return None
    return jsonschema


def schema_validator(schema: str):
    """A validator for the JSON Schema at `schema`, a path from the root, or
    None without `jsonschema`."""
    package = jsonschema_package()
    if package is None:
        return None
    return package.Draft202012Validator(json.loads((ROOT / schema).read_text(encoding="utf-8")))


def check_cases() -> None:
    cases_dir = ROOT / "conformance" / "cases"
    validator = schema_validator("conformance/case.schema.json")
    seen: set[str] = set()
    for p in sorted(cases_dir.glob("*.json")):
        try:
            case = json.loads(p.read_text(encoding="utf-8"))
        except json.JSONDecodeError:
            continue  # reported by check_json
        if validator is not None:
            errs = list(validator.iter_errors(case))
            if errs:
                fail(f"{rel(p)}: does not fit conformance/case.schema.json: {errs[0].message}")
        if not isinstance(case, dict):
            continue  # the schema's to refuse
        # What the schema of one case cannot say. Each rule reads only what
        # has the type it needs, so a case the schema refuses, or one read
        # without it, is still checked as far as it goes.
        cid, level = case.get("id"), case.get("level")
        if isinstance(cid, str):
            if not p.name.startswith(cid + "-"):
                fail(f"{rel(p)}: id {cid!r} does not match the file name")
            if cid in seen:
                fail(f"{rel(p)}: duplicate id {cid}")
            seen.add(cid)
            if level != cid[:1]:
                fail(f"{rel(p)}: level {level} does not match id {cid}")
        fixture = case.get("fixture")
        if isinstance(fixture, str) and not (ROOT / "conformance" / "fixtures" / fixture).is_dir():
            fail(f"{rel(p)}: fixture {fixture!r} does not exist")
        spec = case.get("spec")
        for ref in spec if isinstance(spec, list) else []:
            if not isinstance(ref, str):
                continue
            path_part, _, anchor = ref.partition("#")
            dest = ROOT / path_part
            if not dest.exists():
                fail(f"{rel(p)}: cites missing {path_part}")
            elif anchor and anchor not in anchors(dest):
                fail(f"{rel(p)}: cites missing anchor {ref}")
        guest = case.get("guest")
        entry = guest.get("entry") if isinstance(guest, dict) else None
        if isinstance(entry, str) and not (ROOT / "conformance" / "guests" / entry).is_file():
            fail(f"{rel(p)}: guest entry {rel(ROOT / 'conformance' / 'guests' / entry)} does not exist")
        allowed, steps = LEVEL_STEPS.get(level), case.get("steps")
        if allowed is None or not isinstance(steps, list):
            continue  # level B has no steps, as the schema says
        for i, step in enumerate(steps):
            if not isinstance(step, dict):
                continue
            outside = [k for k in STEP_KINDS if k in step and k not in allowed]
            if outside:
                fail(f"{rel(p)}: step {i}: level {level} has no {' or '.join(outside)} step")
            if level == "C" and "call" in step and step.get("as") != "shell":
                principal = case.get("principal")
                beside = isinstance(principal, dict) and isinstance(principal.get("device"), dict)
                if step.get("as") != "device":
                    fail(f"{rel(p)}: step {i}: a level C call is the shell's or the device's")
                elif not beside:
                    fail(f"{rel(p)}: step {i}: a call as the device needs the principal's device")
            if level != "C" and step.get("as") == "device":
                fail(f"{rel(p)}: step {i}: only a level C call is made as the device")


def check_api_table() -> None:
    table = json.loads((ROOT / "spec" / "schemas" / "api.v1.json").read_text(encoding="utf-8"))
    prose = (ROOT / "spec" / "api.md").read_text(encoding="utf-8")
    in_prose = set(re.findall(r"^\| `([a-z]+\.[a-zA-Z]+)` \|", prose, re.M))
    in_json = set(table["methods"].keys()) | set(table["notifications"].keys())
    for m in sorted(in_json - in_prose):
        fail(f"spec/api.md: {m} is in api.v1.json but not in the method or notification tables")
    for m in sorted(in_prose - in_json):
        fail(f"spec/schemas/api.v1.json: method {m} is in spec/api.md but not in the JSON table")
    prose_errors = set(re.findall(r"^\| -?\d+ \| `([a-z_]+)` \|", prose, re.M))
    for reason in sorted(set(table["errors"].keys()) ^ prose_errors):
        fail(f"error reason {reason} differs between spec/api.md §5 and api.v1.json")


RUN_ROW = re.compile(r"^\| `(invalid-[^`]+\.json)` \|.*\| (schema|prose) \|$")


def table_examples(name: str) -> tuple[list[Path], list[Path], dict[str, str]]:
    """The examples in spec/examples/<name>, and what refuses each invalid
    one, by the table of its README.md: the schema, or the prose alone."""
    folder = ROOT / "spec" / "examples" / name
    valid = sorted(folder.glob("valid-*.json"))
    invalid = sorted(folder.glob("invalid-*.json"))
    if not valid or not invalid:
        fail(f"spec/examples/{name} needs at least one valid-* and one invalid-* file")
    refused: dict[str, str] = {}
    for line in (folder / "README.md").read_text(encoding="utf-8").splitlines():
        m = RUN_ROW.match(line)
        if m:
            refused[m.group(1)] = m.group(2)
    for p in invalid:
        if p.name not in refused:
            fail(f"{rel(p)}: needs a row in spec/examples/{name}/README.md saying what refuses it")
    for missing in sorted(set(refused) - {p.name for p in invalid}):
        fail(f"spec/examples/{name}/README.md: names {missing}, which is not there")
    return valid, invalid, refused


def check_table_examples(valid: list[Path], invalid: list[Path], refused: dict[str, str], validator_for) -> None:
    """Holds each example to the schema `validator_for` gives for it: a
    valid one passes, and an invalid one is refused by what its row says."""
    for p in valid:
        errs = list(validator_for(p).iter_errors(json.loads(p.read_text(encoding="utf-8"))))
        if errs:
            fail(f"{rel(p)}: expected valid, got {errs[0].message}")
    for p in invalid:
        accepted = validator_for(p).is_valid(json.loads(p.read_text(encoding="utf-8")))
        if refused.get(p.name) == "schema" and accepted:
            fail(f"{rel(p)}: expected the schema to reject it")
        if refused.get(p.name) == "prose" and not accepted:
            fail(f"{rel(p)}: the schema rejects it; its row says only the prose does")


# The shapes of spec/format.md §3.5: the second word of an example's name.
SHAPES = ("outbox", "receipts", "waiting")


def shape_of(p: Path) -> str | None:
    parts = p.name.split("-")
    return parts[1].removesuffix(".json") if len(parts) > 1 and parts[1].removesuffix(".json") in SHAPES else None


def check_examples() -> None:
    ex = ROOT / "spec" / "examples"
    valid = sorted(ex.glob("valid-*.json"))
    invalid = sorted(ex.glob("invalid-*.json"))
    if not valid or not invalid:
        fail("spec/examples needs at least one valid-* and one invalid-* file")
    run_valid, run_invalid, refused = table_examples("runs")
    shape_valid, shape_invalid, shape_refused = table_examples("shapes")
    for p in shape_valid + shape_invalid:
        if shape_of(p) is None:
            fail(f"{rel(p)}: the second word of its name must be one of {', '.join(SHAPES)}")
    for shape in SHAPES:
        if not any(shape_of(p) == shape for p in shape_valid) or not any(shape_of(p) == shape for p in shape_invalid):
            fail(f"spec/examples/shapes needs a valid-{shape}-* and an invalid-{shape}-* file")
    for p in valid:
        try:
            doc = json.loads(p.read_text(encoding="utf-8"))
        except json.JSONDecodeError:
            continue
        if doc.get("arti") != 2:
            fail(f"{rel(p)}: a valid example must declare arti 2")
    validator = schema_validator("spec/schemas/arti.v2.schema.json")
    run_validator = schema_validator("spec/schemas/run.v1.schema.json")
    if validator is None or run_validator is None:
        return
    for p in valid:
        errs = list(validator.iter_errors(json.loads(p.read_text(encoding="utf-8"))))
        if errs:
            fail(f"{rel(p)}: expected valid, got {errs[0].message}")
    for p in invalid:
        if validator.is_valid(json.loads(p.read_text(encoding="utf-8"))):
            fail(f"{rel(p)}: expected the schema to reject it")
    check_table_examples(run_valid, run_invalid, refused, lambda _: run_validator)
    shape_validators = {shape: schema_validator(f"spec/schemas/{shape}.v1.schema.json") for shape in SHAPES}
    check_table_examples(
        [p for p in shape_valid if shape_of(p)],
        [p for p in shape_invalid if shape_of(p)],
        shape_refused,
        lambda p: shape_validators[shape_of(p)],
    )


MACHINE_PATH = re.compile(r"(/Users/[A-Za-z0-9._-]+|/home/[A-Za-z0-9._-]+|[A-Za-z]:\\Users\\)")
TEXT_SUFFIXES = {".md", ".json", ".py", ".sh", ".rs", ".swift", ".ts", ".tsx", ".js", ".mjs", ".css", ".html",
                 ".svg", ".yml", ".yaml", ".toml", ".plist", ".txt", ".csv", ".snap"}


LIMIT_VALUE = re.compile(r"[\d,.]+(?: [KMG]iB)?")


def check_site_limits() -> None:
    """Each `<td><code>Name</code> / <code>Other</code></td><td class="num">`
    row of the tools page: each value, by its number and unit, is the one
    spec/limits.md gives that name. So is a value any page of the site marks
    with its limit's name."""
    table = (ROOT / "spec" / "limits.md").read_text(encoding="utf-8")
    spec = {}
    for name, value in re.findall(r"^\| `(\w+)` \| ([^|]+) \|", table, re.M):
        found = LIMIT_VALUE.match(value.strip())
        if found:
            spec[name] = found.group(0)
    page = ROOT / "docs" / "site" / "tools.html"
    row = re.compile(r"<tr><td>((?:<code>\w+</code>(?: / )?)+)</td><td class=\"num\">([^<]+)</td>")
    rows = row.findall(page.read_text(encoding="utf-8"))
    if not rows:
        fail(f"{rel(page)}: no row of limits to hold to spec/limits.md")
    for names, values in rows:
        shown = [v.strip() for v in values.split(" / ")]
        for name, value in zip(re.findall(r"<code>(\w+)</code>", names), shown):
            found = LIMIT_VALUE.match(value)
            if name not in spec:
                fail(f"{rel(page)}: {name} is not in spec/limits.md")
            elif not found or found.group(0) != spec[name]:
                fail(f"{rel(page)}: {name} shows {value!r}; spec/limits.md gives {spec[name]!r}")
    # A limit in a sentence or a table of another page: <span data-limit="Name">value</span>.
    marked = re.compile(r'data-limit="(\w+)">([^<]*)<')
    for other in sorted((ROOT / "docs" / "site").glob("*.html")):
        for name, value in marked.findall(other.read_text(encoding="utf-8")):
            if name not in spec:
                fail(f"{rel(other)}: {name} is not in spec/limits.md")
            elif value.strip() != spec[name]:
                fail(f"{rel(other)}: {name} shows {value.strip()!r}; spec/limits.md gives {spec[name]!r}")


# The file that names milestones by its nature: this check, in its pattern
# and its examples.
EXEMPT = {"script/docs_check.py"}
# A milestone, such as M10 or M13.6; not a chip (Apple M4) or an SVG path's
# move (M12 2).
MILESTONE = re.compile(r"(?<!Apple )\bM\d{1,2}(?:\.\d+)?\b(?![ ,-]?\.?\d)")


def check_milestones() -> None:
    for p in tree_files():
        r = rel(p)
        if not p.is_file() or p.suffix not in TEXT_SUFFIXES or r in EXEMPT:
            continue
        for lineno, line in enumerate(p.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
            for m in MILESTONE.finditer(line):
                fail(f"{r}:{lineno}: names milestone {m.group(0)}, and ROADMAP.md has no milestones")


def check_portability() -> None:
    this = Path(__file__).resolve()
    for p in tree_files():
        if not p.is_file() or p.suffix not in TEXT_SUFFIXES or p.resolve() == this:
            continue
        for lineno, line in enumerate(p.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
            if MACHINE_PATH.search(line):
                fail(f"{rel(p)}:{lineno}: machine-specific absolute path")


# A script named by its path: script/verify.sh, alone or after a folder.
SCRIPT = re.compile(r"\bscript/([\w.-]+)")


def check_scripts() -> None:
    held = {p.name for p in (ROOT / "script").iterdir()}
    for p in tree_files():
        if not p.is_file() or p.suffix not in TEXT_SUFFIXES:
            continue
        for lineno, line in enumerate(p.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
            for m in SCRIPT.finditer(line):
                name = m.group(1).rstrip(".")
                if name not in held:
                    fail(f"{rel(p)}:{lineno}: names script/{name}, which script/ does not hold")


def check_site_builds() -> None:
    with tempfile.TemporaryDirectory() as scratch:
        build = subprocess.run(
            [sys.executable, str(ROOT / "script" / "site.py"), "--out", os.path.join(scratch, "site")],
            capture_output=True, text=True, check=False)
    if build.returncode != 0:
        fail("script/site.py does not build the site: " + (build.stderr.strip() or "no message"))


def main() -> int:
    for check in (check_links, check_html_links, check_cli_samples, check_decisions, check_json,
                  check_cases, check_api_table, check_examples, check_site_limits,
                  check_milestones, check_portability, check_scripts, check_site_builds):
        check()
    if errors:
        for e in errors:
            print(f"error: {e}")
        print(f"docs_check: {len(errors)} problem(s)")
        return 1
    print("docs_check: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
