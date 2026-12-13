"""Retired names preserve word boundaries and scopes through checks and rewrites."""

import contextlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

MODULE = Path(__file__).resolve().parents[1] / 'set_names.py'
spec = importlib.util.spec_from_file_location('names', MODULE)
names = importlib.util.module_from_spec(spec)
spec.loader.exec_module(names)
CATALOG = names.NAMES.read_text()


class NamesTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for name, value in {'ROOT': self.root, 'NAMES': self.root / 'spec/names.yaml',
                            'INTERFACE': self.root / 'spec/interface/implementation.yaml',
                            'EXAMPLES': self.root / 'spec/schemas/examples'}.items():
            changed = patch.object(names, name, value)
            changed.start()
            self.addCleanup(changed.stop)
        self.write('spec/names.yaml', CATALOG)
        self.current, _ = names.read_names()
        self.write('spec/interface/implementation.yaml', self.current['metaPrefix'] + 'implementation\n')
        self.write('spec/seed.md', '\n'.join(
            f'`{value}`' for value in self.current.values()) + '\n')

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def retire(self, *entries):
        self.write('spec/names.yaml', CATALOG.split('\nretired:', 1)[0]
                   + '\nretired:\n' + ''.join(f'  - {entry}\n' for entry in entries))

    def check(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            code = names.check(list(names.DEFAULT_ROOTS))
        return code, output.getvalue()

    def test_default_roots_and_minimal_tree(self):
        self.assertIn('conduitd', names.DEFAULT_ROOTS)
        self.assertNotIn('engine', names.DEFAULT_ROOTS)
        self.assertEqual(self.check()[0], 0)

    def test_retired_name_matches_whole_words_case_sensitively(self):
        self.retire('capability')
        self.write('spec/prose.md', 'capabilities capability_extra xcapability Capability\n')
        self.assertEqual(self.check()[0], 0)
        self.write('spec/prose.md', 'A capability, here.\n')
        code, output = self.check()
        self.assertEqual(code, 1)
        self.assertIn("spec/prose.md:1: retired name 'capability'", output)

    def test_scopes_and_names_containing_spaces(self):
        self.retire('core operation @ spec/ conduitd/', 'old term')
        self.write('packages/example/README.md', 'core operation\n')
        self.assertEqual(self.check()[0], 0)
        self.write('conduitd/README.md', 'core operation\n')
        self.assertIn("conduitd/README.md:1: retired name 'core operation'", self.check()[1])
        self.write('packages/example/README.md', 'old term\n')
        self.assertIn("packages/example/README.md:1: retired name 'old term'", self.check()[1])
        self.write('spec/prose.md', 'old term\n')
        self.assertIn("spec/prose.md:1: retired name 'old term'", self.check()[1])

    def test_write_preserves_scoped_entries(self):
        self.retire('core operation @ spec/ conduitd/', 'old term')
        output = io.StringIO()
        with contextlib.redirect_stdout(output), patch.object(
                names.sys, 'argv', ['set_names.py', '--identity', 'tokenFile=proof', '--write']):
            code = names.main()
        self.assertEqual(code, 0, output.getvalue())
        changed, retired = names.read_names()
        self.assertEqual(changed['tokenFile'], 'proof')
        self.assertEqual(retired, [('core operation', ('spec/', 'conduitd/')), ('old term', ())])
        self.assertIn('  - core operation @ spec/ conduitd/\n', names.NAMES.read_text())

    def test_existing_name_checks_still_fail(self):
        for content, diagnostic in [
            ('apiVersion: example.org/wrong/v0\n', '`apiVersion` is'),
            ('other.example/implementation\n', '`_meta` key'),
            ('CONDUIT_MISSPELLED\n', "variable 'CONDUIT_MISSPELLED'")]:
            with self.subTest(content=content):
                self.write('spec/prose.md', content)
                code, output = self.check()
                self.assertEqual(code, 1)
                self.assertIn(diagnostic, output)


if __name__ == '__main__':
    unittest.main()
