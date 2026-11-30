import contextlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import check_docs


class AgentsIndexTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        (self.root / "conformance").mkdir()
        (self.root / "conformance/manifest.yaml").touch()
        root_patch = patch.object(check_docs, "ROOT", self.root)
        root_patch.start()
        self.addCleanup(root_patch.stop)

    def write(self, name, text):
        (self.root / name).write_text(text, encoding="utf-8")

    def invoke(self, *args):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = check_docs.main(args)
        return code, stdout.getvalue(), stderr.getvalue()

    def test_index_of_local_links_passes(self):
        self.write("README.md", "# Overview\n")
        self.write("AGENTS.md", "# Conduit\n\n[Overview of\nthe work](\nREADME.md#overview)\n"
                   "[Read more][readme]\n\n[readme]: README.md\n")
        for args in ((), ("--walk",)):
            code, output, errors = self.invoke(*args)
            self.assertEqual((code, output.splitlines()[-1], errors), (0, "Errors: 0", ""))

    def test_index_link_that_is_not_local_fails(self):
        https = "https://example.invalid/guide"
        permalink = ("https://github.com/shrav-k/conduit/blob/"
                     "25e754009bf66da94ff590edeaf2e577e19b18de/AGENTS.md")
        links = f"[Guide]({https})\n[Previous][old]\n\n[old]: {permalink}\n"
        self.write("AGENTS.md", "# Conduit\n\n" + links)
        self.write("README.md", "# Overview\n\n" + links)
        for args in ((), ("--walk",)):
            code, output, errors = self.invoke(*args)
            self.assertEqual((code, output.splitlines()[-1]), (1, "Errors: 2"))
            self.assertCountEqual(errors.splitlines(), [
                f"AGENTS.md:3: index link is not local {https}",
                f"AGENTS.md:6: index link is not local {permalink}",
            ])
        for target in (https, permalink, "//example.invalid/guide", "mailto:reader@example.invalid"):
            with self.subTest(target=target):
                self.write("AGENTS.md", f"# Conduit\n\n[Wrapped\nlink](\n{target})\n")
                code, output, errors = self.invoke()
                self.assertEqual((code, output.splitlines()[-1]), (1, "Errors: 1"))
                self.assertEqual(errors, f"AGENTS.md:3: index link is not local {target}\n")
                self.write("AGENTS.md", f"# Conduit\n\n<{target}>\n")
                code, output, errors = self.invoke()
                self.assertEqual((code, output.splitlines()[-1]), (1, "Errors: 1"))
                self.assertEqual(errors, f"AGENTS.md:3: index link is not local {target}\n")


if __name__ == "__main__":
    unittest.main()
