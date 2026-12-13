"""Navigation and path validation on small, isolated trees."""

import contextlib
import importlib.util
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch
from urllib.parse import urlsplit

MODULE = Path(__file__).resolve().parents[1] / 'check_docs.py'
spec = importlib.util.spec_from_file_location('docs', MODULE)
docs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(docs)


class DocsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        changed = patch.object(docs, 'ROOT', self.root)
        changed.start()
        self.addCleanup(changed.stop)
        self.write('conformance/manifest.yaml', '')

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def check(self, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            code = docs.main(['--walk', *args])
        return code, out.getvalue()

    def test_links_and_anchors(self):
        self.write('guide.md', '# Guide\n## Details\n')
        self.write('README.md', '[guide](guide.md#details)\n')
        self.assertEqual(self.check()[0], 0)
        for target, error in [('absent.md', 'missing path'), ('guide.md#absent', 'missing anchor')]:
            with self.subTest(target=target):
                self.write('README.md', f'[guide]({target})\n')
                self.assertIn(error, self.check()[1])

    def test_fences_and_references(self):
        for text, error in [('```rust\n', 'unclosed code fence'),
                            ('[read][absent]\n', 'undefined reference'),
                            ('[a]: guide.md\n[A]: guide.md\n', 'duplicate reference definition')]:
            with self.subTest(text=text):
                self.write('README.md', text)
                self.assertIn(error, self.check()[1])
        self.write('README.md', '```text\n[hidden](absent.md)\n```\n')
        self.assertEqual(self.check()[0], 0)

    def test_root_index_accepts_local_links_only(self):
        self.write('README.md', '# Start\n')
        self.write('AGENTS.md', '[start](README.md#start)\n')
        self.assertEqual(self.check()[0], 0)
        for link in ('[web](https://example.org)', '<https://example.org>', '[mail](mailto:x@example.org)'):
            with self.subTest(link=link):
                self.write('AGENTS.md', link)
                self.assertIn('index link is not local', self.check()[1])

    def test_source_mentions_and_manifest_cases(self):
        for name in ('conduitd/src/lib.rs', 'conduitd/Cargo.toml', 'tools/check.py'):
            with self.subTest(name=name):
                source = self.write(name, '# spec/missing.yaml\n')
                self.assertIn(f'{name}:1: missing mentioned path', self.check()[1])
                source.unlink()
        self.write('conduitd/src/lib.rs', '// ROADMAP.md and spec/{name}.yaml\n')
        self.assertEqual(self.check()[0], 0)
        self.write('conformance/manifest.yaml', '  "case": "language/missing/case.yaml"\n')
        self.assertIn('missing case path language/missing/case.yaml', self.check()[1])
        self.write('conformance/language/missing/case.yaml', '{}\n')
        self.assertEqual(self.check()[0], 0)

    def test_walking_skips_plain_gitignore_paths(self):
        self.write('.gitignore', 'scratch/\nignored.md\n')
        self.write('scratch/broken.md', '[bad](absent.md)\n')
        self.write('nested/ignored.md', '[bad](absent.md)\n')
        self.write('target/broken.md', '[bad](absent.md)\n')
        self.assertEqual(self.check()[0], 0)
        self.write('visible.md', '[bad](absent.md)\n')
        self.assertEqual(self.check()[0], 1)

    def test_work_order_option_is_refused(self):
        code, output = self.check('--work-orders')
        self.assertEqual(code, 1)
        self.assertIn('usage:', output)

    def test_permalinks_check_objects_without_fetching(self):
        commit = 'a' * 40
        key = commit + ':guide.md'
        body = b'# Guide\n## Details\ntext\n'
        calls = []

        def git(*args):
            calls.append(args)
            if args == ('cat-file', '-e', commit + '^{commit}'):
                return subprocess.CompletedProcess(args, 0, b'')
            if args == ('cat-file', '-e', key):
                return subprocess.CompletedProcess(args, 0, b'')
            if args == ('cat-file', '-t', key):
                return subprocess.CompletedProcess(args, 0, b'blob\n')
            if args == ('show', key):
                return subprocess.CompletedProcess(args, 0, body)
            return subprocess.CompletedProcess(args, 1, b'')

        links = docs.Permalinks()
        with patch.object(links, 'git', side_effect=git):
            prefix = f'https://github.com/shrav-k/conduit/blob/{commit}/'
            for target, expected in [('guide.md#details', None), ('missing.md', 'missing permalink path'),
                                     ('guide.md#absent', 'missing permalink anchor'),
                                     ('guide.md#L1-L3', None), ('guide.md#L3-L2', 'missing permalink anchor'),
                                     ('guide.md#L4', 'missing permalink anchor')]:
                with self.subTest(target=target):
                    self.assertEqual(links.check(urlsplit(prefix + target)), expected)
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                result = links.check(urlsplit(prefix.replace(commit, 'b' * 40) + 'guide.md'))
            self.assertIsNone(result)
            self.assertIn('Notice: skipped repository permalinks', output.getvalue())
        self.assertTrue(all(args[0] in ('cat-file', 'show') for args in calls))


if __name__ == '__main__':
    unittest.main()
