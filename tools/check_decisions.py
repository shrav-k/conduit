#!/usr/bin/env python3
"""Check the working tree's in-force D-series log and the rules that cite it."""

from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
LOG = 'docs/decisions.md'
LOG_LIMIT = 64 * 1024
ENTRY_LIMIT = 3072
RULES_LIMIT = 12 * 1024
AGENTS_LIMIT = 150
HEADING = re.compile(r'^### D-([0-9]{2,3})\. (\S.*)$')
FIELD = re.compile(r'^- \*\*(Owner|Rule|From):\*\*\s*(.*)$', re.M)
CITATION = re.compile(r'\bD-([0-9]{2,3})\b')
ENDING = re.compile(r'\(([^()]*)\)\s+`(by review|checked: [^`]+|refused: [^`]+)`$')


def log_entries(text):
    """End an entry at the next heading, leaving section and appendix prose outside it."""
    entries, current, body = [], None, []
    for number, line in enumerate(text.splitlines(keepends=True), 1):
        if re.match(r'^#{1,3} ', line):
            if current is not None:
                entries.append((*current, ''.join(body)))
            current, body = None, []
            match = HEADING.fullmatch(line.rstrip('\r\n'))
            if match:
                current = (number, int(match[1]))
        if current is not None:
            body.append(line)
    if current is not None:
        entries.append((*current, ''.join(body)))
    return entries


def check_log(text):
    errors, numbers = [], set()
    if len(text.encode('utf-8')) > LOG_LIMIT:
        errors.append(f'{LOG}: exceeds {LOG_LIMIT} bytes')
    for line, heading in enumerate(text.splitlines(), 1):
        if heading.startswith('### D-') and not HEADING.fullmatch(heading):
            errors.append(f'{LOG}:{line}: invalid decision heading; expected ### D-NN. Title')
    for line, number, body in log_entries(text):
        label = f'{LOG}:{line}: D-{number:02}'
        if number in numbers:
            errors.append(f'{label}: duplicate number')
        numbers.add(number)
        if len(body.encode('utf-8')) > ENTRY_LIMIT:
            errors.append(f'{label}: exceeds {ENTRY_LIMIT} bytes')
        fields = list(FIELD.finditer(body))
        if [field[1] for field in fields] != ['Owner', 'Rule', 'From']:
            errors.append(f'{label}: expected Owner, Rule and From fields, once and in order')
            continue
        owner = body[fields[0].end(0):fields[1].start()]
        owner = fields[0][2] + owner
        if not re.search(r'"[^"\n]+"', owner):
            errors.append(f'{label}: Owner needs a double-quoted fragment')
        rule = fields[1][2] + body[fields[1].end(0):fields[2].start()]
        if not rule.strip():
            errors.append(f'{label}: Rule is empty')
        source, separator, tag = fields[2][2].partition(' · **Tag:**')
        if not source.strip() or not separator:
            errors.append(f'{label}: From needs a source and Tag on the same line')
        elif not re.match(r'(?:owner|default|reading)\b', tag.strip()):
            errors.append(f'{label}: Tag must start with owner, default or reading')
    return errors, numbers


def check_rules(text, numbers):
    errors, active = [], False
    if len(text.encode('utf-8')) > RULES_LIMIT:
        errors.append(f'HOW-WE-WORK.md: exceeds {RULES_LIMIT} bytes')
    for number, line in enumerate(text.splitlines(), 1):
        if line.startswith('## '):
            active = bool(re.match(r'^## [0-9]+\. ', line))
        if not active or not re.match(r'^[0-9]+\. ', line):
            continue
        label = f'HOW-WE-WORK.md:{number}'
        ending = ENDING.search(line)
        if not ending:
            errors.append(f'{label}: end with a D- citation and an enforcement label')
        else:
            cited = {int(n) for n in CITATION.findall(ending[1])}
            if not cited:
                errors.append(f'{label}: citation must name a D- entry')
            for missing in sorted(cited - numbers):
                errors.append(f'{label}: unknown D-{missing:02}')
            if ending[2].startswith('checked: '):
                path = ending[2][len('checked: '):]
                if not (ROOT / path).exists():
                    errors.append(f'{label}: missing checked path {path}')
        if re.search(r'\b[0-9]{4}-[0-9]{2}-[0-9]{2}\b', line):
            errors.append(f'{label}: a rule must not contain a date')
        if re.search(r'\bV-[0-9]', line):
            errors.append(f'{label}: a rule must not contain an order ID')
    return errors


def check():
    path = ROOT / LOG
    if not path.is_file():
        print(f'{LOG}: missing file')
        return 1
    errors, numbers = check_log(path.read_text(encoding='utf-8'))
    for name in ('AGENTS.md', 'HOW-WE-WORK.md'):
        path = ROOT / name
        if not path.is_file():
            errors.append(f'{name}: missing file')
            continue
        text = path.read_text(encoding='utf-8')
        if name == 'AGENTS.md':
            if len(text.splitlines()) > AGENTS_LIMIT:
                errors.append(f'{name}: exceeds {AGENTS_LIMIT} lines')
        else:
            errors.extend(check_rules(text, numbers))
    for error in errors:
        print(error)
    print(f'Errors: {len(errors)}')
    return int(bool(errors))


def main(argv):
    if argv:
        print('usage: python3 tools/check_decisions.py', file=sys.stderr)
        return 2
    return check()


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
