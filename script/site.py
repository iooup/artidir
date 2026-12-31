#!/usr/bin/env python3
"""Builds the documentation site for publishing at https://artidir.com.

docs/site holds the pages as they are read in this repository: index.html is
the page the domain opens on, and docs.html starts the guide. The public copy
differs in these ways:

- What stands between <!-- dev --> and <!-- /dev --> is left out: what
  serves whoever reads a page in the repository and not the site's
  reader, such as building from source.
- A link into the repository leads to the site's own copy when the site
  serves that file (the contract, the skill, the specification, a
  schema), and otherwise to its file in the public repository (--repo).
  Without --repo the link becomes its text.
- The JSON Schemas are served at the paths their $id names
  (https://artidir.com/schemas/..., /conformance/case.schema.json), and
  _headers gives Cloudflare, which serves the folder, the site's security
  headers and the type and charset of what is not a page; _redirects
  sends the address of a page the site no longer has to the page that
  holds what it said, and <name>-en to <name>; .assetsignore keeps the
  build's own marker out of what is uploaded.
- English is the site's first language. Each page has a table of its words
  beside it, <name>.en.json, and is written in English at its own
  address: the Arabic page with each run of its words replaced from the
  table. Its Arabic is ar.html for index.html and <name>-ar.html for any
  other.
  common.en.json holds the words that more than one page has, and those
  of the scripts, of the workspace they draw, and of its app of prices,
  each of which is written in English beside its Arabic. The apps on
  artivaults' page have tables of their own, in docs/site/vaults/en/apps.
  The build fails when a page has no table, when a page or a script has
  words the tables do not translate, or when a table translates words that
  are no longer there. Each of the two pages links to the other, and in a
  page in Arabic a link to a page of the site leads to its Arabic.
- Each page names its address on the site, without the extension, as the
  host serves it, and carries the tags a shared link is drawn from: its
  own title and description, and the site's picture, assets/share-en.jpg,
  or assets/share.jpg for a page in Arabic. A page and its Arabic name
  each other as the same page in another language.
- llms.txt at the root lists, for agents, each served as Markdown: the
  guide an agent reads to explain artidir to a person and set it up with
  them (/agent-guide.md, from docs/agent-guide.md), then what an app is
  written against: the authoring contract (/contract.md, from the CLI's
  golden), the artidir skill (/skill/), and the specification (/spec/). Of the skill and the specification it serves the files their
  first file names, and those they name. A link in them follows the
  pages' rule: to a file served here, to the public repository, or text.
- Each app of examples/apps is served twice: apps/<name>.zip, its folder,
  and apps/<name>.json, what a page runs it from (assets/space.js): its
  page as a guest's document, with the policy and the client the core puts
  ahead of one, its files, and those of a folder it asks for and suggests
  in examples/. The app of prices (docs/site/prices) is served the second
  way alone. The build fails when a page runs, or names
  the ZIP of, an app that is not there.
- Two apps are served in Arabic too, for the Arabic pages, with their words
  from docs/site/<name>.ar.json: apps/track-notes-ar.json, with its sample
  from docs/site/track-notes.sample.ar.json, and apps/artivaults-ar.json,
  with the sample it ships. As the first page
  opens it, without a sample, it is apps/journal.json and
  apps/journal-en.json.
- apps/vaults.json, in Arabic, and apps/vaults-en.json hold what the page
  of artivaults shows the app over: the folders of notes, the screens and
  the pages agents made of them, from docs/site/vaults, and the app's page
  in that language, changed to open on the screen vaults/first.json names.
  The build fails when one of them names a note its folder does not have.
- assets/workspace.js, the workspace every drawn screen shows, gets what
  the repository holds: the apps with their names and colors, the files
  their icons speak from, and the notes of examples/notes.

    python3 script/site.py [--repo https://github.com/<owner>/artidir] [--out <folder>]

The output, target/site by default, is replaced on each run; a folder is
replaced only when an earlier run made it. Nothing is fetched or uploaded:
deploying it is the maintainer's step.
"""

import argparse
import base64
import datetime
import json
import os
import re
import shutil
import sys
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SITE = os.path.join(ROOT, "docs", "site")
MARKER = ".artidir-site"
SITE_URL = "https://artidir.com"
SCHEMA_BASE = SITE_URL + "/"
DEV_BLOCK = re.compile(r"<!-- dev -->.*?<!-- /dev -->", re.S)
# A link element whose target leaves docs/site, its quotes escaped or not,
# as a page's script would write them.
LINK = re.compile(r'<a\b([^>]*?)\bhref=(\\?["\'])(\.\./[^"\'\\]*)\2([^>]*)>(.*?)</a>', re.S)
# A quoted path in a script, such as a button's target in a table of data.
BARE = re.compile(r'(["\'])(\.\./[^"\'\\\s]*)\1')
# A Markdown link. Code can look like one, so a target counts only when it
# names a file in the repository (`named`).
MD_LINK = re.compile(r"\[([^\]]*)\]\(([^)\s]+)\)")
SPEC = "spec"
SKILL = os.path.join(".agents", "skills", "artidir")
AGENT_GUIDE = os.path.join("docs", "agent-guide.md")
CONTRACT = os.path.join("hosts", "cli", "testdata", "golden", "contract.md.snap")
CONTRACT_HEAD = "<!-- artidir contract:"
# What a shared link is drawn from: each page's own title and description,
# and a picture of the first page's first screen, 1200 by 630, in its language.
TITLE = re.compile(r"<title>([^<]+)</title>")
DESCRIPTION = re.compile(r'<meta name="description" content="([^"]+)">')
SHARE_IMAGE = "assets/share.jpg"
# The two languages of a page: the table of its words in English, which sits
# beside the Arabic page it translates, the place in the page where each
# language links to the other, and the picture its English shows when shared.
FIRST = "index.html"
WORDS = ".en.json"
COMMON = "common" + WORDS
SHARE_IMAGE_EN = "assets/share-en.jpg"
LANGUAGE = "<!-- language -->"
# One link that shows both languages, the page's own marked. It leads to the
# other, and says so in that language to a screen reader.
TO_ENGLISH = '<a class="lang" href="%s" lang="en" hreflang="en" dir="ltr" aria-label="English">EN<i>/</i><b>AR</b></a>'
TO_ARABIC = '<a class="lang" href="%s" lang="ar" hreflang="ar" dir="ltr" aria-label="العربية"><b>EN</b><i>/</i>AR</a>'
ARABIC = re.compile(r"[\u0600-\u06FF]")
# The page's own parts say their language and direction; text of a
# workspace inside a drawn window keeps its own.
PAGE_IS_ARABIC = '<html lang="ar" dir="rtl">'
PAGE_IS_ENGLISH = '<html lang="en" dir="ltr">'
# The site's mark is the app icon's (docs/site/README.md): its square's two colors and
# the snail's white as it thins, each once in mark.svg.
MARK_COLORS = ("#1C1B50", "#0A0A26", "#FFFFFF", "#FBFBFF", "#F1F2FF", "#E7E9FF", "#E3E6FF")
# Pages the site no longer has, each with the page that holds what it said.
# A shared link to the old address still lands on a page.
REDIRECTS = (
    ("use-cases", "agents"), ("tour", "index"), ("tour-en", "index"), ("what-is-artidir", "docs"),
    ("architecture", "safety"), ("examples", "write-app"), ("phone", "iphone"),
)

# The apps the site runs and serves, and what a guest's document starts
# with (spec/rendering.md section 2), here for a page that is only shown.
EXAMPLES = "examples"
APPS = os.path.join(EXAMPLES, "apps")
GUEST_POLICY = re.compile(r"^ *default-src 'none';\n(?: +[a-z-]+-(?:src|uri|action) .*\n)+", re.M)
RUN_APP = re.compile(r'\bdata-id="([^"]*)"')
PRICES = os.path.join("docs", "site", "prices")
VAULTS = os.path.join("docs", "site", "vaults")
TRACK_NOTES = "track-notes"
ARTIVAULTS = "artivaults"
# The words of an app in Arabic, for the Arabic pages that run it.
ARABIC_WORDS = os.path.join("docs", "site", "%s.ar.json")
ARABIC_SAMPLE = os.path.join("docs", "site", TRACK_NOTES + ".sample.ar.json")
# Where the page of artivaults has the app open a screen of the folder, once it has read them.
ARTIVAULTS_STARTS = """    Promise.all([loadBoards(), loadSettings()]).then(loadScreens);
"""
OPENED_ON = """    const screensRead = Promise.all([loadBoards(), loadSettings()]).then(loadScreens);
"""
ARTIVAULTS_LOADS = """    show("home");
    load();
  }
  start();
"""
THEN_OPENS = """    show("home");
    await Promise.all([screensRead, load()]);
    if (view === "home" && screens.has("{{first}}")) go({ view: "screen", file: "{{first}}" });
  }
  start();
"""
WORKSPACE = "workspace.js"
APP_ZIP = re.compile(re.escape(SITE_URL) + r"/apps/([\w-]+)\.zip")

LLMS_HEAD = """# artidir

> artidir is a local runtime for what AI agents make: an app is a folder with app.html, its data is ordinary files under data/, a save through artidir is guarded by the revision it read and checked against the app's schema where it has one, history keeps what such a save replaced, and an agent sees only what the user shows it. A macOS app, a command-line tool, and an MCP server are hosts of one core.

The site's pages are in English, and in Arabic. The files below are in English, as Markdown: a guide for an agent that helps a person with artidir, then the sources the pages are written from. Where a page or the guide differs from the specification, the specification holds.
"""

HEADERS = """/*
  X-Content-Type-Options: nosniff
  X-Frame-Options: DENY
  Referrer-Policy: strict-origin-when-cross-origin
  Permissions-Policy: camera=(), microphone=(), geolocation=()
  Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src https://fonts.gstatic.com; img-src 'self' data:; connect-src 'self'; frame-src 'none'; object-src 'none'; base-uri 'self'; form-action 'none'; frame-ancestors 'none'

/schemas/*
  Access-Control-Allow-Origin: *
  Content-Type: application/schema+json; charset=utf-8

/conformance/*
  Access-Control-Allow-Origin: *
  Content-Type: application/schema+json; charset=utf-8

/llms.txt
  Content-Type: text/plain; charset=utf-8

/agent-guide.md
  Content-Type: text/markdown; charset=utf-8

/contract.md
  Content-Type: text/markdown; charset=utf-8

/spec/*
  Content-Type: text/markdown; charset=utf-8

/skill/*
  Content-Type: text/markdown; charset=utf-8
"""


def fail(message):
    sys.stderr.write("site: %s\n" % message)
    sys.exit(1)


def repo_path(relative):
    """The repository path a link from docs/site names, and its fragment."""
    target, _, fragment = relative.partition("#")
    path = os.path.normpath(os.path.join("docs", "site", target))
    if path.startswith("..") or os.path.isabs(path):
        fail("%s leaves the repository" % relative)
    if not os.path.exists(os.path.join(ROOT, path)):
        fail("%s names %s, which is not in the repository" % (relative, path))
    return path, ("#" + fragment if fragment else "")


def repo_url(path, fragment, repo):
    """A repository path's place in the public repository, or None when there is none yet."""
    if not repo:
        return None
    kind = "tree" if os.path.isdir(os.path.join(ROOT, path)) else "blob"
    return "%s/%s/main/%s%s" % (repo, kind, path.replace(os.sep, "/"), fragment)


def public_url(relative, repo, served):
    """The link's public target: the site's copy of the file when it serves
    one, which a page at the root reaches by its path, else its place in
    the public repository, or None when it has neither."""
    path, fragment = repo_path(relative)
    if path in served:
        return served[path].replace(os.sep, "/") + fragment
    return repo_url(path, fragment, repo)


def check_marks():
    """The site draws the app icon's mark in the icon's colors: mark.svg,
    which every page's tab and bar show."""
    mark = read(os.path.join("docs", "site", "assets", "mark.svg"))
    for color in MARK_COLORS:
        if mark.count('stop-color="%s"' % color) != 1:
            fail("docs/site/assets/mark.svg: the icon's color %s is not there once" % color)


def beside(name, language):
    """The name that says a page's language: ar.html for the first page in
    Arabic, and <name>-ar.html for any other."""
    return language + ".html" if name == FIRST else "%s-%s.html" % (name[:-len(".html")], language)


def words_of(name):
    """The table of a page's words in English, beside the page."""
    return os.path.join("docs", "site", name[:-len(".html")] + WORDS)


class Common:
    """common.en.json: the words that more than one page has, and those of
    the scripts and of what they draw."""

    def __init__(self):
        self.table = json.loads(read(os.path.join("docs", "site", COMMON)))
        self.used = set()

    def check(self):
        for words in self.table["keep"] + [pair[0] for pair in self.table["pairs"]]:
            if words not in self.used:
                fail("docs/site/%s has words nothing in English has: %s" % (COMMON, words[:80]))


def translated(text, source, common, table=None, words_file="docs/site/" + COMMON):
    """Text in English: each run of words the tables name, longest first so
    a label never cuts into a sentence. What a table keeps stays as it is."""
    own = table or {"keep": [], "pairs": []}
    kept = [(words, None) for words in own["keep"] + common.table["keep"]]
    runs = sorted(kept, key=lambda pair: len(pair[0]), reverse=True) + sorted(
        [tuple(pair) for pair in own["pairs"] + common.table["pairs"]], key=lambda pair: len(pair[0]), reverse=True)
    mine = set(own["keep"]) | {pair[0] for pair in own["pairs"]}
    for index, (words, said) in enumerate(runs):
        if words in text:
            common.used.add(words)
            text = text.replace(words, "\x00%d\x00" % index if said is None else said)
        elif words in mine:
            fail("%s translates words the page no longer has: %s" % (words_file, words[:80]))
    left = ARABIC.search(text)
    if left:
        line = text.count("\n", 0, left.start()) + 1
        fail("%s, near line %d, has words %s does not translate: %s" % (
            source, line, words_file, " ".join(text[max(0, left.start() - 30):left.start() + 90].split())))
    return re.sub("\x00(\\d+)\x00", lambda m: runs[int(m.group(1))][0], text)


def english(text, name, common, scripts):
    """A page in English: its words, then its language and direction, and
    its scripts."""
    source, words_file = "docs/site/" + name, words_of(name)
    text = translated(text, source, common, json.loads(read(words_file)), words_file)
    if PAGE_IS_ARABIC not in text:
        fail("%s no longer says its language as %s" % (source, PAGE_IS_ARABIC))
    text = text.replace(PAGE_IS_ARABIC, PAGE_IS_ENGLISH)
    for script, said in scripts.items():
        text = text.replace('src="assets/%s"' % script, 'src="assets/%s"' % said)
    return text


def arabic(text, in_arabic):
    """A page in Arabic: its links to the site's pages lead to their Arabic."""
    for page_name, said in in_arabic.items():
        text = re.sub(r'(href=\\?["\'])%s(?=[#"\'\\])' % re.escape(page_name), lambda m: m.group(1) + said, text)
    return text


def share(text, name, in_arabic):
    """The page with its address on the site and its share tags, after its
    description. The host serves tools.html at /tools, and index.html at /."""
    title, description = TITLE.search(text), DESCRIPTION.search(text)
    if not title or not description:
        fail("%s: a shared link needs its <title> and its description" % name)
    if 'rel="canonical"' in text or 'property="og:' in text:
        fail("%s: the build writes the canonical address and the og: tags" % name)
    def address(page):
        return SITE_URL + "/" + ("" if page == FIRST else page[:-len(".html")])

    url = address(name)
    said = title.group(1).replace('"', "&quot;")
    tags = ['<link rel="canonical" href="%s">' % url]
    is_english = name in in_arabic
    for written, said_in_arabic in in_arabic.items():
        if name in (written, said_in_arabic):
            tags += [
                '<link rel="alternate" hreflang="en" href="%s">' % address(written),
                '<link rel="alternate" hreflang="ar" href="%s">' % address(said_in_arabic),
                '<link rel="alternate" hreflang="x-default" href="%s">' % address(written),
            ]
    picture = SHARE_IMAGE_EN if is_english else SHARE_IMAGE
    tags += [
        '<meta property="og:type" content="website">',
        '<meta property="og:site_name" content="artidir">',
        '<meta property="og:locale" content="%s">' % ("en_US" if is_english else "ar_AR"),
        '<meta property="og:url" content="%s">' % url,
        '<meta property="og:title" content="%s">' % said,
        '<meta property="og:description" content="%s">' % description.group(1),
        '<meta property="og:image" content="%s/%s">' % (SITE_URL, picture),
        '<meta property="og:image:width" content="1200">',
        '<meta property="og:image:height" content="630">',
        '<meta name="twitter:card" content="summary_large_image">',
    ]
    return text[:description.end()] + "\n" + "\n".join(tags) + text[description.end():]


def redirects(pages, in_arabic):
    """_redirects: each old page's address, with and without its extension,
    to the page that took its place, which must be one the site has. The
    English of a page was at <name>-en, and the first page's at /en."""
    lines = []
    for old, new in REDIRECTS + tuple((beside(name, "en")[:-len(".html")], name[:-len(".html")]) for name in in_arabic):
        if old + ".html" in pages:
            fail("docs/site/%s.html is back, and _redirects would send its address to /%s" % (old, new))
        if new + ".html" not in pages:
            fail("_redirects sends /%s to /%s, a page the site does not have" % (old, new))
        place = "" if new + ".html" == FIRST else new
        lines += ["/%s /%s 301" % (old, place), "/%s.html /%s 301" % (old, place)]
    return "\n".join(lines) + "\n"


def page(text, name, repo, served, in_arabic):
    opens, closes = text.count("<!-- dev -->"), text.count("<!-- /dev -->")
    if opens != closes:
        fail("%s: %d <!-- dev --> and %d <!-- /dev -->" % (name, opens, closes))
    text = DEV_BLOCK.sub("", text)
    if "<!-- dev -->" in text or "<!-- /dev -->" in text:
        fail("%s: a dev block is nested or unclosed" % name)

    def link(match):
        before, quote, target, after, label = match.groups()
        url = public_url(target, repo, served)
        if url is None:
            return label
        return "<a%shref=%s%s%s%s>%s</a>" % (before, quote, url, quote, after, label)

    text = LINK.sub(link, text)

    def bare(match):
        # A quoted path is a link only when it names a file here; otherwise
        # it is content, such as a path an example refuses.
        quote, target = match.groups()
        path = os.path.normpath(os.path.join("docs", "site", target.partition("#")[0]))
        if path.startswith("..") or not os.path.exists(os.path.join(ROOT, path)):
            return match.group(0)
        url = public_url(target, repo, served)
        return quote + (url or "") + quote

    text = BARE.sub(bare, text)
    # The site's own address, such as an app's ZIP, is a path on it.
    text = text.replace('href="%s/' % SITE_URL, 'href="')
    left = re.findall(r'href=\\?["\']\.\./', text)
    if left:
        fail("%s: %d links into the repository were not rewritten" % (name, len(left)))
    return share(text, name, in_arabic)


def schemas(out):
    """Each schema whose $id is under artidir.com, at that path."""
    sources = [os.path.join(ROOT, "conformance", "case.schema.json")]
    folder = os.path.join(ROOT, "spec", "schemas")
    sources += [os.path.join(folder, n) for n in sorted(os.listdir(folder)) if n.endswith(".json")]
    served = {}
    for source in sources:
        with open(source, encoding="utf-8") as handle:
            ident = json.load(handle).get("$id", "")
        if not ident.startswith(SCHEMA_BASE):
            continue
        path = os.path.normpath(ident[len(SCHEMA_BASE):])
        if path.startswith("..") or os.path.isabs(path):
            fail("%s: $id %s leaves the site" % (source, ident))
        os.makedirs(os.path.dirname(os.path.join(out, path)), exist_ok=True)
        shutil.copyfile(source, os.path.join(out, path))
        served[os.path.relpath(source, ROOT)] = path
    return served


def read(path):
    with open(os.path.join(ROOT, path), encoding="utf-8") as handle:
        return handle.read()


def named(folder, target):
    """The repository path a Markdown link in `folder` names, or None when
    it names no file here: another site, a place on the same page, or code."""
    path = target.partition("#")[0]
    if not path or os.path.isabs(path) or re.match(r"[A-Za-z][A-Za-z0-9+.-]*:", target):
        return None
    resolved = os.path.normpath(os.path.join(folder, path))
    if resolved.startswith("..") or not os.path.exists(os.path.join(ROOT, resolved)):
        return None
    return resolved


def reachable(start, within):
    """`start` and the Markdown files it names inside the folder `within`,
    and those they name, in the order they are named. A file nothing names
    is not served, so a draft another session keeps there stays here."""
    found, queue = [], [start]
    while queue:
        path = queue.pop(0)
        if path in found:
            continue
        found.append(path)
        for _, target in MD_LINK.findall(read(path)):
            there = named(os.path.dirname(path), target)
            if (there and there.endswith(".md") and there.startswith(within + os.sep)
                    and os.path.isfile(os.path.join(ROOT, there))):
                queue.append(there)
    return found


def guest(page):
    """An app's page as the site's figure runs it: the policy, the tokens,
    and the client go ahead of every byte of the app, as the core puts them."""
    policy = GUEST_POLICY.search(read(os.path.join(SPEC, "rendering.md")))
    if not policy:
        fail("spec/rendering.md no longer shows a guest's policy")
    policy = " ".join(re.sub(r" {2,}\(.*\)", "", line).strip() for line in policy.group(0).splitlines())
    client = read(os.path.join("kit", "dist", "artidir-client.js")).rstrip()
    ahead = '<meta http-equiv="Content-Security-Policy" content="%s"><style>%s</style><script>%s(%s);</script>' % (
        policy, read(os.path.join("kit", "tokens.css")), client, json.dumps({"host": "desktop", "bridge": 2}))
    doctype = re.match(r"\s*<!doctype[^>]*>", page, re.I)
    start = doctype.end() if doctype else 0
    return page[:start] + ahead + page[start:]


def folder_files(folder):
    """The bytes of each file in a folder of the repository, by its path in
    it. A hidden one, such as the Finder's, is no part of an app."""
    found = {}
    for place, folders, names in os.walk(os.path.join(ROOT, folder)):
        folders[:] = sorted(n for n in folders if not n.startswith("."))
        for name in sorted(n for n in names if not n.startswith(".")):
            path = os.path.join(place, name)
            with open(path, "rb") as handle:
                found[os.path.relpath(path, os.path.join(ROOT, folder)).replace(os.sep, "/")] = handle.read()
    return found


def as_json(files):
    """Files as the page's figure takes them: text as itself, and one that is
    not text, such as a picture, as {"base64": …}."""
    def one(held):
        try:
            return held.decode("utf-8")
        except UnicodeDecodeError:
            return {"base64": base64.b64encode(held).decode("ascii")}
    return {path: one(held) for path, held in files.items()}


def bundle(out, name, files, folders=None):
    """apps/<name>.json: an app as a page runs it."""
    with open(os.path.join(out, "apps", name + ".json"), "w", encoding="utf-8") as handle:
        json.dump({"html": guest(files["app.html"].decode("utf-8")), "files": as_json({path: held for path, held in files.items() if path != "app.html"}), "folders": folders or {}}, handle, ensure_ascii=False)


def apps(out, pages):
    """Writes apps/<name>.zip and apps/<name>.json for each example app, and
    the second alone for the app of prices."""
    os.makedirs(os.path.join(out, "apps"))
    names = sorted(n for n in os.listdir(os.path.join(ROOT, APPS)) if not n.startswith("."))
    for name in names:
        files = folder_files(os.path.join(APPS, name))
        with zipfile.ZipFile(os.path.join(out, "apps", name + ".zip"), "w", zipfile.ZIP_DEFLATED) as packed:
            for path in sorted(files):
                # One date for every file, so the same app is the same ZIP.
                entry = zipfile.ZipInfo("%s/%s" % (name, path), (2026, 1, 1, 0, 0, 0))
                entry.compress_type, entry.external_attr = zipfile.ZIP_DEFLATED, 0o644 << 16
                packed.writestr(entry, files[path])
        folders = {}
        for asked, about in json.loads(files["arti.json"]).get("folders", {}).items():
            place = about.get("suggest", "").partition("main:")[2]
            if place and os.path.isdir(os.path.join(ROOT, EXAMPLES, place)):
                folders[asked] = {"name": os.path.basename(place), "files": as_json(folder_files(os.path.join(EXAMPLES, place)))}
        bundle(out, name, files, folders)
        if name == ARTIVAULTS:
            bundle(out, name + "-ar", {**files, "app.html": in_arabic_words(name).encode("utf-8")}, folders)
    bundle(out, "prices", folder_files(PRICES))
    journal(out)
    for page_name in pages:
        text = read(os.path.join("docs", "site", page_name))
        for name in RUN_APP.findall(text):
            if name not in names:
                fail("docs/site/%s runs the app %s, which examples/apps does not hold" % (page_name, name))
        for name in APP_ZIP.findall(text):
            if name not in names:
                fail("docs/site/%s names the ZIP of %s, which examples/apps does not hold" % (page_name, name))
    return names


def in_arabic_words(name):
    """The page of an example app with its words replaced from <name>.ar.json,
    each found as many times as the table says, so a change to the app stops
    the build until the table follows. The table's style goes after the
    page's own."""
    words_file = ARABIC_WORDS % name
    text, table = read(os.path.join(APPS, name, "app.html")), json.loads(read(words_file))
    for words, said, *times in table["pairs"]:
        found, asked = text.count(words), times[0] if times else 1
        if found != asked:
            fail("%s: the page of %s has these words %d times, not %d: %s" % (words_file, name, found, asked, " ".join(words[:80].split())))
        text = text.replace(words, said)
    if text.count("</head>") != 1:
        fail("the page of %s does not end its head once" % name)
    return text.replace("</head>", "<style>\n%s\n</style>\n</head>" % "\n".join(table["style"]))


def journal(out):
    """apps/journal.json and apps/journal-en.json: Track Notes as the first
    page opens it, in Arabic and in English, without its sample, since the
    page writes the days. And apps/track-notes-ar.json, with a sample in
    Arabic, for the other Arabic pages."""
    whole = folder_files(os.path.join(APPS, TRACK_NOTES))
    files = {path: held for path, held in whole.items() if not path.startswith("data/")}
    bundle(out, "journal-en", files)
    files["app.html"] = in_arabic_words(TRACK_NOTES).encode("utf-8")
    bundle(out, "journal", files)
    sample = {path: (json.dumps(held, ensure_ascii=False, indent=2) + "\n").encode("utf-8") for path, held in json.loads(read(ARABIC_SAMPLE)).items()}
    bundle(out, TRACK_NOTES + "-ar", {**whole, **files, **sample})


def workspace(names):
    """assets/workspace.js, and after it what the repository holds of that
    workspace: its apps, their icons' files, the app of prices, and notes."""
    prices = as_json(folder_files(PRICES))
    held, files = [], {"apps/prices/" + path: text for path, text in prices.items()}
    for name in names + ["prices"]:
        manifest = json.loads(prices["arti.json"] if name == "prices" else read(os.path.join(APPS, name, "arti.json")))
        app = {"id": name, "name": manifest["name"], "accent": manifest["accent"]}
        if "tile" in manifest:
            app["tile"] = "data/" + manifest["tile"]["file"]
            files["apps/%s/%s" % (name, app["tile"])] = read(os.path.join(APPS, name, app["tile"]))
        held.append(app)
    notes = {path: text for path, text in as_json(folder_files(os.path.join(EXAMPLES, "notes"))).items() if path.endswith(".md")}
    return read(os.path.join("docs", "site", "assets", WORKSPACE)) + "Object.assign(WORKSPACE, %s);\nWORKSPACE.notes = { ...%s, ...WORKSPACE.notes };\n" % (
        json.dumps({"apps": held, "files": files}, ensure_ascii=False), json.dumps(notes, ensure_ascii=False))


def drawn_in_english(out, names, common):
    """The scripts that have Arabic words, and the app of prices, in English:
    <name>-en.js beside <name>.js, and apps/prices-en.json."""
    said = {}
    for name in sorted(n for n in os.listdir(os.path.join(SITE, "assets")) if n.endswith(".js")):
        text = workspace(names) if name == WORKSPACE else read(os.path.join("docs", "site", "assets", name))
        if not ARABIC.search(text):
            continue
        said[name] = name[:-len(".js")] + "-en.js"
        text = translated(text, "docs/site/assets/" + name, common)
        if name == WORKSPACE:
            text += 'WORKSPACE.served = { prices: "prices-en", vaults: "vaults-en" };\n'
        with open(os.path.join(out, "assets", said[name]), "w", encoding="utf-8") as handle:
            handle.write(text)
    files = {path: translated(held.decode("utf-8"), "docs/site/prices/" + path, common).encode("utf-8") for path, held in folder_files(PRICES).items()}
    files["app.html"] = files["app.html"].replace(PAGE_IS_ARABIC.encode("utf-8"), PAGE_IS_ENGLISH.encode("utf-8"))
    bundle(out, "prices-en", files)
    return said


def vaults(out, common):
    """apps/vaults.json and apps/vaults-en.json. A note takes its name from
    its heading, so each language names its own. The days of the diary are
    one table of numbers, written out in the words of each language, and
    the small apps are translated as the app of prices is."""
    held = {path: text.decode("utf-8") for path, text in folder_files(VAULTS).items()}
    ages, diary, first = json.loads(held["ages.json"]), json.loads(held["diary.json"]), json.loads(held["first.json"])
    for language, name in (("ar", "vaults"), ("en", "vaults-en")):
        text = in_arabic_words(ARTIVAULTS) if language == "ar" else read(os.path.join(APPS, ARTIVAULTS, "app.html"))
        for was, now in ((ARTIVAULTS_STARTS, OPENED_ON), (ARTIVAULTS_LOADS, THEN_OPENS)):
            if text.count(was) != 1:
                fail("the page of %s starts in another way than script/site.py knows: %s" % (ARTIVAULTS, " ".join(was.split())))
            text = text.replace(was, now)
        own = {path[len(language) + 1:]: text for path, text in held.items() if path.startswith(language + "/")}
        folders = json.loads(own["folders.json"])
        said = {"folders": folders, "notes": {n: {} for n in folders}, "ages": {n: {} for n in folders}, "screens": {}, "later": {}, "apps": {}, "days": {}, "duet": json.loads(own["duet.json"]), "html": guest(text), "first": first}
        for path, text in own.items():
            place, _, rest = path.partition("/")
            if place == "notes":
                folder, stem = rest[:-len(".md")].split("/")
                note = heading(text, path) + ".md"
                said["notes"][folder][note] = text
                if folder in ages:
                    said["ages"][folder][note] = ages[folder][stem]
            elif place == "days":
                said["days"][rest[:-len(".json")]] = json.loads(text)
            elif place == "screens" and "/later/" not in path:
                folder, file = rest.split("/")
                said["screens"].setdefault(folder, {})["data/agent/" + file if file.endswith(".json") else "data/screens/" + file] = text
            elif place == "screens":
                about = dict(re.findall(r'<meta name="(topic|description)" content="([^"]*)"', text))
                folder, _, file = rest.split("/")
                said["later"][folder] = {"file": file, "text": text, "topic": about["topic"], "line": about["description"], "notes": re.findall(r'<meta name="made_from" content="(.*?) \{\{rev:', text)}
        for folder, file in first.items():
            if file not in said["screens"].get(folder, {}):
                fail("%s/first.json opens %s on %s, which is no screen there" % (VAULTS, folder, file))
        # The first days are in the folder, and the page's own days bring the rest.
        written = [diary_day(diary, language, n) for n in range(len(diary["days"]))]
        coming = said["days"]["headache"]["days"]
        start = len(written) - sum(day["written"] for day in coming)
        said["notes"]["headache"].update(written[:start])
        for day in coming:
            count = day.pop("written")
            day["notes"], start = dict(written[start:start + count]), start + count
        for app in said["days"]:
            files = [held["apps/%s/%s" % (app, file)] for file in ("app.html", "arti.json")]
            if language == "en":
                words = "%s/en/apps/%s.json" % (VAULTS, app)
                files = translated("\f".join(files), "%s/apps/%s" % (VAULTS, app), common, json.loads(own["apps/%s.json" % app]), words).replace(PAGE_IS_ARABIC, PAGE_IS_ENGLISH).split("\f")
            about = json.loads(files[1])
            said["apps"][app] = {"name": about["name"], "accent": about["accent"], "html": guest(files[0])}
        notes = [(note, text) for folder in said["notes"].values() for note, text in folder.items()]
        notes += [pair for app in said["days"].values() for day in app["days"] for pair in day.get("notes", {}).items()]
        there = {note for note, _ in notes}
        for source, text in notes:
            for note in re.findall(r"\[\[(.+?)\]\]", text):
                if note + ".md" not in there:
                    fail("%s/%s: %s links to %s, which is no note there" % (VAULTS, language, source, note))
        for path, text in own.items():
            for note in re.findall(r'"(?:[^"/]*/)?([^"/]+\.md)(?: \{\{|")', text) + re.findall(r"\{\{rev:([^}]+)\}\}", text):
                if not path.startswith("notes/") and note not in there:
                    fail("%s/%s/%s names %s, which is no note there" % (VAULTS, language, path, note))
        with open(os.path.join(out, "apps", name + ".json"), "w", encoding="utf-8") as handle:
            json.dump(said, handle, ensure_ascii=False)


def diary_day(diary, language, n):
    """A day of the diary: the name of its file, and its text."""
    words, row = diary[language], dict(zip(diary["columns"], diary["days"][n]))
    date = datetime.date.fromisoformat(diary["from"]) + datetime.timedelta(n)
    text = words["note"].format(
        weekday=words["weekdays"][date.weekday()], day=date.day, month=words["months"][date.month - 1],
        sleep=row["sleep"], lunch=words["lunch"][row["lunch"]], coffee=row["coffee"], painkiller=words["painkiller"][row["painkiller"]],
        headache=words["headache"].format(row["headache"], row["starts"], row["ends"]) if row["headache"] else words["none"])
    return date.isoformat() + ".md", text + ("\n%s\n" % row[language] if language in row else "")


def heading(text, path):
    for line in text.splitlines():
        if line.startswith("# "):
            return line[2:].strip()
    fail("%s has no heading to list it by" % path)


def markdown(text, source, place, served, repo):
    """A Markdown file as the site serves it at `place`: a link to a file
    served here leads there, any other into the repository follows the
    pages' rule, and what names no file is left as it is."""
    def link(match):
        label, target = match.groups()
        there = named(os.path.dirname(source), target)
        if there is None:
            return match.group(0)
        _, mark, fragment = target.partition("#")
        if there in served:
            url = os.path.relpath(served[there], os.path.dirname(place)).replace(os.sep, "/")
        else:
            url = repo_url(there, "", repo)
        return label if url is None else "[%s](%s%s%s)" % (label, url, mark, fragment)

    return MD_LINK.sub(link, text)


def contract():
    """The authoring contract as `artidir contract --all` prints it: the CLI's
    golden, which its tests hold to the binary, without the snapshot's head."""
    parts = read(CONTRACT).split("---\n", 2)
    if len(parts) != 3 or parts[0] or not parts[2].startswith(CONTRACT_HEAD):
        fail("%s is not the contract's snapshot" % CONTRACT)
    return parts[2]


def served_files(schemas_served, pages):
    """Each repository file the site serves, with the path it is served at:
    the schemas, the specification and the skill as far as their first
    files name them, the contract's golden as /contract.md, the agent
    guide, and the pages. The pages and the Markdown both link to these
    copies."""
    spec = reachable(os.path.join(SPEC, "README.md"), SPEC)
    skill = reachable(os.path.join(SKILL, "SKILL.md"), SKILL)
    served = dict(schemas_served)
    served.update((path, path) for path in spec)
    served.update((path, os.path.join("skill", os.path.relpath(path, SKILL))) for path in skill)
    served[CONTRACT] = "contract.md"
    served[AGENT_GUIDE] = "agent-guide.md"
    served.update((os.path.join("docs", "site", name), name) for name in pages)
    return served, spec, skill


def agents_files(out, served, spec, skill, repo):
    """Writes the Markdown the site serves and llms.txt, and returns how
    many files llms.txt lists."""

    def write(place, text):
        os.makedirs(os.path.dirname(os.path.join(out, place)), exist_ok=True)
        with open(os.path.join(out, place), "w", encoding="utf-8") as handle:
            handle.write(text)

    def entry(place, title, note=""):
        return "- [%s](%s/%s)%s" % (title, SITE_URL, place.replace(os.sep, "/"), ": " + note if note else "")

    def entries(paths, note=""):
        listed = []
        for path in paths:
            text = read(path)
            write(served[path], markdown(text, path, served[path], served, repo))
            listed.append(entry(served[path], heading(text, path), note))
        return listed

    text = contract()
    write("contract.md", text)
    sections = [
        ("Guide", entries([AGENT_GUIDE], "read first to explain artidir to a person, set it up with them, or find what is wrong")),
        ("Contract", [entry("contract.md", heading(text, CONTRACT),
                            "what `artidir contract --all` prints: the rules an app is written to, its client, the templates, and the limits")]),
        ("Skill", entries(skill)),
        ("Specification", entries(spec)),
    ]
    lines = [LLMS_HEAD]
    for title, listed in sections:
        lines += ["## " + title, ""] + listed + [""]
    write("llms.txt", "\n".join(lines))
    return sum(len(listed) for _, listed in sections)


def check_agents_files(out):
    """What llms.txt lists is in the output, and each link between the
    served Markdown files leads to one of them."""
    with open(os.path.join(out, "llms.txt"), encoding="utf-8") as handle:
        listed = [target for _, target in MD_LINK.findall(handle.read())]
    for url in listed:
        if not url.startswith(SITE_URL + "/") or not os.path.isfile(os.path.join(out, url[len(SITE_URL) + 1:])):
            fail("llms.txt lists %s, which the site does not serve" % url)
    for folder, _, names in os.walk(out):
        for name in names:
            if not name.endswith(".md"):
                continue
            path = os.path.join(folder, name)
            with open(path, encoding="utf-8") as handle:
                targets = [target for _, target in MD_LINK.findall(handle.read())]
            for target in targets:
                # Another site, the public repository among them, or a place on the page.
                there = target.partition("#")[0]
                if not there or re.match(r"[A-Za-z][A-Za-z0-9+.-]*:", target):
                    continue
                # What names no file in the repository was left as it stood: code, not a link.
                if there.endswith((".md", ".json")) and not os.path.exists(os.path.normpath(os.path.join(folder, there))):
                    fail("%s links to %s, which the site does not serve" % (path, target))


def main():
    parser = argparse.ArgumentParser(description="Build the documentation site for artidir.com.")
    parser.add_argument("--repo", help="the public repository's URL, such as https://github.com/<owner>/artidir")
    parser.add_argument("--out", default=os.path.join(ROOT, "target", "site"))
    args = parser.parse_args()
    repo = (args.repo or "").rstrip("/")
    if repo and not re.match(r"^https://[A-Za-z0-9.-]+/[A-Za-z0-9._/-]+$", repo):
        fail("--repo is an https URL of a repository")
    out = os.path.abspath(args.out)

    if os.path.exists(out):
        if os.listdir(out) and not os.path.exists(os.path.join(out, MARKER)):
            fail("%s holds files this script did not write; choose another --out" % out)
        shutil.rmtree(out)
    os.makedirs(out)
    open(os.path.join(out, MARKER), "w").close()

    check_marks()
    for picture in (SHARE_IMAGE, SHARE_IMAGE_EN):
        if not os.path.isfile(os.path.join(SITE, picture)):
            fail("docs/site/%s, the picture a shared link shows, is missing" % picture)
    names = sorted(n for n in os.listdir(SITE) if n != COMMON)
    pages = [n for n in names if n.endswith(".html")]
    for name in pages:
        if name[:-len(".html")] + WORDS not in names:
            fail("docs/site/%s has no English: %s, the table of its words, is missing" % (name, words_of(name)))
    in_arabic = {}
    for table in (n for n in names if n.endswith(WORDS)):
        name = table[:-len(WORDS)] + ".html"
        if name not in pages:
            fail("docs/site/%s translates %s, a page the site does not have" % (table, name))
        in_arabic[name] = beside(name, "ar")
        if in_arabic[name] in pages:
            fail("docs/site/%s: the build writes the Arabic of %s there" % (in_arabic[name], name))
    schemas_served = schemas(out)
    apps_served = apps(out, pages)
    served, spec, skill = served_files(schemas_served, pages)
    shutil.copytree(os.path.join(SITE, "assets"), os.path.join(out, "assets"))
    with open(os.path.join(out, "assets", WORKSPACE), "w", encoding="utf-8") as handle:
        handle.write(workspace(apps_served) + "WORKSPACE.served = %s;\n" % json.dumps({name: name + "-ar" for name in (TRACK_NOTES, ARTIVAULTS)}))
    common = Common()
    scripts = drawn_in_english(out, apps_served, common)
    vaults(out, common)
    written = {}
    for name in pages:
        with open(os.path.join(SITE, name), encoding="utf-8") as handle:
            text = handle.read()
        if text.count(LANGUAGE) != 1:
            fail("docs/site/%s: %s, where each language links to the other, is not there once" % (name, LANGUAGE))
        said = english(text, name, common, scripts).replace(LANGUAGE, TO_ARABIC % in_arabic[name])
        written[name] = page(said, name, repo, served, in_arabic)
        text = arabic(text, in_arabic).replace(LANGUAGE, TO_ENGLISH % ("./" if name == FIRST else name))
        written[in_arabic[name]] = page(text, in_arabic[name], repo, served, in_arabic)
    common.check()
    pages = sorted(written)
    for name in pages:
        with open(os.path.join(out, name), "w", encoding="utf-8") as handle:
            handle.write(written[name])
    for name in sorted(os.listdir(os.path.join(out, "assets"))):
        if name.endswith(".js"):
            with open(os.path.join(out, "assets", name), encoding="utf-8") as handle:
                for picture in re.findall(r'"(assets/[\w./-]+)"', handle.read()):
                    if not os.path.exists(os.path.join(out, picture)):
                        fail("docs/site/assets/%s shows %s, which is not there" % (name, picture))
    listed = agents_files(out, served, spec, skill, repo)
    check_agents_files(out)
    with open(os.path.join(out, "_headers"), "w", encoding="utf-8") as handle:
        handle.write(HEADERS)
    with open(os.path.join(out, "_redirects"), "w", encoding="utf-8") as handle:
        handle.write(redirects(pages, in_arabic))
    with open(os.path.join(out, ".assetsignore"), "w", encoding="utf-8") as handle:
        handle.write(MARKER + "\n")
    print("site: %d pages, %d apps, %d schemas, and llms.txt over %d Markdown files in %s%s" % (
        len(pages), len(apps_served), len(schemas_served), listed, os.path.relpath(out, ROOT),
        "" if repo else " (no --repo: links into the repository are text)"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
