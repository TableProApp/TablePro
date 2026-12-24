#!/usr/bin/env python3
"""Fixture tests for check-string-catalogs.py."""

from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("check", Path(__file__).with_name("check-string-catalogs.py"))
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)


def catalog(key: str, value: str, source_subs: dict | None = None, value_subs: dict | None = None) -> dict:
    def localization(text: str, subs: dict | None) -> dict:
        entry = {"stringUnit": {"state": "translated", "value": text}}
        if subs:
            entry["substitutions"] = {f"s{i}": {"argNum": i, "formatSpecifier": f} for i, f in subs.items()}
        return entry

    return {
        "sourceLanguage": "en",
        "strings": {key: {"localizations": {"en": localization(key, source_subs), "tr": localization(value, value_subs)}}},
    }


class SpecifierTests(unittest.TestCase):
    def test_plain_length_width_and_literal_percent(self) -> None:
        self.assertEqual(check.specifiers("%@ rows"), [(None, "@")])
        self.assertEqual([t for _, t in check.specifiers("%lld of %d")], ["lld", "d"])
        self.assertEqual(check.specifiers("%-8.2f"), [(None, "f")])
        self.assertEqual(check.specifiers("100%% done"), [])
        self.assertEqual(check.specifiers("%2$@ on %1$@"), [(2, "@"), (1, "@")])

    def test_a_percent_sign_before_a_word_is_not_a_specifier(self) -> None:
        self.assertEqual(check.specifiers("at least 75% of the rows, 20% as many"), [])

    def test_substitution_placeholder_is_not_a_specifier(self) -> None:
        self.assertEqual(check.specifiers("with %#@points@"), [])


class RuleTests(unittest.TestCase):
    def assertFlags(self, payload: dict, fragment: str | None) -> None:
        found = check.offenders("TablePro", payload)
        if fragment is None:
            self.assertEqual(found, [])
        else:
            self.assertTrue(any(fragment in line for line in found), found)

    def test_reordered_positional_translation_passes(self) -> None:
        self.assertFlags(catalog("%1$@ on %2$@", "%2$@ üzerinde %1$@"), None)

    def test_dropped_retyped_and_mixed_arguments_are_caught(self) -> None:
        self.assertFlags(catalog("%1$@ on %2$@", "%1$@"), "consumes")
        self.assertFlags(catalog("%lld rows", "%@ satır"), "argument 1")
        self.assertFlags(catalog("%1$@ on %2$@", "%1$@ üzerinde %@"), "mixes")

    def test_plural_substitution_counts_as_its_argument(self) -> None:
        source = "%1$@ chart of %2$@ by %3$@ with %#@points@"
        self.assertFlags(catalog(source, "%3$@ %2$@ %4$d %1$@", {4: "d"}), None)
        self.assertFlags(catalog("%1$@ with %#@points@", "%1$@", {2: "d"}), "consumes")
        self.assertFlags(catalog("%1$@ with %#@points@", "%1$@ với %2$@", {2: "d"}), "argument 2")

    def test_markup_tokens_ellipsis_and_sentence_marks(self) -> None:
        self.assertFlags(catalog("Rows", "^[satır](inflect: true)"), "inflection")
        self.assertFlags(catalog("Add a row to ${table}", "Bir satır ekle"), "token")
        self.assertFlags(catalog("Open…", "Aç"), "ellipsis")
        self.assertFlags(catalog("Done.", "Bitti"), "closing .")
        self.assertFlags(catalog("Done.", "已完成。"), None)
        self.assertFlags(catalog("New Table...", "Yeni Tablo…"), "three periods")


class CopyRuleTests(unittest.TestCase):
    def test_names_sit_in_curly_quotes(self) -> None:
        self.assertEqual(check.copy_offences("Delete “%@”?"), [])
        self.assertTrue(check.copy_offences('Delete "%@"?'))
        self.assertTrue(check.copy_offences("Drop table '%@'"))
        self.assertTrue(check.copy_offences('Create %1$@ "%2$@"'))
        self.assertEqual(check.copy_offences('Type "yes" to confirm'), [])

    def test_failure_titles_read_couldnt(self) -> None:
        self.assertEqual(check.copy_offences("Couldn't Save Changes"), [])
        for title in ["Export Failed", "Could Not Open Table", "Failed to Save Changes", "Error Applying Changes", "%@ Switch Failed"]:
            self.assertTrue(check.copy_offences(title), title)

    def test_sentences_and_messages_are_not_titles(self) -> None:
        self.assertEqual(check.copy_offences("Could not connect to the database: %@"), [])
        self.assertEqual(check.copy_offences("The export failed."), [])
        self.assertEqual(check.copy_offences("Could not export the schema"), [])

    def test_a_count_has_words_for_one(self) -> None:
        def flags(strings: dict) -> bool:
            return any("words for one" in line for line in check.offenders("TablePro", {"sourceLanguage": "en", "strings": strings}))

        plural = {"localizations": {"en": {"variations": {"plural": {}}}}}
        self.assertTrue(flags({"%d messages": {}}))
        self.assertTrue(flags({"…and %d more lines": {}, "1 more line": {}}))
        self.assertFalse(flags({"%d messages": {}, "1 message": {}}))
        self.assertFalse(flags({"%lld loaded queries.": {}, "1 loaded query.": {}}))
        self.assertFalse(flags({"%lld matches": {}, "1 match": {}}))
        self.assertFalse(flags({"%d changes": plural}))
        self.assertFalse(flags({"%d messages": {"extractionState": "stale"}}))
        self.assertFalse(flags({"Stopped after %d seconds, the query timeout": {}}))

    def test_stale_keys_are_skipped(self) -> None:
        payload = {"sourceLanguage": "en", "strings": {"Export Failed": {"extractionState": "stale"}}}
        self.assertEqual(check.offenders("TablePro", payload), [])


if __name__ == "__main__":
    unittest.main()
