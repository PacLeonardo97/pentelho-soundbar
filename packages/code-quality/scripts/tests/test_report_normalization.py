"""Regression tests for portable quality reports."""

import hashlib
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path


NORMALIZER = (
    Path(__file__).resolve().parents[1]
    / "coverage-tools"
    / "normalize.py"
)


class ReportNormalizationTests(unittest.TestCase):

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(
            prefix="report-normalization-"
        )
        self.addCleanup(self.directory.cleanup)

        self.root = Path(self.directory.name).resolve()

        self.reports = (
            self.root
            / "packages/code-quality/.cache/reports"
        )
        self.reports.mkdir(parents=True)

        self.source = self.root / "scripts/example.py"
        self.source.parent.mkdir()
        self.source.write_text("value = 1\n")

        self.report = self.reports / "python.xml"

    def create_python_report(
        self,
        source_root=None,
        filename="scripts/example.py",
        include_source=True,
        include_class=True,
    ):
        document = ET.Element("coverage")
        sources = ET.SubElement(document, "sources")

        if include_source:
            source = ET.SubElement(sources, "source")
            source.text = (
                str(self.root)
                if source_root is None
                else source_root
            )

        packages = ET.SubElement(document, "packages")
        package = ET.SubElement(packages, "package")
        classes = ET.SubElement(package, "classes")

        if include_class:
            item = ET.SubElement(
                classes,
                "class",
                filename=filename,
            )
            lines = ET.SubElement(item, "lines")
            ET.SubElement(
                lines,
                "line",
                number="1",
                hits="1",
            )

        ET.ElementTree(document).write(
            self.report,
            encoding="utf-8",
            xml_declaration=True,
        )

    def run_normalizer(self):
        return subprocess.run(
            [sys.executable, "-B", str(NORMALIZER)],
            cwd=self.root,
            capture_output=True,
            text=True,
            timeout=15,
        )

    def assert_success(self, result):
        self.assertEqual(
            result.returncode,
            0,
            result.stdout + result.stderr,
        )

    def assert_rejected(self, message):
        original = self.report.read_bytes()
        result = self.run_normalizer()

        self.assertNotEqual(result.returncode, 0)
        self.assertIn(message, result.stderr)
        self.assertEqual(
            self.report.read_bytes(),
            original,
        )

    def test_absolute_root_becomes_relative(self):
        self.create_python_report()
        self.assert_success(self.run_normalizer())

        document = ET.parse(self.report).getroot()

        self.assertEqual(
            document.findtext("./sources/source"),
            ".",
        )

        self.assertEqual(
            document.find(".//class").get("filename"),
            "scripts/example.py",
        )

        self.assertEqual(
            document.find(".//line").get("hits"),
            "1",
        )

    def test_normalization_is_idempotent(self):
        self.create_python_report()
        self.assert_success(self.run_normalizer())

        first = hashlib.sha256(
            self.report.read_bytes()
        ).hexdigest()

        self.assert_success(self.run_normalizer())

        second = hashlib.sha256(
            self.report.read_bytes()
        ).hexdigest()

        self.assertEqual(first, second)

    def test_relative_root_is_preserved(self):
        self.create_python_report(source_root=".")
        original = self.report.read_bytes()

        self.assert_success(self.run_normalizer())

        self.assertEqual(
            self.report.read_bytes(),
            original,
        )

    def test_external_source_root_is_rejected(self):
        self.create_python_report(
            source_root=str(self.root.parent)
        )
        self.assert_rejected(
            "Unexpected Python coverage source root"
        )

    def test_absolute_filename_is_rejected(self):
        self.create_python_report(
            filename=str(self.source)
        )
        self.assert_rejected(
            "Absolute Python coverage filename"
        )

    def test_path_traversal_is_rejected(self):
        self.create_python_report(
            filename="../outside.py"
        )
        self.assert_rejected(
            "Python coverage source outside repository"
        )

    def test_external_symlink_is_rejected(self):
        link = self.root / "scripts/external.py"
        link.symlink_to(self.root.parent / "outside.py")

        self.create_python_report(
            filename="scripts/external.py"
        )

        self.assert_rejected(
            "Python coverage source outside repository"
        )

    def test_missing_source_file_is_rejected(self):
        self.create_python_report(
            filename="scripts/missing.py"
        )
        self.assert_rejected(
            "Missing Python coverage source"
        )

    def test_missing_source_roots_are_rejected(self):
        self.create_python_report(include_source=False)
        self.assert_rejected(
            "Missing Python coverage source roots"
        )

    def test_empty_source_root_is_rejected(self):
        self.create_python_report(source_root="")
        self.assert_rejected(
            "Empty Python coverage source root"
        )

    def test_missing_classes_are_rejected(self):
        self.create_python_report(include_class=False)
        self.assert_rejected(
            "Missing Python coverage classes"
        )

    def test_empty_filename_is_rejected(self):
        self.create_python_report(filename="")
        self.assert_rejected(
            "Missing Python coverage filename"
        )

    def test_invalid_xml_is_rejected(self):
        self.report.write_text("<invalid>")
        self.assert_rejected("ParseError")

    def test_invalid_document_root_is_rejected(self):
        self.report.write_text("<invalid />")
        self.assert_rejected(
            "Invalid Python coverage document"
        )

    def test_missing_python_report_is_allowed(self):
        self.assert_success(self.run_normalizer())
        self.assertFalse(self.report.exists())

    def test_lcov_normalization_is_preserved(self):
        self.create_python_report()

        report = self.reports / "frontend.lcov"

        report.write_text(
            f"SF:{self.source}\n"
            "DA:1,1\n"
            "BRDA:undefined,0,0,1\n"
            "BRDA:1,0,1,undefined\n"
            "BRF:2\n"
            "BRH:1\n"
            "end_of_record\n"
        )

        self.assert_success(self.run_normalizer())

        content = report.read_text()

        self.assertIn(
            "SF:scripts/example.py\n",
            content,
        )
        self.assertIn("DA:1,1\n", content)
        self.assertIn("BRDA:1,0,1,-\n", content)
        self.assertIn("BRF:1\n", content)
        self.assertIn("BRH:0\n", content)
        self.assertNotIn("undefined", content)


if __name__ == "__main__":
    unittest.main()
