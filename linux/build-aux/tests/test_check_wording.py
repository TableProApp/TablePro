import contextlib
import importlib.util
import io
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[2] / "po" / "check-wording.py"
_spec = importlib.util.spec_from_file_location("check_wording", SCRIPT)
check_wording = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(check_wording)

TEMPLATE = """msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\\n"

#: a.rs
msgid "Color"
msgstr ""

msgctxt "status"
msgid ""
"The first \\"line\\"\\n"
"and the second"
msgid_plural "{n} colours"
msgstr[0] ""
"""


class TextTests(unittest.TestCase):
    def test_wording_the_app_does_not_use_is_refused(self):
        for text in [
            "Colour",
            "Favourites",
            "data centre",
            "The table's columns",
            "Tables' rows",
            "Cancel",
            "The import was canceled.",
            "Retry",
            "Check them and retry.",
            "Couldn’t Load Rows",
            "Cannot Open {client}",
            "Drop Failed",
            "_Add Connection",
            "Import from Other Apps…",
            "No results",
        ]:
            self.assertTrue(check_wording.text_problems(text), text)

    def test_wording_the_app_uses_passes(self):
        for text in [
            "Color",
            "The table’s columns",
            "_Cancel",
            "Cancel Editing",
            "Stop the Running Query",
            "_Try Again",
            "Could Not Load Rows",
            "Couldn’t count the rows. {reason}",
            "Cannot connect to an address",
            "Query Failed",
            "e.g. created_at > now() - interval '1 day'",
            "e.g. { qty: { $gt: 1 }, status: 'A' }",
            "No results match what you typed.",
        ]:
            self.assertEqual(check_wording.text_problems(text), [], text)


class LabelTests(unittest.TestCase):
    def test_a_label_takes_the_case_of_its_role(self):
        for widget, name, right, wrong in [
            ("GtkSearchEntry", "placeholder-text", "Search columns…", "Search columns"),
            ("GtkButton", "tooltip-text", "Choose Columns", "Choose which columns the grid shows"),
            ("AdwSwitchRow", "title", "Compress with gzip", "Convert existing columns"),
            ("AdwSpinRow", "title", "Query timeout (seconds)", "Query Timeout (seconds)"),
            ("AdwEntryRow", "title", "Connection URL", "Socket Folder"),
            ("AdwComboRow", "title", "Safe Mode", "Row Height"),
        ]:
            self.assertEqual(check_wording.label_problems(widget, name, right), [], right)
            self.assertTrue(check_wording.label_problems(widget, name, wrong), wrong)

    def test_a_label_is_read_with_the_widget_it_belongs_to(self):
        markup = """<interface><template class="TableProThing" parent="AdwActionRow">
          <property name="title" translatable="yes">Database file</property>
          <child><object class="GtkButton"><property name="icon-name">list-add</property>
          <property name="tooltip-text" translatable="yes">Add</property></object></child>
        </template></interface>"""

        self.assertEqual(
            list(check_wording.ui_labels(markup)),
            [("AdwActionRow", "title", "Database file"), ("GtkButton", "tooltip-text", "Add")],
        )


class RunTests(unittest.TestCase):
    def setUp(self):
        workdir = tempfile.TemporaryDirectory()
        self.addCleanup(workdir.cleanup)
        self.root = Path(workdir.name)
        (self.root / "po").mkdir()

    def run_check(self):
        said = io.StringIO()
        with contextlib.redirect_stderr(said):
            status = check_wording.main([str(self.root)])
        return status, said.getvalue()

    def test_every_message_and_plural_is_read_whole(self):
        self.assertEqual(
            check_wording.template_texts(TEMPLATE), ["Color", 'The first "line"\nand the second', "{n} colours"]
        )

    def test_a_problem_fails_and_names_the_text(self):
        (self.root / "po" / "tablepro.pot").write_text(TEMPLATE, encoding="utf-8")

        status, said = self.run_check()

        self.assertEqual(status, 1)
        self.assertEqual(said, "“{n} colours”: “colour” is not the US spelling\n")

    def test_without_a_template_the_check_is_skipped_unless_a_label_is_wrong(self):
        status, said = self.run_check()
        self.assertEqual(status, check_wording.SKIPPED)
        self.assertIn("tablepro.pot is missing", said)

        labels = self.root / "data" / "resources" / "ui"
        labels.mkdir(parents=True)
        (labels / "form.ui").write_text(
            '<interface><object class="AdwSwitchRow"><property name="title" translatable="yes">Wrap text</property>'
            "</object></interface>",
            encoding="utf-8",
        )
        self.assertEqual(self.run_check()[0], 1)


if __name__ == "__main__":
    unittest.main()
