#!/usr/bin/env python3
"""Check the string catalogs for translations that would format the wrong value.

A translation is data, so the compiler never reads it, and `xcstringstool compile` accepts a `%lld`
retyped as `%@` or a dropped argument without a warning. String(format:) then formats garbage or
traps. The rules below are the ones the shipped catalogs already keep.
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

CATALOGS = {
    "TablePro": "TablePro/Resources/Localizable.xcstrings",
    "TableProMobile": "TableProMobile/TableProMobile/Localizable.xcstrings",
    "TableProWidget": "TableProMobile/TableProWidget/Localizable.xcstrings",
}
TERMINAL_MARKS = {":": (":", "："), "?": ("?", "？"), ".": (".", "。")}
# SQL notation, written the way SQL documentation writes it, not a UI ellipsis.
TECHNICAL_ELLIPSES = ("ALTER...DROP", "OVER(...)", ", ...)")
# No flag may be a space: "10% of" is a percent sign and a word.
SPECIFIER = re.compile(
    r"%(?:#@[^@]*@|(?:(?P<index>\d+)\$)?[-+#0]*\d*(?:\.\d*)?(?P<length>ll|hh|l|h|z|q)?(?P<conversion>[@diuUfFeEgGxXoscpaA%]))"
)
TOKEN = re.compile(r"\$\{[^}]*\}")
# A name shown in a message sits in curly quotes, as AppKit's own alerts write it: “orders”, never "orders" or 'orders'.
STRAIGHT_QUOTED_NAME = re.compile(r"([\"'])%(?:\d+\$)?(?:@|ll[du]|l[du]|[du])\1")
# One pattern for a failure title, the fragment "Couldn't Save “orders”"; these are the seven it replaced.
# States a pane shows, not the title of a command that failed.
STATE_LABELS = {"Transaction Failed", "Sync Failed", "Check Failed", "Some Checks Failed", "Validation Failed"}
FAILURE_TITLE = re.compile(r"^(?:Could Not|Failed to|Unable to|Error) [A-Z]|^[A-Z%][\w@%$-]*(?: [\w@%$-]+)* Failed$")

# A label that is only a count: "%lld rows", "…and %d more lines". String(localized:) does not inflect, so it reads
# "1 rows" unless English has a plural variation or the code picks a key for one, "1 row".
COUNT_LABEL = re.compile(r"^(?P<lead>…and )?%(?:lld|ld|d) (?P<words>(?:[a-z][\w-]* ){0,2})(?P<noun>[a-z]+s)(?P<end>\.?)$")
# The code shows these only for more than one, or no longer shows them.
COUNT_LABELS_WITHOUT_ONE = {"%lld objects", "%lld privileges", "%lld pending changes", "%lld seconds", "%d rules", "%d spaces"}


def specifiers(text: str) -> list[tuple[int | None, str]]:
    found = []
    for match in SPECIFIER.finditer(text):
        conversion = match.group("conversion")
        if conversion is None or conversion == "%":
            continue
        index = match.group("index")
        found.append((int(index) if index else None, (match.group("length") or "") + conversion))
    return found


def arguments(text: str, substitutions: dict[int, str]) -> dict[int, str]:
    result = {index or position + 1: kind for position, (index, kind) in enumerate(specifiers(text))}
    result.update(substitutions)
    return result


def mismatch(source: str, source_subs: dict[int, str], value: str, value_subs: dict[int, str]) -> str | None:
    expected = arguments(source, source_subs)
    found = arguments(value, value_subs)
    if not expected and not found:
        return None
    indices = [index for index, _ in specifiers(value)]
    if None in indices and any(index is not None for index in indices):
        return "mixes positional and plain specifiers"
    if set(found) != set(expected):
        want = ",".join(map(str, sorted(expected))) or "no arguments"
        got = ",".join(map(str, sorted(found))) or "none"
        return f"consumes {got} but the source passes {want}"
    for index in sorted(expected):
        if expected[index] != found[index]:
            return f"argument {index} is %{found[index]} but the source passes %{expected[index]}"
    return None


def ends_with_ellipsis(text: str) -> bool:
    return text.endswith("...") or text.endswith("…")


def substitutions(localization: dict) -> dict[int, str]:
    return {s["argNum"]: s["formatSpecifier"] for s in (localization.get("substitutions") or {}).values()}


def translated_units(payload: dict):
    source_language = payload["sourceLanguage"]
    for key, entry in sorted(payload["strings"].items()):
        localizations = entry.get("localizations") or {}
        source_localization = localizations.get(source_language) or {}
        source = (source_localization.get("stringUnit") or {}).get("value", key)
        source_subs = substitutions(source_localization)
        for language, localization in sorted(localizations.items()):
            if language == source_language:
                continue
            units = [localization["stringUnit"]] if "stringUnit" in localization else []
            for variation in (localization.get("variations") or {}).values():
                units += [case["stringUnit"] for case in variation.values() if "stringUnit" in case]
            for unit in units:
                if unit.get("state") == "translated":
                    yield key, source, source_subs, language, unit["value"], substitutions(localization)


def is_title_case(text: str) -> bool:
    words = [word for word in re.findall(r"[A-Za-z]+", text) if len(word) >= 4]
    return bool(words) and all(word[0].isupper() for word in words)


def copy_offences(key: str) -> list[str]:
    found = []
    if STRAIGHT_QUOTED_NAME.search(key):
        found.append("puts a name in straight quotes, use “ ”")
    if key not in STATE_LABELS and "\n" not in key and not key.rstrip().endswith((".", ":", "?", "!", "…")) and is_title_case(key) and FAILURE_TITLE.search(key):
        found.append("is a failure title in another pattern than “Couldn't …”")
    return found


def lacks_a_key_for_one(key: str, strings: dict) -> bool:
    match = COUNT_LABEL.match(key)
    if match is None or key in COUNT_LABELS_WITHOUT_ONE:
        return False
    if "variations" in ((strings[key].get("localizations") or {}).get("en") or {}):
        return False
    noun = match["noun"]
    singulars = [noun[:-1], noun.removesuffix("es"), noun.removesuffix("ies") + "y"]
    return not any(f"{match['lead'] or ''}1 {match['words']}{singular}{match['end']}" in strings for singular in singulars)


def offenders(name: str, payload: dict) -> list[str]:
    found = []
    for key, entry in sorted(payload["strings"].items()):
        if name == "TablePro" and "..." in key and entry.get("extractionState") != "stale" and not any(t in key for t in TECHNICAL_ELLIPSES):
            found.append(f'{name}: "{key}" spells its ellipsis with three periods, use …')
        if name == "TablePro" and entry.get("extractionState") != "stale":
            found += [f'{name}: "{key}" {offence}' for offence in copy_offences(key)]
            if lacks_a_key_for_one(key, payload["strings"]):
                found.append(f'{name}: "{key}" has no words for one, add a key such as "1 row" and pick it in the code')
    for key, source, source_subs, language, value, value_subs in translated_units(payload):
        where = f'{name}:{language}: "{key}" -> "{value}"'
        complaint = mismatch(source, source_subs, value, value_subs)
        if complaint:
            found.append(f"{where}: {complaint}")
        if "^[" in value:
            found.append(f"{where}: carries inflection markup, which only English applies")
        if sorted(TOKEN.findall(key)) != sorted(TOKEN.findall(value)):
            found.append(f"{where}: loses or adds a Shortcuts ${{parameter}} token")
        if ends_with_ellipsis(key) != ends_with_ellipsis(value):
            found.append(f"{where}: trailing ellipsis differs from the source")
        elif not ends_with_ellipsis(key):
            mark = next((m for m in TERMINAL_MARKS if key.endswith(m)), None)
            if mark and not value.endswith(TERMINAL_MARKS[mark]):
                found.append(f"{where}: drops the source's closing {mark}")
    return found


def main() -> int:
    root = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else Path(__file__).resolve().parents[2]
    found = []
    for name, path in CATALOGS.items():
        found += offenders(name, json.loads((root / path).read_text(encoding="utf-8")))
    for line in found:
        print(line)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
