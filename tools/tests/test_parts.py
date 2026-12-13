import contextlib
import importlib
import io
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import yaml

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))


@unittest.skipUnless(shutil.which("git"), "Git is needed for the catalog's file list")
class PartsTests(unittest.TestCase):
    def setUp(self):
        self.check = importlib.import_module("check_parts")
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        root_patch = patch.object(self.check, "ROOT", self.root)
        root_patch.start()
        self.addCleanup(root_patch.stop)

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def invoke(self, *args):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            code = self.check.main(args)
        return code, output.getvalue()

    def tree(self):
        subprocess.run(["git", "init", "-q", str(self.root)], check=True,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        rows = [
            (".", "repository", "group", "coordinator", [], []),
            ("docs", "docs", "documents", "coordinator", [], []),
            ("spec", "spec", "spec", "core", ["promises"], []),
            ("conduitd", "engine", "group", "core", [], []),
            ("conduitd/crates/a", "a", "crate", "core", ["a"], ["promises"]),
            ("packages", "packages", "group", "packages", [], []),
            ("packages/p", "p", "package", "packages", ["example.org/x/p"], ["a"]),
        ]
        for directory, name, kind, owner, provides, depends in rows:
            entry = dict(name=name, kind=kind, owner=owner, status="built",
                         provides=provides, dependsOn=depends)
            self.write(f"{directory}/.part.yaml", yaml.safe_dump(entry, sort_keys=False))
            self.write(f"{directory}/AGENTS.md", "See [the entry](.part.yaml).\n")
        self.write("conduitd/crates/a/Cargo.toml", '[package]\nname = "a"\nversion = "0.1.0"\n')
        self.write("packages/p/conduit.yaml", "address: example.org/x/p\n")
        self.write("README.md", "# Repository\n")
        self.write(".gitignore", "target/\n")
        self.write(".github/workflows/checks.yml", "name: checks\n")
        code, output = self.invoke("--write")
        self.assertEqual(code, 0, output)
        return output

    def edit(self, directory, **values):
        path = self.root / directory / ".part.yaml"
        entry = yaml.safe_load(path.read_text())
        entry.update(values)
        path.write_text(yaml.safe_dump(entry, sort_keys=False), encoding="utf-8")

    def test_a_claimed_tree_passes_and_renders_its_map(self):
        output = self.tree()
        self.assertEqual(output.splitlines()[-1], "Errors: 0")
        self.assertTrue(output.startswith("Parts: 7 entries, 19 files\n"), output)
        self.assertIn("Wrote docs/PARTS.md\n", output)
        map_path = self.root / "docs/PARTS.md"
        original = map_path.read_bytes()
        rows = [line for line in original.decode().splitlines() if line.startswith("| [")]
        self.assertEqual(len(rows), 7)
        self.assertTrue(rows[0].startswith("| [repository](../AGENTS.md) | `.` |"))
        self.assertIn("| [p](../packages/p/AGENTS.md) | `packages/p` | package | packages | "
                      "built | `example.org/x/p` | `a` |", rows)
        self.write("target/ignored.txt", "ignored\n")
        code, output = self.invoke()
        self.assertEqual(code, 0, output)
        self.assertNotIn("target/", output)
        self.assertEqual(map_path.read_bytes(), original)

    def test_a_part_or_a_file_nobody_claims_fails(self):
        self.tree()
        for name, expected in [
            ("conduitd/crates/b/src/lib.rs", ["conduitd/crates/b: no .part.yaml in a part's directory"]),
            ("web/index.html", ["web: no .part.yaml in a part's directory",
                                "web/index.html: no part claims this file"]),
        ]:
            with self.subTest(name=name):
                path = self.write(name, "new file\n")
                code, output = self.invoke()
                self.assertEqual(code, 1, output)
                for line in expected:
                    self.assertIn(line, output.splitlines())
                path.unlink()
        self.write("notes.txt", "root file\n")
        self.write(".github/labels.yml", "[]\n")
        code, output = self.invoke()
        self.assertEqual(code, 0, output)
        self.assertNotIn("no part claims", output)

    def test_an_entrys_faults_are_found(self):
        self.tree()
        mutations = [
            ("spec", "unknown", "value"), ("spec", "status", None),
            ("spec", "kind", "library"), ("spec", "owner", "worker-3"),
            ("spec", "name", "a"), ("spec", "provides", ["promises", "a"]),
            ("spec", "dependsOn", ["nobody"]),
            ("packages/p", "provides", []), ("conduitd/crates/a", "provides", []),
            ("spec", "name", "Not-a-name"), ("spec", "status", "unknown"),
            ("spec", "provides", "promises"), ("spec", "dependsOn", [3]),
            ("spec", "provides", ["promises", "promises"]),
            ("spec", "dependsOn", ["promises"]),
        ]
        for directory, key, value in mutations:
            with self.subTest(directory=directory, key=key, value=value):
                path = self.root / directory / ".part.yaml"
                original = path.read_text()
                entry = yaml.safe_load(original)
                if value is None:
                    del entry[key]
                else:
                    entry[key] = value
                path.write_text(yaml.safe_dump(entry), encoding="utf-8")
                code, output = self.invoke()
                self.assertEqual(code, 1, output)
                self.assertTrue(any(line.startswith(f"{directory}/.part.yaml: {key}:")
                                    for line in output.splitlines()), output)
                if key in ("name", "provides") and value in ("a", ["promises", "a"]):
                    self.assertIn(f"conduitd/crates/a/.part.yaml: {key}:", output)
                    self.assertIn("also in spec/.part.yaml", output)
                    self.assertIn("also in conduitd/crates/a/.part.yaml", output)
                path.write_text(original, encoding="utf-8")
        self.write("spec/.part.yaml", "[]\n")
        code, output = self.invoke()
        self.assertEqual(code, 1, output)
        self.assertIn("spec/.part.yaml: not a mapping", output.splitlines())

    def test_each_part_has_an_agents_md_that_links_its_entry(self):
        self.tree()
        path = self.root / "packages/p/AGENTS.md"
        path.unlink()
        for contents in (None, "No inline link.\n"):
            with self.subTest(contents=contents):
                if contents is not None:
                    path.write_text(contents, encoding="utf-8")
                code, output = self.invoke()
                self.assertEqual(code, 1, output)
                self.assertIn("packages/p/AGENTS.md: missing, or no link to .part.yaml",
                              output.splitlines())

    def test_the_map_is_kept_in_step(self):
        self.tree()
        self.edit("spec", status="partial")
        code, output = self.invoke()
        self.assertEqual(code, 1, output)
        self.assertIn("docs/PARTS.md: not in step with the entries; "
                      "run python3 tools/check_parts.py --write", output.splitlines())
        code, output = self.invoke("--write")
        self.assertEqual(code, 0, output)
        map_path = self.root / "docs/PARTS.md"
        self.assertIn("| [spec](../spec/AGENTS.md) | `spec` | spec | core | partial |",
                      map_path.read_text())
        original = map_path.read_bytes()
        self.edit("spec", kind="library")
        code, output = self.invoke("--write")
        self.assertEqual(code, 1, output)
        self.assertEqual(map_path.read_bytes(), original)

    def test_outside_a_git_working_tree_nothing_is_checked(self):
        code, output = self.invoke()
        self.assertEqual(code, 2, output)
        self.assertIn("nothing was checked", output)
        self.assertIn("not a Git working tree", output)
