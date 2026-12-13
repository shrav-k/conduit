"""The D-series checker reads only its current tree, including rule citations."""

import contextlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

MODULE = Path(__file__).resolve().parents[1] / 'check_decisions.py'
spec = importlib.util.spec_from_file_location('decisions', MODULE)
decisions = importlib.util.module_from_spec(spec)
spec.loader.exec_module(decisions)


def entry(number='01', tag='owner'):
    return (f'### D-{number}. A decision\n'
            '- **Owner:** "Keep it."\n'
            '- **Rule:** Keep the current rule.\n'
            f'- **From:** item 1 · **Tag:** {tag}\n')


class DecisionsTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.root_patch = patch.object(decisions, 'ROOT', self.root)
        self.root_patch.start()
        self.addCleanup(self.root_patch.stop)
        self.write('docs/decisions.md', entry())
        self.write('AGENTS.md', '# Instructions\n')
        self.write('HOW-WE-WORK.md', '## 1. Rules\n1. Keep it. (D-01) `by review`\n')

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def run_check(self, args=()):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            code = decisions.main(list(args))
        return code, output.getvalue()

    def test_valid_tags_and_three_digit_number(self):
        self.write('docs/decisions.md', '# Header\n' + entry() + entry('102', 'default, proposed')
                   + entry('99', 'reading of the owner') + '## Appendix\nUnstructured prose.\n')
        self.assertEqual(self.run_check(), (0, 'Errors: 0\n'))

    def test_missing_log_is_the_only_diagnostic(self):
        (self.root / decisions.LOG).unlink()
        (self.root / 'AGENTS.md').unlink()
        self.assertEqual(self.run_check(), (1, 'docs/decisions.md: missing file\n'))

    def test_all_arguments_are_usage_errors(self):
        for args in (['--help'], ['HEAD'], ['old', 'new']):
            with self.subTest(args=args):
                self.assertEqual(self.run_check(args),
                                 (2, 'usage: python3 tools/check_decisions.py\n'))

    def test_duplicate_numbers_include_alternate_padding(self):
        self.write(decisions.LOG, entry() + entry('001'))
        self.assertIn('duplicate number', self.run_check()[1])

    def test_malformed_decision_heading_names_its_line(self):
        for heading in ('### D-7. Title', '### D-07 Title', '### D-07. ',
                        '### D-1000. Title', '### D-seven. Title'):
            with self.subTest(heading=heading):
                self.write(decisions.LOG, entry() + heading + '\nUnchecked body.\n')
                self.assertEqual(self.run_check(),
                                 (1, 'docs/decisions.md:5: invalid decision heading; '
                                  'expected ### D-NN. Title\nErrors: 1\n'))

    def test_fields_quote_tag_and_order_are_checked(self):
        good = entry()
        variants = [good.replace('- **Owner:** "Keep it."\n', ''),
                    good.replace('- **Rule:** Keep the current rule.\n', ''),
                    good.replace('- **From:** item 1 · **Tag:** owner\n', ''),
                    good.replace('"Keep it."', 'Keep it.'),
                    good.replace(' · **Tag:** owner', ''),
                    good.replace(' · **Tag:** owner', '\n**Tag:** owner'),
                    good.replace('**Tag:** owner', '**Tag:** decided'),
                    good.replace('**Tag:** owner', '**Tag:** ownership'),
                    good.replace('Keep the current rule.', ''),
                    good.replace('**From:** item 1', '**From:** '),
                    good.replace('**Owner:**', '**Rule:**').replace(
                        '**Rule:** Keep the current rule.', '**Owner:** "Keep it."')]
        for text in variants:
            with self.subTest(text=text):
                self.write(decisions.LOG, text)
                self.assertEqual(self.run_check()[0], 1)

    def test_byte_caps_and_line_cap(self):
        cases = [('AGENTS.md', '\n' * 151, '150 lines'),
                 ('HOW-WE-WORK.md', 'é' * 6145, '12288 bytes'),
                 (decisions.LOG, entry().replace('Keep the current rule.', 'é' * 1536), '3072 bytes'),
                 (decisions.LOG, '# Header\n' + 'é' * 32768, '65536 bytes')]
        for name, text, diagnostic in cases:
            with self.subTest(name=name):
                old = (self.root / name).read_text()
                self.write(name, text)
                self.assertIn(diagnostic, self.run_check()[1])
                self.write(name, old)

    def test_rules_accept_each_label_and_citation_annotations(self):
        self.write('tools/check.py', '')
        self.write('HOW-WE-WORK.md', '## 1. Rules\n'
                   '1. Check it. (D-01, reading) `checked: tools/check.py`\n'
                   '2. Refuse it. (D-01; a default) `refused: install`\n'
                   '## Appendix\n3. This is outside the numbered sections.\n')
        self.assertEqual(self.run_check()[0], 0)

    def test_rule_failures(self):
        for line, diagnostic in [
            ('1. Rule. (D-01)', 'enforcement label'),
            ('1. Rule. (DEC-001) `by review`', 'name a D- entry'),
            ('1. Rule. (D-02) `by review`', 'unknown D-02'),
            ('1. Rule. (D-01) `checked: absent.py`', 'missing checked path'),
            ('1. Rule on 2026-12-12. (D-01) `by review`', 'contain a date'),
            ('1. Rule for V-01a. (D-01) `by review`', 'contain an order ID'),
            ('1. Rule. (D-01) `by review` more', 'enforcement label')]:
            with self.subTest(line=line):
                self.write('HOW-WE-WORK.md', '## 1. Rules\n' + line + '\n')
                self.assertIn(diagnostic, self.run_check()[1])


if __name__ == '__main__':
    unittest.main()
