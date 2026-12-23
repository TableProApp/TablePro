#!/usr/bin/env python3
"""Refuses wording the app does not use in the text it shows.

It reads the template for the words and `data/resources` for the labels whose
case depends on what they name. What each rule asks is in `.claude/rules/design-linux.md`
and `po/README.md`.

From linux/, after `meson compile -C _build tablepro-pot`:
  python3 po/check-wording.py [linux-directory]

Exits 1 on a problem, and 77 (skipped, for Meson) when the labels are fine but
there is no template to read.
"""

import re
import sys
import xml.etree.ElementTree as ElementTree
from pathlib import Path

SKIPPED = 77

BRITISH = re.compile(
    r"colour|favourit|centre|centring|neighbour|behaviour|honour|labelled|cancelled|cancelling|licence|catalogue"
    r"|\b(?:neutral|organ|recogn|custom|optim|summar|synchron|normal|initial|minim|maxim|author|categor)is(?:e|es|ed|ing|ation)\b",
    re.IGNORECASE,
)
STRAIGHT_APOSTROPHE = re.compile(r"(?<=[\w}”)])'(?=(?:s|t|re|ll|ve|d|m)\b)|(?<=\ws)'(?= [a-z])")
CANCEL = re.compile(r"\bcancel(?:s|led|ed|ing|ling)?\b", re.IGNORECASE)
# Closing a dialog, and leaving a cell, are not running work.
CANCEL_ALLOWED = {"_Cancel", "Cancel Editing"}
RETRY = re.compile(r"\bretry\b", re.IGNORECASE)
REFUSAL = re.compile(r"^(?:Couldn’t|Can’t|Cannot|Unable to|Failed to)\s")
FAILED_HEADING = re.compile(r"^(?P<what>.+) Failed$")
# What a run ended as, beside Finished and Stopped, and not a heading over an error.
OUTCOMES = {"Query", "Export", "Import", "Statement"}
RENAMED = {
    "Add Connection": "New Connection",
    "Import from Other Apps": "Import from Another App",
    "External Clients": "MCP Clients",
    "No Results": "No Matches",
    "SQL Preview": "Changes",
}

SMALL_WORDS = set("a an and as at but by for from gzip in into nor of on or per the to via with".split())
SENTENCE_CASE_ROWS = {"AdwEntryRow", "AdwPasswordEntryRow", "AdwSpinRow", "AdwComboRow"}
# Names of a feature or a group of its own.
NAMED_FIELDS = {"Safe Mode", "AI Assistant", "MCP Clients"}


def words(text):
    """The words of `text`, without quoted names, placeholders and the marks around a word."""
    plain = re.sub(r"“[^”]*”|\{[^}]*\}", " ", text).replace("_", "")
    return [word for word in (part.strip("(),.:;…?!") for part in plain.split()) if word]


def is_header_case(text):
    return not any(word[0].islower() and word not in SMALL_WORDS for word in words(text))


def is_sentence_case(text):
    return not any(re.match(r"[A-Z][a-z]", word) for word in words(text)[1:])


def text_problems(text):
    problems = []
    if found := BRITISH.search(text):
        problems.append(f"“{found.group()}” is not the US spelling")
    if STRAIGHT_APOSTROPHE.search(text):
        problems.append("the apostrophe is ’, not '")
    if text not in CANCEL_ALLOWED and CANCEL.search(text):
        problems.append("running work is stopped; Cancel only closes a dialog")
    if RETRY.search(text):
        problems.append("say Try Again, not Retry")
    if REFUSAL.match(text) and is_header_case(text):
        problems.append("a heading over an error starts with Could Not")
    if (failed := FAILED_HEADING.match(text)) and failed["what"] not in OUTCOMES:
        problems.append("a heading over an error starts with Could Not")
    plain = text.replace("_", "").rstrip("…").lower()
    for old, new in RENAMED.items():
        if plain == old.lower():
            problems.append(f"the app says {new}")
    return problems


def label_problems(widget, name, text):
    """What is wrong with the `name` property of a `widget`, by the case its role takes."""
    if name == "placeholder-text" and text.startswith("Search") and not text.endswith("…"):
        return ["the placeholder of a search field ends with …"]
    if name == "tooltip-text" and widget.endswith("Button") and not is_header_case(text):
        return ["a button’s tooltip uses header capitalization"]
    if name == "title" and widget == "AdwSwitchRow" and not is_header_case(text):
        return ["a switch uses header capitalization"]
    if name == "title" and widget in SENTENCE_CASE_ROWS and text not in NAMED_FIELDS and not is_sentence_case(text):
        return ["a field uses sentence case"]
    return []


def template_texts(template):
    """Every msgid and msgid_plural of a PO template, without the header's empty one."""
    texts, current = [], None
    for line in template.splitlines():
        if start := re.match(r'(msgid|msgid_plural|msgctxt|msgstr(?:\[\d+\])?) (".*")$', line):
            current = [start[2]] if start[1] in ("msgid", "msgid_plural") else None
            if current:
                texts.append(current)
        elif line.startswith('"') and current:
            current.append(line)
    escapes = {"n": "\n", "t": "\t"}
    joined = ("".join(part[1:-1] for part in text) for text in texts)
    return [re.sub(r"\\(.)", lambda found: escapes.get(found[1], found[1]), text) for text in joined if text]


def ui_labels(markup):
    """Each translatable property of a widget, as the widget's class, the property and the text."""
    for widget in ElementTree.fromstring(markup).iter():
        kind = {"object": "class", "template": "parent"}.get(widget.tag)
        if kind is None:
            continue
        for label in widget.findall("property"):
            if label.get("translatable") == "yes" and label.text:
                yield widget.get(kind, ""), label.get("name", ""), label.text


def main(arguments):
    root = Path(arguments[0]) if arguments else Path(".")
    problems = []
    for path in sorted((root / "data" / "resources").rglob("*.ui")):
        for widget, name, text in ui_labels(path.read_text(encoding="utf-8")):
            problems += [f"{path.name}: “{text}”: {problem}" for problem in label_problems(widget, name, text)]

    template = root / "po" / "tablepro.pot"
    if template.is_file():
        for text in template_texts(template.read_text(encoding="utf-8")):
            problems += [f"“{text}”: {problem}" for problem in text_problems(text)]
    for problem in problems:
        print(problem, file=sys.stderr)
    if problems:
        return 1
    if not template.is_file():
        print(f"{template} is missing, so only the labels in data/resources were checked", file=sys.stderr)
        return SKIPPED
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
