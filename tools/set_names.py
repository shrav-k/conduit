#!/usr/bin/env python3
"""Check or change the names the specification assigns.

The names (the core package's address, a document's `apiVersion`, the prefix of Conduit's
`_meta` keys, the names of what the input `identity` of `run.v1` carries, and the home folder variable)
are defined once, in spec/names.yaml, and written out in full wherever the specification uses
them. This tool keeps the two in step.

    python3 tools/set_names.py --check
        Verify that spec/ agrees with spec/names.yaml. Exit 1 if not. It reports:
          - a retired name, anywhere;
          - one of Conduit's `_meta` keys written with another prefix. The keys are read from
            spec/interface/implementation.yaml and spec/promises/logins.yaml, so a key
            added there is checked everywhere;
          - a value that looks like one of the three names and is not it: an `apiVersion`
            with another value; an address that ends as the core package's or the
            `apiVersion`'s does, or that begins with the repository, and is neither; and a
            key under the prefix, or a prefix close to it, that the specification does not
            define;
          - a name that appears nowhere;
          - a variable whose name begins as those of `identity` do, with `CONDUIT_`, and that
            is none of them nor an explicitly allowed CLI variable or build test switch.
        The name scan reads plain text. It takes a token of the form
        `<dotted name>/<key>` to be a `_meta` key, and an address whose last part is the
        core package's last part to be meant as the core package.

    python3 tools/set_names.py --domain example.org
    python3 tools/set_names.py --github owner/repo
    python3 tools/set_names.py --core-package A --api-version B --meta-prefix C
    python3 tools/set_names.py --identity certificateFile=cert.pem
        Show what would change. Add --write to rewrite every file under the given roots
        (default: spec, conformance, conduitd, packages) and spec/names.yaml itself. A variable
        of `identity` is rewritten wherever it stands as a whole word; a file of `identity`
        only where it is written in backticks, and not under spec/schemas/examples/, whose
        examples use a word such as `token` for other things. Each line in which a file name
        would change is shown, since a sentence may name another system's file of that name,
        such as Kubernetes' own `token`: read them before adding --write.

    python3 tools/set_names.py --write
        Generate the two promise indexes and the Markdown reading view. --check verifies
        their bytes without writing. Reading the promise records requires PyYAML.
"""
from __future__ import annotations

import argparse
import ast
import difflib
import functools
import html
import json
import pathlib
import re
import shlex
import subprocess
import sys

import yaml

ROOT = pathlib.Path(__file__).resolve().parent.parent
NAMES = ROOT / "spec" / "names.yaml"
KEYS = ("repository", "corePackage", "apiVersion", "metaPrefix")
# The run variables: identity's two (ruling 43, Q1), the home folder
# (INST-009) and the isolation variable, the Machine Type's `isolation` (IFC-057).
# FILE_KEYS below are the files in identity's directory.
VARIABLE_KEYS = ("controllerUrlVariable", "identityDirVariable", "homeDirVariable",
                 "isolationVariable")
# Round 5 of the re-audit (M86) renamed trustBundleFile to x509BundleFile: the trust bundle is
# that file and jwtBundleFile's.
FILE_KEYS = ("x509BundleFile", "jwtBundleFile", "controllerIdFile", "tokenFile",
             "certificateFile", "keyFile")
IDENTITY_KEYS = VARIABLE_KEYS + FILE_KEYS
VARIABLE = re.compile(r"[A-Z][A-Z0-9]*_[A-Z0-9_]*[A-Z0-9]")
FILE_NAME = re.compile(r"[A-Za-z0-9_][A-Za-z0-9._-]*")
# A file name of `identity` may be a common word, such as `token`, which the examples also use
# for other things. It is counted and rewritten only where it is written in backticks, and not
# under this directory.
EXAMPLES = ROOT / "spec" / "schemas" / "examples"
DEFAULT_ROOTS = ("spec", "conformance", "conduitd", "packages")
TEXT_SUFFIXES = {".yaml", ".yml", ".md", ".json", ".rs", ".toml", ".txt"}
# The interface defines Conduit's `_meta` keys; the login promises define usage and guard keys.
INTERFACE = ROOT / "spec" / "interface" / "implementation.yaml"
# Prefixes of `_meta` keys that are not Conduit's: the Model Context Protocol's own.
FOREIGN_META_PREFIXES = ("io.modelcontextprotocol/",)
# Build-only switches are not run identity variables. Keep this exception exact so
# other CONDUIT_ spellings, including identity typos, still fail the check.
BUILD_TEST_VARIABLES = {"CONDUIT_TEST_NPM", "CONDUIT_TEST_TARGET_CACHE", "CONDUIT_VECTOR_THREADS"}
# Names the CLI's per-user directory (order 243, K3's O8).
CLI_VARIABLES = {"CONDUIT_CONFIG_DIR"}
# A run of characters that can make up a name, a reference or a path.
TOKEN = re.compile(r"[A-Za-z0-9._/#:-]+")
DNS_NAME = re.compile(r"[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+")
# A key, or the name of an extension, after the prefix: a word, or words joined by hyphens,
# as in the extension `implementation-interface`.
WORD = re.compile(r"[A-Za-z][A-Za-z0-9]*(?:-[A-Za-z0-9]+)*")
API_VERSION_VALUE = re.compile(r"\bapiVersion: *['\"]?([^\s,}`'\"]+)")
# How close a dotted prefix must be to the current one to count as a misspelling of it.
CLOSE = 0.8


def read_names() -> tuple[dict[str, str], list[tuple[str, tuple[str, ...]]]]:
    names: dict[str, str] = {}
    retired: list[tuple[str, tuple[str, ...]]] = []
    in_retired = False
    for raw in NAMES.read_text().splitlines():
        line = raw.split("#", 1)[0].rstrip() if raw.lstrip().startswith("#") else raw.rstrip()
        if not line.strip():
            continue
        if in_retired and line.lstrip().startswith("- "):
            entry = line.split("- ", 1)[1].strip()
            name, separator, paths = entry.partition(" @ ")
            retired.append((name, tuple(paths.split()) if separator else ()))
            continue
        in_retired = False
        key, _, value = line.partition(":")
        key, value = key.strip(), value.strip()
        if key == "retired":
            in_retired = True
        elif key in KEYS + IDENTITY_KEYS:
            names[key] = value
    missing = [k for k in KEYS + IDENTITY_KEYS if not names.get(k)]
    if missing:
        sys.exit(f"{NAMES}: missing {', '.join(missing)}")
    return names, retired


def occurrence(key: str, name: str) -> re.Pattern:
    """Where a name of `identity` stands: a variable as a whole word, not inside a longer one;
    a file name only in backticks."""
    if key in VARIABLE_KEYS:
        return re.compile(r"(?<![A-Za-z0-9_])" + re.escape(name) + r"(?![A-Za-z0-9_])")
    return re.compile("`" + re.escape(name) + "`")


def counts_for(key: str, path: pathlib.Path) -> bool:
    return key in VARIABLE_KEYS or EXAMPLES not in path.parents


def reverse_dns(host_and_path: str) -> str:
    host, _, path = host_and_path.partition("/")
    labels = list(reversed(host.split("."))) + [p for p in path.split("/") if p]
    return ".".join(labels) + "/"


def derive(args: argparse.Namespace, old: dict[str, str]) -> dict[str, str]:
    new = dict(old)
    version = old["apiVersion"].rsplit("/", 1)[1]
    base = None
    if args.domain:
        base = args.domain.strip("/")
        new["metaPrefix"] = reverse_dns(base)
    if args.github:
        owner, _, repo = args.github.strip("/").partition("/")
        if not owner or not repo:
            sys.exit("--github takes owner/repo")
        base = f"github.com/{owner}/{repo}"
        # The Model Context Protocol registry's namespace for publishers verified through GitHub.
        new["metaPrefix"] = f"io.github.{owner}.{repo}/"
    if base:
        new["repository"] = base
        new["corePackage"] = f"{base}/core"
        new["apiVersion"] = f"{base}/{version}"
    if args.core_package:
        new["corePackage"] = args.core_package
    if args.api_version:
        new["apiVersion"] = args.api_version
    if args.meta_prefix:
        new["metaPrefix"] = args.meta_prefix if args.meta_prefix.endswith("/") else args.meta_prefix + "/"
    return new


def read(p: pathlib.Path) -> str:
    """The text of a file as UTF-8. A byte that is not UTF-8, as in the example under
    spec/schemas/examples/invalid/ that shows such a file rejected (SUB-005), is kept as it is,
    so that a file written back holds the same bytes but for the names changed."""
    return p.read_text(encoding="utf-8", errors="surrogateescape")


def write_back(p: pathlib.Path, text: str) -> None:
    p.write_text(text, encoding="utf-8", errors="surrogateescape")


def files(roots: list[str]) -> list[pathlib.Path]:
    out = []
    for r in roots:
        base = ROOT / r
        if not base.exists():
            continue
        for p in sorted(base.rglob("*")):
            if p.is_file() and p.suffix in TEXT_SUFFIXES and "target" not in p.relative_to(ROOT).parts:
                out.append(p)
    return out


def meta_sources() -> list[pathlib.Path]:
    """The interface and the login promises moved out of it by V-02."""
    logins = ROOT / "spec" / "promises" / "logins.yaml"
    return [INTERFACE] + ([logins] if logins.exists() else [])


def meta_keys(prefix: str) -> list[str]:
    """The names of Conduit's `_meta` keys in the interface and login promises."""
    if not INTERFACE.exists():
        sys.exit(f"{INTERFACE}: missing; the `_meta` keys are read from it")
    found = [key for source in meta_sources()
             for key in re.findall(re.escape(prefix) + "(" + WORD.pattern + ")", source.read_text())]
    keys = sorted(set(found))
    if not keys:
        sys.exit(f"{INTERFACE}: no `_meta` key with the prefix {prefix!r}")
    return keys


def look_alikes(token: str, names: dict[str, str], keys: list[str], in_interface: bool) -> list[str]:
    """Say why a token looks like one of the three names without being it."""
    core, api, prefix, repo = names["corePackage"], names["apiVersion"], names["metaPrefix"], names["repository"]
    if "://" in token:  # A URL is not a name.
        return []
    token = token.rstrip(".:")
    head = token.split("#", 1)[0]
    if not head or head in (core, api, repo, prefix):
        return []
    first, slash, rest = head.partition("/")
    if not slash or not DNS_NAME.fullmatch(first):
        return []
    # One dotted name, then one word or nothing: the shape of a `_meta` key.
    if "/" not in rest:
        if first + "/" == prefix:
            if rest not in keys:
                sources = ", ".join(str(source.relative_to(ROOT)) for source in meta_sources())
                return [f"{head!r} is not a `_meta` key that {sources} defines"]
            return []
        if first + "/" in FOREIGN_META_PREFIXES:
            return []
        if rest in keys:
            return [f"`_meta` key {head!r} does not use {prefix!r}"]
        if rest == "" or WORD.fullmatch(rest):
            if in_interface and rest:
                # In the interface file a dotted name and one word is a `_meta` key.
                return [f"{head!r} is read as a `_meta` key, and does not use {prefix!r}"]
            if difflib.SequenceMatcher(None, first + "/", prefix).ratio() >= CLOSE:
                return [f"{head!r} looks like the prefix {prefix!r} and differs from it"]
        if rest == "":
            return []
    # An address: a host part and a path.
    last = head.rsplit("/", 1)[1]
    if last == core.rsplit("/", 1)[1]:
        return [f"{head!r} looks like the core package's address {core!r} and differs from it"]
    if last == api.rsplit("/", 1)[1]:
        return [f"{head!r} looks like the `apiVersion` {api!r} and differs from it"]
    if head.startswith(repo + "/"):
        return [f"{head!r} begins with the repository {repo!r} and is neither {core!r} nor {api!r}"]
    return []


def check(roots: list[str]) -> int:
    names, retired = read_names()
    keys = meta_keys(names["metaPrefix"])
    definition_sources = meta_sources()
    retired_patterns = [(name, paths, re.compile(
        r"(?<![A-Za-z0-9_])" + re.escape(name) + r"(?![A-Za-z0-9_])"))
        for name, paths in retired]
    errors = []
    seen = {k: 0 for k in ("corePackage", "apiVersion", "metaPrefix")}
    identity = {k: 0 for k in IDENTITY_KEYS}
    variables = {names[k] for k in VARIABLE_KEYS}
    stems = {v.split("_", 1)[0] + "_" for v in variables}
    for p in files(roots):
        if p == NAMES or p.relative_to(ROOT).as_posix() in VIEWS:
            continue
        text = read(p)
        rel = p.relative_to(ROOT)
        for k in seen:
            seen[k] += text.count(names[k])
        for k in identity:
            if counts_for(k, p):
                identity[k] += len(occurrence(k, names[k]).findall(text))
        for n, line in enumerate(text.splitlines(), 1):
            found = []
            for m in VARIABLE.finditer(line):
                token = m.group(0)
                if (any(token.startswith(s) for s in stems)
                        and token not in variables and token not in BUILD_TEST_VARIABLES
                        and token not in CLI_VARIABLES):
                    found.append(f"variable {token!r} begins as those of `identity` do and is "
                                 f"neither {' nor '.join(sorted(variables))}")
            for old, paths, pattern in retired_patterns:
                if (not paths or rel.as_posix().startswith(paths)) and pattern.search(line):
                    found.append(f"retired name {old!r}")
            # The value of an `apiVersion` key, wherever a document is written out.
            for m in API_VERSION_VALUE.finditer(line):
                value = m.group(1).rstrip(".")
                if value != names["apiVersion"] and not value.startswith(("{", "<", "$")):
                    found.append(f"`apiVersion` is {value!r}, not {names['apiVersion']!r}")
            for m in TOKEN.finditer(line):
                found.extend(look_alikes(m.group(0), names, keys, p in definition_sources))
            for message in dict.fromkeys(found):
                errors.append(f"{rel}:{n}: {message}")
    for k, count in list(seen.items()) + list(identity.items()):
        if count == 0:
            errors.append(f"spec/names.yaml: {k} = {names[k]!r} appears nowhere under {', '.join(roots)}")
    for e in errors:
        print(e)
    print(f"Names: corePackage x{seen['corePackage']}, apiVersion x{seen['apiVersion']}, "
          f"metaPrefix x{seen['metaPrefix']}; run variables and identity files, "
          + ", ".join(f"{names[k]} x{identity[k]}" for k in IDENTITY_KEYS)
          + f". Errors: {len(errors)}")
    return 1 if errors else 0


def change(new: dict[str, str], roots: list[str], write: bool) -> int:
    old, retired = read_names()
    # Longest first, so that the repository name does not rewrite part of a longer name.
    pairs = sorted(((old[k], new[k]) for k in KEYS if old[k] != new[k]), key=lambda p: -len(p[0]))
    renamed = [(old[k], new[k]) for k in IDENTITY_KEYS if old[k] != new[k]]
    if not pairs and not renamed:
        print("Nothing to change.")
        return 0
    for o, n in pairs + renamed:
        print(f"  {o}  ->  {n}")
    total = 0
    for p in files(roots):
        text = read(p)
        out = text
        if p == NAMES or p.relative_to(ROOT).as_posix() in VIEWS:
            continue
        hits = 0
        for o, n in pairs:
            hits += out.count(o)
            out = out.replace(o, n)
        for k in IDENTITY_KEYS:
            if old[k] != new[k] and counts_for(k, p):
                pattern = occurrence(k, old[k])
                if k in FILE_KEYS:
                    # A file name may also be another system's, such as Kubernetes' own
                    # `token`: each line is shown, to be read before --write.
                    for n, line in enumerate(out.splitlines(), 1):
                        if pattern.search(line):
                            print(f"    {p.relative_to(ROOT)}:{n}: {line.strip()}")
                replacement = new[k] if k in VARIABLE_KEYS else f"`{new[k]}`"
                out, count = pattern.subn(replacement, out)
                hits += count
        if out != text:
            total += hits
            print(f"{'rewrote' if write else 'would rewrite'} {p.relative_to(ROOT)} ({hits})")
            if write:
                write_back(p, out)
    if write:
        text = NAMES.read_text()
        for k in KEYS + IDENTITY_KEYS:
            text = re.sub(rf"(?m)^{k}: .*$", f"{k}: {new[k]}", text)
        # Retire the old repository name and the old prefix; the longer names contain them.
        # A name that is current again is no longer retired.
        current = {new["repository"], new["metaPrefix"].rstrip("/")}
        keep = [(name, paths) for name, paths in retired if name not in current]
        for o in (old["repository"], old["metaPrefix"].rstrip("/")):
            if o not in current and (o, ()) not in keep:
                keep.append((o, ()))
        head = text.split("\nretired:", 1)[0].rstrip("\n")
        text = head + "\nretired:\n" + "".join(
            f"  - {name}" + (" @ " + " ".join(paths) if paths else "") + "\n"
            for name, paths in keep)
        NAMES.write_text(text)
        print(f"Updated {NAMES.relative_to(ROOT)}. {total} occurrences rewritten.")
        return check(roots)
    print(f"{total} occurrences would be rewritten. Add --write to apply.")
    return 0


PROMISE_DEFINITION = re.compile(r"^[ \t]*-[ \t]+id:[ \t]+([A-Z]+-[0-9]{3})[ \t]*(?:#.*)?$", re.M)
PROMISE_TAG = "pre-v0-reset"


def check_promise_ids(base: str = "origin/main") -> int:
    """Refuse reuse of retired promise IDs, using definitions rather than citations."""
    def git(*args):
        return subprocess.run(["git", *args], cwd=ROOT, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, check=False)

    try:
        tag = git("rev-parse", "--verify", f"{PROMISE_TAG}^{{commit}}")
        if tag.returncode:
            print(f"Promise IDs: cannot read tag {PROMISE_TAG}")
            return 1
        merge = git("merge-base", "HEAD", base)
        if merge.returncode:
            print(f"Promise IDs: cannot read merge base of HEAD with {base}")
            return 1
        tag_ref = tag.stdout.decode("ascii").strip()
        base_ref = merge.stdout.decode("ascii").strip()

        def definitions_at(ref):
            result = git("grep", "-a", "-h", "-E",
                         r"^[[:blank:]]*-[[:blank:]]+id:[[:blank:]]+[A-Z]+-[0-9]{3}([[:blank:]]*(#.*)?)?$",
                         ref, "--", "spec")
            if result.returncode not in (0, 1):
                raise ValueError(f"cannot read promise definitions at {ref}")
            return set(PROMISE_DEFINITION.findall(result.stdout.decode("utf-8")))

        tag_defined = definitions_at(tag_ref)
        base_defined = definitions_at(base_ref)
        mentions = git("grep", "-a", "-h", "-o", "-w", "-E",
                       r"[A-Z]+-[0-9]{3}", tag_ref, "--")
        if mentions.returncode not in (0, 1):
            raise ValueError(f"cannot read IDs at tag {PROMISE_TAG}")
        tag_seen = set(mentions.stdout.decode("ascii").splitlines())
    except (OSError, UnicodeError, ValueError) as error:
        print(f"Promise IDs: tag {PROMISE_TAG}, merge base HEAD/{base}: {error}")
        return 1

    found = {}
    errors = 0
    kept = 0
    for path in sorted((ROOT / "spec").rglob("*")):
        if not path.is_file():
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except UnicodeError:
            continue
        except OSError:
            print(f"{path.relative_to(ROOT)}: cannot read promise definitions")
            errors += 1
            continue
        for match in PROMISE_DEFINITION.finditer(text):
            key = match[1]
            location = f"{path.relative_to(ROOT)}:{text.count(chr(10), 0, match.start()) + 1}"
            reason = None
            if key in found:
                reason = f"defined twice; first definition at {found[key]}"
            elif re.fullmatch(r"TPL-1[0-9]{2}", key) and key not in base_defined:
                reason = f"TPL-1NN is reserved; ID is not defined at the merge base with {base}"
            elif key in tag_seen and not (key in tag_defined and key in base_defined):
                reason = f"ID occurs at {PROMISE_TAG} but is not defined there and at the merge base with {base}; retired IDs cannot be reused"
            found.setdefault(key, location)
            if reason:
                print(f"{location}: {key}: {reason}. Keep one definition and take the next unused number for a new promise (D-50)")
                errors += 1
            elif key in tag_defined and key in base_defined:
                kept += 1
    print(f"Promise IDs: {len(found)} definitions, {kept} kept, {len(found) - kept} new; Errors: {errors}")
    return int(errors != 0)


# All change checks share one merge base and one view of the working tree.
GIT_TEXT = ('--no-color', '--no-ext-diff', '--text', '--no-textconv',
            '--src-prefix=a/', '--dst-prefix=b/')
PROMISE_WORD = re.compile(r'\b[A-Z]+-[0-9]{3}\b')
ORDER_WORD = re.compile(r'\bV-[0-9]{2}[a-z]*(?:-[a-z](?![A-Za-z0-9]))?(?![A-Za-z0-9])')
DECISION_CHECKS = 'conduitd/crates/conformance/src/checks.rs'
REGISTER_RULE = 'conformance/owed/README.md'


def git_read(*args, empty_ok=False):
    command = ['git', '--no-optional-locks', '-c', 'core.quotePath=false',
               '-c', 'color.ui=false', *args]
    result = subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode and not (empty_ok and result.returncode == 1):
        stderr = result.stderr.decode('utf-8', errors='replace').splitlines()
        detail = stderr[0] if stderr else f'exit {result.returncode}, no diagnostic'
        repair = (f'fetch it: git fetch origin tag {PROMISE_TAG}'
                  if f'{PROMISE_TAG}^{{commit}}' in args else 'check the repository and references')
        raise ValueError(f'{shlex.join(command)} failed: {detail}; {repair} ({REGISTER_RULE})')
    return result.stdout.decode('utf-8', errors='surrogateescape')


def document_rule(path):
    if path.startswith('conformance/owed/'):
        return REGISTER_RULE
    if path.startswith('conformance/expected-failures/'):
        return 'conformance/README.md#expected-failures'
    return 'conformance/README.md'


def changelog(path):
    parts = pathlib.PurePosixPath(path).parts
    return (path.endswith('.md') and len(parts) >= 3 and parts[-2] == 'changes'
            and ((len(parts) == 3 and parts[0] in ('spec', 'conduitd'))
                 or (len(parts) == 4 and parts[0] == 'packages')))


class PromiseTree:
    def __init__(self, ref=None):
        self.ref = ref
        self.texts = {}
        self.blobs = {}
        if ref:
            for entry in git_read('ls-tree', '-rz', ref).split('\0'):
                if entry:
                    metadata, path = entry.split('\t', 1)
                    self.blobs[path] = metadata.split()[2]
            self.paths = set(self.blobs)
            lines = git_read('grep', '-a', '-n', '-E',
                             r'^[[:blank:]]*-[[:blank:]]+id:[[:blank:]]+[A-Z]+-[0-9]{3}([[:blank:]]*(#.*)?)?$',
                             ref, '--', 'spec', empty_ok=True)
            self.defined = {}
            for line in lines.splitlines():
                match = re.fullmatch(r'(.*?):([0-9]+):(.*)', line[len(ref) + 1:])
                definition = PROMISE_DEFINITION.fullmatch(match[3]) if match else None
                if definition is None:
                    raise ValueError(f'spec/: cannot read a promise definition at {ref}; '
                                     'write a definition as - id: PREFIX-NNN (CONTRIBUTING rule 1)')
                self.defined[definition[1]] = (match[1], int(match[2]))
        else:
            self.paths = {p for p in git_read('ls-files', '-z', '--cached', '--others',
                                             '--exclude-standard').split('\0')
                          if p and (ROOT / p).is_file()}
            self.defined = {}
            for path in sorted((ROOT / 'spec').rglob('*')):
                if not path.is_file():
                    continue
                name = path.relative_to(ROOT).as_posix()
                for match in PROMISE_DEFINITION.finditer(self.text(name)):
                    self.defined[match[1]] = (name, self.text(name).count('\n', 0, match.start()) + 1)

    def text(self, path):
        if path not in self.texts:
            if self.ref:
                self.texts[path] = git_read('show', *GIT_TEXT, f'{self.ref}:{path}')
            else:
                try:
                    self.texts[path] = (ROOT / path).read_text(encoding='utf-8')
                except UnicodeError:
                    self.texts[path] = ''  # Binary files cannot define or cite promises.
        return self.texts[path]

    def document(self, path):
        try:
            value = json.loads(self.text(path))
            if not isinstance(value, dict):
                raise ValueError('expected an object')
            return value
        except (OSError, ValueError) as error:
            where = f' at {self.ref}' if self.ref else ''
            raise ValueError(f'{path}{where}: cannot read JSON: {error}; '
                             f'write a JSON object ({document_rule(path)})') from error

    def fragments(self, folder, member):
        result = {}
        for path in sorted(self.paths):
            if pathlib.PurePosixPath(path).parent.as_posix() != folder or not path.endswith('.yaml'):
                continue
            rows = self.document(path).get(member)
            if not isinstance(rows, list) or any(not isinstance(row, dict) for row in rows):
                raise ValueError(f'{path}: cannot read {member}; '
                                 f'write a list of rows ({document_rule(path)})')
            result[path] = rows
        return result

    def cases(self):
        result = {}
        for path in sorted(self.paths):
            if not path.startswith('conformance/') or not path.endswith('/index.yaml'):
                continue
            rows = self.document(path).get('cases')
            if not isinstance(rows, list):
                raise ValueError(f'{path}: cannot read cases; '
                                 f'write the index entries ({document_rule(path)})')
            for row in rows:
                if (not isinstance(row, dict) or not isinstance(row.get('id'), str)
                        or not isinstance(row.get('case'), str)
                        or not isinstance(row.get('promises'), list)
                        or any(not isinstance(key, str) for key in row['promises'])):
                    raise ValueError(f'{path}: cannot read case id, case or promises; '
                                     f'repair the index entry ({document_rule(path)})')
                folder = (pathlib.PurePosixPath('conformance') / row['case']).parent.as_posix() + '/'
                for key in row['promises']:
                    result.setdefault(key, set()).add((row['id'], folder))
        return result


class PromiseChange:
    def __init__(self, base='origin/main'):
        if git_read('rev-parse', '--is-shallow-repository').strip() == 'true':
            raise ValueError('the clone is shallow; these checks read every commit since '
                             f'{PROMISE_TAG}; run git fetch --unshallow ({REGISTER_RULE})')
        self.base = git_read('merge-base', 'HEAD', base).strip()
        self.before = PromiseTree(self.base)
        self.after = PromiseTree()
        self.tag = PromiseTree(git_read('rev-parse', '--verify', f'{PROMISE_TAG}^{{commit}}').strip())
        self.added = []
        self.changed = set()
        # NUL-delimited paths retain whitespace and quotes in filenames.
        status = iter(git_read('diff', *GIT_TEXT, '--name-status', '-z', '-M', self.base).split('\0'))
        for kind in status:
            if not kind:
                continue
            path = next(status)
            if kind.startswith(('R', 'C')):
                path = next(status)
            if kind != 'D':
                self.changed.add(path)
        path, number, remaining = None, 0, 0
        for line in git_read('diff', *GIT_TEXT, '-U0', '-M', self.base).split('\n'):
            if remaining and line.startswith('+'):
                self.added.append((path, number, line[1:]))
                number += 1
                remaining -= 1
            elif line.startswith('+++ '):
                value = line[4:]
                if value.startswith('"'):
                    value = ast.literal_eval(value)
                else:
                    value = value.rstrip('\t')
                path = value[2:] if value.startswith('b/') else None
            elif line.startswith('@@ '):
                hunk = re.search(r'\+([0-9]+)(?:,([0-9]+))?', line)
                number, remaining = int(hunk[1]), int(hunk[2] or '1')
            elif remaining and line.startswith(' '):
                number += 1
                remaining -= 1
        missing = {blob for name, blob in self.before.blobs.items() if not (ROOT / name).exists()}
        for path in git_read('ls-files', '-z', '--others', '--exclude-standard').split('\0'):
            if not path or not (ROOT / path).is_file():
                continue
            self.changed.add(path)
            if git_read('hash-object', '--', path).strip() not in missing:
                text = (ROOT / path).read_bytes().decode('utf-8', errors='surrogateescape')
                lines = text.removesuffix('\n').split('\n') if text else []
                self.added.extend((path, n, line) for n, line in enumerate(lines, 1))
        self.old_cases = self.before.cases()
        self.cases = self.after.cases()
        self.old_owed = self.before.fragments('conformance/owed', 'promises')
        self.owed = self.after.fragments('conformance/owed', 'promises')
        self.expected = self.after.fragments('conformance/expected-failures', 'cases')
        self.old_policy = self.before.document('conformance/manifest.yaml').get('newPromisesOwed')
        self.policy = self.after.document('conformance/manifest.yaml').get('newPromisesOwed')

    @functools.cached_property
    def historical_ids(self):
        history = git_read('log', *GIT_TEXT, '--format=', '-p', '-U0', '--no-renames',
                           f'{PROMISE_TAG}..{self.base}', '--', 'spec')
        return set(self.tag.defined) | set(PROMISE_DEFINITION.findall(
            '\n'.join(line[1:] for line in history.split('\n') if line.startswith('+'))))


def report(label, counts, errors):
    for error in errors:
        print(error)
    print(f'{label}: {counts}; Errors: {len(errors)}')
    return int(bool(errors))


def check_retired_promises(change):
    ever = change.historical_ids
    # V-02 already refuses every tag mention (including definitions) and new TPL-1NN IDs.
    tag_seen = set(git_read('grep', '-a', '-h', '-o', '-w', '-E', r'[A-Z]+-[0-9]{3}',
                            change.tag.ref, '--', empty_ok=True).splitlines())
    retired = ever - change.before.defined.keys() - tag_seen
    errors = []
    for key in sorted(retired & change.after.defined.keys()):
        path, line = change.after.defined[key]
        errors.append(f'{path}:{line}: {key}: defined on main since pre-v0-reset and deleted since; '
                      'an ID is never reused (CONTRIBUTING rule 2; D-50); take the next number '
                      'never used under its prefix')
    # A gap below a family's high-water mark stays closed, even without a
    # definition there. The historical TPL-1NN series is a separate, closed block.
    used = ever | tag_seen | change.before.defined.keys()
    highest = {}
    for key in used:
        family, number = key.split('-')
        if family != 'TPL' or int(number) < 100:
            highest[family] = max(highest.get(family, 0), int(number))
    for key in sorted(change.after.defined.keys() - used):
        family, number = key.split('-')
        expected = highest.get(family, 0) + 1
        if int(number) != expected or (family == 'TPL' and expected >= 100):
            path, line = change.after.defined[key]
            repair = (f'take {family}-{expected:03}' if family != 'TPL' or expected < 100
                      else 'the TPL series below 100 is exhausted')
            errors.append(f'{path}:{line}: {key}: leave gaps closed, {repair} '
                          '(CONTRIBUTING rule 2, D-50)')
        else:
            highest[family] = expected
    removed = change.before.defined.keys() - change.after.defined.keys()
    named = {key for path, _, line in change.added if changelog(path) and line.startswith('- Removed:')
             for key in PROMISE_WORD.findall(line)}
    for key in sorted(removed - named):
        path, line = change.before.defined[key]
        errors.append(f'{path}:{line}: {key}: defined at the merge base and deleted by this change, '
                      'and no `- Removed:` line in its changelog fragments names it; add '
                      f'`- Removed: {key} → NEW (D-NN).` or `- Removed: {key}; nothing replaces it '
                      '(D-NN).` to its changelog fragment (CONTRIBUTING rule 3)')
    return report('Retired promises', f'{len(retired)} retired since the tag, {len(removed)} removed', errors)


def rust_code(text):
    """Blank comments while preserving strings and offsets, including nested block comments."""
    token = re.compile(r'//[^\n]*|/\*|r(\#*)"|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])\'', re.S)
    parts, start, position = [], 0, 0
    while True:
        match = token.search(text, position)
        if not match:
            break
        end = match.end()
        if match[0] == '/*':
            depth = 1
            while depth and end < len(text):
                next_mark = re.search(r'/\*|\*/', text[end:])
                if not next_mark:
                    end = len(text)
                    break
                depth += 1 if next_mark[0] == '/*' else -1
                end += next_mark.end()
        elif match[0].startswith('r'):
            close = text.find('"' + match[1], end)
            end = len(text) if close < 0 else close + 1 + len(match[1])
        if match[0].startswith(('//', '/*')):
            parts.extend([text[start:match.start()], re.sub(r'[^\n]', ' ', text[match.start():end])])
            start = end
        position = end
    return ''.join(parts) + text[start:]


def rust_ids(text):
    # Whole regular or raw string literals; an ID inside a longer message is not a citation.
    literal = re.compile(r'r(\#*)"(.*?)"\1|"((?:\\.|[^"\\])*)"|\'(?:\\.|[^\'\\])\'', re.S)
    return [(match[2] if match[1] is not None else match[3], match.start())
            for match in literal.finditer(rust_code(text))
            if re.fullmatch(r'[A-Z]+-[0-9]{3}', (match[2] if match[1] is not None else match[3]) or '')]


def decision_list(text):
    """None means absent; a declaration with an unreadable initializer always fails."""
    code = rust_code(text)
    declaration = re.search(r'\bconst\s+DELETED_DECISION_PROMISES\b', code)
    if declaration is None:
        return None
    location = f'{DECISION_CHECKS}:{text.count(chr(10), 0, declaration.start()) + 1}'
    refusal = (f'{location}: DELETED_DECISION_PROMISES: its initializer cannot be read; '
               'write an array reference of whole promise-ID string literals, '
               f'such as &["PREFIX-001"], or remove the unused constant ({REGISTER_RULE})')
    constant = re.match(r'const\s+DELETED_DECISION_PROMISES\b[^=;]*=\s*&\s*\[(.*?)\]\s*;',
                        code[declaration.start():], re.S)
    if constant is None:
        raise ValueError(refusal)
    literal = re.compile(r'\s*(?:"([A-Z]+-[0-9]{3})"|r(\#*)"([A-Z]+-[0-9]{3})"\2)\s*(?:,|$)')
    body, position, entries = constant[1], 0, {}
    while body[position:].strip():
        match = literal.match(body, position)
        if match is None:
            raise ValueError(refusal)
        group = 1 if match[1] is not None else 3
        offset = declaration.start() + constant.start(1) + match.start(group)
        entries[match[group]] = text.count('\n', 0, offset) + 1
        position = match.end()
    return entries


def check_added_citations(change):
    errors, entries = [], {}
    gone = False
    if DECISION_CHECKS not in change.after.paths:
        errors.append(f'{DECISION_CHECKS}: the runner list file is missing; re-point its reader '
                      f'in tools/set_names.py if it moved ({REGISTER_RULE})')
    else:
        text = change.after.text(DECISION_CHECKS)
        try:
            parsed = decision_list(text)
            gone = parsed is None
            entries = parsed or {}
        except ValueError as error:
            errors.append(str(error))
        cited = set()
        for path in sorted(change.after.paths):
            if (path.startswith('conduitd/crates/') and path.endswith('.rs')
                    and not path.startswith('conduitd/crates/conformance/')):
                cited.update(key for key, _ in rust_ids(change.after.text(path)))
        for key in sorted(entries.keys() - cited):
            errors.append(f'{DECISION_CHECKS}:{entries[key]}: {key}: no code cites it any more; '
                          f'delete the entry ({REGISTER_RULE})')
    families = {key.split('-')[0] for key in (change.historical_ids | change.before.defined.keys()
                                               | change.after.defined.keys())}
    def lines():
        for path in sorted(change.after.paths):
            if path.startswith(('spec/', 'conformance/')) and not changelog(path):
                # Keep byte offsets at LF boundaries, even beside malformed example bytes.
                for n, line in enumerate((ROOT / path).read_bytes().split(b'\n'), 1):
                    yield path, n, line.decode('utf-8', errors='surrogateescape')
        for path, n, line in change.added:
            if path.startswith('conduitd/'):
                yield path, n, line

    citations = 0
    for path, line, text in lines():
        if changelog(path):
            continue
        for key in sorted(set(PROMISE_WORD.findall(text))):
            if key.split('-')[0] not in families:
                continue
            citations += 1
            if key in change.after.defined or (path.startswith('conduitd/') and key in entries):
                continue
            errors.append(f'{path}:{line}: {key}: cited and not defined; cite a defined promise, '
                          'or cut the clause (CONTRIBUTING rules 6, 7)')
    listing = 'runner list is gone' if gone else f'{len(entries)} runner list entries'
    return report('Promise citations', f'{citations} citations, {listing}', errors)


def plan_orders(text):
    section = re.search(r'(?ms)^## 2\. The orders\s*\n(.*?)(?=^## |\Z)', text)
    orders, state, tables = {}, None, 0
    for line in section[1].splitlines() if section else []:
        if not line.startswith('|'):
            state = None
            continue
        cells = [cell.strip().replace('*', '') for cell in line.strip('|').split('|')]
        if cells[0] == 'ID':
            if 'State' not in cells:
                raise ValueError('an ID table has no State column')
            state, tables = cells.index('State'), tables + 1
        elif state is not None and not re.fullmatch(r'[-: ]+', cells[0]):
            if len(cells) <= state:
                raise ValueError(f'{cells[0]} has no State cell')
            orders[cells[0].lower()] = (cells[0], cells[state])
    if not tables:
        raise ValueError('section 2 has no table headed ID')
    return orders


def check_order_names(change):
    errors = []
    try:
        orders = plan_orders(change.after.text('PLAN.md'))
    except (OSError, ValueError) as error:
        return report('Order names', 'orders unreadable', [f'PLAN.md: {error}; '
                      f'write section 2 order tables with ID and State columns ({REGISTER_RULE})'])
    owed = {pathlib.PurePosixPath(path).stem.lower(): path for path in change.owed}
    for order, path in sorted(owed.items()):
        if order not in orders:
            errors.append(f'{path}: names no order in PLAN.md section 2; name the order that will '
                          f'give these promises their cases ({REGISTER_RULE})')
        elif orders[order][1].startswith('merged'):
            errors.append(f'{path}: names {orders[order][0]}, which PLAN.md section 2 marks merged; '
                          'clear each row with a case that can fail, or re-point it with a reason '
                          'to an order not yet merged, then delete the file (CONTRIBUTING rule 8)')
    for path, rows in change.expected.items():
        for row in rows:
            for order in ORDER_WORD.findall(str(row.get('reason', ''))):
                if order.lower() not in orders:
                    errors.append(f'{path}: {row.get("id", "case")}: {order}: reason names no order '
                                  f'in PLAN.md section 2; name an existing order ({REGISTER_RULE})')
    for path in sorted(change.changed):
        if not changelog(path):
            continue
        name = pathlib.PurePosixPath(path).name.lower()
        order = next((key for key in sorted(orders, key=lambda k: (-len(k), k))
                      if name.startswith(key + '-')), None)
        if order is None:
            errors.append(f'{path}: its name starts with no order ID in PLAN.md section 2; name it '
                          'changes/<order>-<subject>.md for the order that writes it (HOW-WE-WORK rule 42)')
        elif order in owed:
            fragment = owed[order]
            errors.append(f'{path}: order {orders[order][0]} writes its changelog while {fragment} '
                          f'lists {len(change.owed[fragment])} promises; clear each row with a case '
                          'that can fail, or re-point it to another PLAN.md order with a reason, '
                          'then delete the file (CONTRIBUTING rule 8)')
    return report('Order names', f'{len(orders)} orders, {len(owed)} owing fragments', errors)


def check_owed_ratchet(change):
    errors = []
    for value, where in [(change.old_policy, ' at the merge base'), (change.policy, '')]:
        if value not in ('allowed', 'refused'):
            errors.append(f'conformance/manifest.yaml{where}: newPromisesOwed is missing or invalid; '
                          f'set it to allowed or refused ({REGISTER_RULE})')
    if change.old_policy == 'refused' and change.policy == 'allowed':
        errors.append('conformance/manifest.yaml: newPromisesOwed went from refused to allowed; '
                      f'restore refused, the switch cannot be reversed ({REGISTER_RULE}; D-58)')
    count = 0
    for path, rows in change.owed.items():
        for row in rows:
            count += 1
            key = row.get('id')
            if key in change.old_cases and row.get('kind') != 'ahead-of-build':
                errors.append(f'{path}: {key}: a {row.get("kind")} row is refused: a case cited '
                              'this promise at the merge base, and a promise with a case keeps one; '
                              'restore its case, or keep the case and list it as an expected failure, '
                              'then delete this row; if a case still cites it, make the row '
                              'ahead-of-build (CONTRIBUTING rule 8)')
            if key not in change.before.defined and change.policy != 'allowed':
                errors.append(f'{path}: {key}: a new promise is owed while newPromisesOwed is not allowed; '
                              'add its case and remove the row; from the switch a new promise lands '
                              'with its case (CONTRIBUTING rule 8; D-58)')
    return report('Owed ratchet', f'{count} rows, newPromisesOwed {change.policy}', errors)


def promise_fields(tree, key):
    path, number = tree.defined[key]
    lines = tree.text(path).splitlines()
    indent = len(lines[number - 1]) - len(lines[number - 1].lstrip())
    block = []
    for line in lines[number:]:
        if line.strip() and len(line) - len(line.lstrip()) <= indent:
            break
        block.append(line)
    values = []
    for field in ('when', 'then', 'observable'):
        value = None
        for n, line in enumerate(block):
            match = re.fullmatch(r'(\s*)' + field + r':\s*(.*)', line)
            if not match or len(match[1]) != indent + 2:
                continue
            value = match[2]
            following = []
            for content in block[n + 1:]:
                if content.strip() and len(content) - len(content.lstrip()) <= len(match[1]):
                    break
                following.append(content)
            if re.fullmatch(r'[>|][-+]?(?:[ \t]+#.*)?', value):
                value = '\n'.join(following)
            elif value.startswith(('>', '|', '[', '{', '&', '*', '!')):
                value = None  # Unsupported headers, collections, aliases and tags cannot pass as text.
            elif value.startswith(('"', "'")):
                quoted = r'"(?:\\.|[^"\\])*"|\'(?:\'\'|[^\'])*\''
                if (not re.fullmatch(r'(?:' + quoted + r')(?:[ \t]+#.*)?', value)
                        or any(line.strip() and not line.lstrip().startswith('#') for line in following)):
                    value = None  # Multiline quoted scalars need a YAML parser; refuse them here.
            else:
                value = '\n'.join([value] + following)
            if value is not None and not value.strip():
                value = None
            break
        if value is None:
            where = ' at the merge base' if tree.ref else ''
            raise ValueError(f'{path}:{number}: {key}: its {field} cannot be read{where}; '
                             'write each of when, then and observable as a `>-` block (CONTRIBUTING rule 1)')
        values.append(' '.join(value.split()))
    return values


def check_promise_rewrites(change):
    errors, rewrites = [], 0
    expected = {row.get('id') for rows in change.expected.values() for row in rows}
    ahead = {row.get('id') for rows in change.owed.values() for row in rows
             if row.get('kind') == 'ahead-of-build'}
    keys = (change.before.defined.keys() & change.after.defined.keys()
            & (change.old_cases.keys() | change.cases.keys()))
    for key in sorted(keys):
        try:
            before, after = promise_fields(change.before, key), promise_fields(change.after, key)
        except ValueError as error:
            errors.append(str(error))
            continue
        if before == after:
            continue
        rewrites += 1
        cases = change.old_cases.get(key, set()) | change.cases.get(key, set())
        if (key in ahead or any(case in expected for case, _ in cases)
                or any(path.startswith(folder) for _, folder in cases for path in change.changed)):
            continue
        path, number = change.after.defined[key]
        ids = ', '.join(sorted({case for case, _ in cases}))
        fields = ', '.join(field for field, old, new in zip(('when', 'then', 'observable'), before, after)
                           if old != new)
        errors.append(f'{path}:{number}: {key}: its {fields} changed, and no citing '
                      f'case ({ids}) is touched, listed as an expected failure, or covered by an '
                      'ahead-of-build row; change a citing case, list one as an expected failure, '
                      'or add an ahead-of-build row (CONTRIBUTING rule 8)')
    return report('Promise rewrites', f'{len(keys)} cased promises compared, {rewrites} rewritten', errors)


PROMISE_AREAS = ('promises', 'conventions', 'interface')
FIELDS = ('id', 'title', 'layer', 'level', 'when', 'then', 'observable')
GENERATOR = 'python3 tools/set_names.py --write'
VIEWS = ('spec/INDEX.md', 'spec/READING.md', 'spec/index.json')


def area_records(path):
    """Read the YAML nodes before constructing maps, so a repeated key cannot disappear."""
    text = read(ROOT / path)
    lines = text.split('\n')
    document = yaml.compose(text, Loader=yaml.SafeLoader)
    if not isinstance(document, yaml.SequenceNode) or not document.value:
        raise ValueError('expected a nonempty list of promises')
    for item in document.value:
        number = item.start_mark.line + 1
        if not isinstance(item, yaml.MappingNode) or tuple(k.value for k, _ in item.value) != FIELDS:
            raise ValueError(f'line {number}: write exactly {", ".join(FIELDS)} in order')
        row = {}
        literal = set()
        for field, value in item.value:
            name = field.value
            line = field.start_mark.line
            if not isinstance(value, yaml.ScalarNode) or value.tag != 'tag:yaml.org,2002:str' or not value.value.strip():
                raise ValueError(f'line {line + 1}: {name} must be a nonblank string')
            row[name] = value.value
            if name == 'id':
                if not re.fullmatch(r'- id: [A-Z]+-[0-9]{3}', lines[line]):
                    raise ValueError(f'line {line + 1}: use a bare - id: PREFIX-NNN line')
            elif name in FIELDS[1:4]:
                if (not lines[line].startswith(f'  {name}: ') or value.start_mark.line != line
                        or value.end_mark.line != line or len(value.value.splitlines()) != 1
                        or len(lines[line]) > 96):
                    raise ValueError(f'{row["id"]}: write {name} on one line under 97 characters')
            else:
                if lines[line] == f'  {name}: |-':
                    literal.add(name)
                    if not re.search(r'^\s*\|.*\|\s*$', value.value, re.M):
                        raise ValueError(f'{row["id"]}: reserve |- for literal tables')
                elif lines[line] != f'  {name}: >-':
                    raise ValueError(f'{row["id"]}: use >- for {name}')
                for body in lines[line + 1:value.end_mark.line + int(value.end_mark.column > 0)]:
                    if body.strip() and not body.startswith('    '):
                        raise ValueError(f'{row["id"]}: indent {name} four spaces')
                    if name not in literal and (len(body) > 96 or body.startswith('     ')):
                        raise ValueError(f'{row["id"]}: indent {name} four spaces and wrap below 97 characters')
        key, title = row['id'], row['title'].strip()
        if row['layer'] not in ('language', 'convention', 'interface'):
            raise ValueError(f'{key}: choose language, convention or interface for layer')
        if row['level'] not in ('must', 'must not', 'should', 'may'):
            raise ValueError(f'{key}: choose must, must not, should or may for level')
        if title.endswith('.') or len(title.split()) > 12:
            raise ValueError(f'{key}: use at most 12 words and no final period in the title')
        if row['level'] == 'must not' and not re.search(r'\b(no|never)\b', title, re.I):
            raise ValueError(f'{key}: a must not title needs the word no or never')
        yield row, number, literal


def promise_records():
    rows, titles, errors = {}, {}, []
    for folder in PROMISE_AREAS:
        for path in sorted((ROOT / 'spec' / folder).glob('*.yaml')):
            name = path.relative_to(ROOT).as_posix()
            try:
                for row, number, literal in area_records(name):
                    key = row['id']
                    if key in rows:
                        raise ValueError(f'{key}: defined twice, first in {rows[key]["file"]}')
                    title = ' '.join(row['title'].casefold().split())
                    if title in titles:
                        raise ValueError(f'{key}: duplicate title of {titles[title]}')
                    titles[title] = key
                    rows[key] = dict(row, family=key.split('-')[0], file=name, line=number, literal=literal)
            except (OSError, ValueError, yaml.YAMLError) as error:
                errors.append(f'{name}: {error} (CONTRIBUTING rule 1)')
    if not rows:
        errors.append('spec/: no promises found in the three area folders (CONTRIBUTING rule 1)')
    # Independently scan *all* spec files, including files no case or index refers to.
    seen = {}
    for path in sorted((ROOT / 'spec').rglob('*')):
        if not path.is_file():
            continue
        name = path.relative_to(ROOT).as_posix()
        for match in PROMISE_DEFINITION.finditer(read(path)):
            key = match[1]
            if key in seen:
                errors.append(f'{name}: {key} defined twice, first in {seen[key]} (D-50)')
            seen[key] = name
    for key in sorted(rows.keys() | seen.keys()):
        source = rows.get(key, {}).get('file')
        if source != seen.get(key):
            errors.append(f'{key}: area YAML {source}, definition scan {seen.get(key)}. '
                          'Keep one bare definition directly in spec/promises, spec/conventions '
                          'or spec/interface (CONTRIBUTING rule 1)')
    return rows, errors


def markdown(text):
    """Keep code spans intact and protect placeholders and ordinary punctuation."""
    parts = re.split(r'(`[^`]*`)', text)
    for i in range(0, len(parts), 2):
        parts[i] = re.sub(r'([\\*_\[\]<>])', r'\\\1', parts[i])
    # A regex such as [a-z](...) looks like a link even to readers that scan
    # inside code spans. Encode brackets there, preserving the displayed code.
    for i in range(1, len(parts), 2):
        if '](' in parts[i] or '][' in parts[i]:
            code = html.escape(parts[i][1:-1]).replace('[', '&#91;')
            parts[i] = f'<code>{code}</code>'
    return ''.join(parts)


def render_views(rows):
    note = f'Generated by `{GENERATOR}`. Edit the source YAML and regenerate.'
    index = ['# Promise index', note, '[Reading view](READING.md) · [JSON index](index.json) · '
             '[Cases and owing orders](../conformance/owed/README.md)']
    reading = ['# Promises by area', note, '[Index by family](INDEX.md) · [How to read a promise](README.md#the-form-of-a-promise)']
    summary = []
    family = area = None
    for key, row in sorted(rows.items()):
        if family != row['family']:
            family = row['family']
            index.append(f'## {family}')
            index.append('| ID | Title | Source |\n| --- | --- | --- |')
        summary.append({k: row[k] for k in ('id', 'title', 'family', 'file', 'layer', 'level')})
        path = row['file'][5:]
        title = markdown(row['title']).replace('|', r'\|')
        index[-1] += (f'\n| [{key}](READING.md#{key.lower()}) | {title} | '
                      f'[{path}]({path}#L{row["line"]}) |')
    for key, row in rows.items():
        path = row['file'][5:]
        if area != path:
            area = path
            reading.append(f'## [{path}]({path})')
        reading.extend([f'### {key}', f'**{markdown(row["title"])}**',
                        f'`{row["layer"]}` · `{row["level"]}` · '
                        f'[Source]({path}#L{row["line"]}) · [Index](INDEX.md#{row["family"].lower()})'])
        for name in FIELDS[4:]:
            text = row[name]
            reading.append(f'**{name.capitalize()}**')
            if name in row['literal']:
                fence = '~' * max(3, 1 + max(map(len, re.findall('~+', text)), default=0))
                reading.append(f'{fence}text\n{text}\n{fence}')
            else:
                reading.append(markdown(text).replace('\n', '\n\n'))
    return ('\n\n'.join(index) + '\n', '\n\n'.join(reading) + '\n',
            json.dumps({'generatedBy': GENERATOR, 'promises': summary},
                       ensure_ascii=False, indent=2) + '\n')


def index_differences(path, rows):
    """Explain differences from the independent definition scan, even for uncased IDs."""
    if not path.is_file():
        return
    try:
        data = json.loads(path.read_bytes())
    except (ValueError, UnicodeError):
        return  # The byte check reports malformed views and the repair as well.
    if not isinstance(data, dict) or not isinstance(data.get('promises'), list):
        return
    indexed = {}
    for row in data['promises']:
        if not isinstance(row, dict) or not isinstance(row.get('id'), str):
            continue
        key = row['id']
        if key in indexed:
            yield f'spec/index.json: duplicate ID {key} (D-50)'
        indexed[key] = row.get('file')
    for key in sorted(indexed.keys() | rows.keys()):
        source = rows.get(key, {}).get('file')
        if key not in rows or source != indexed.get(key):
            yield f'spec/index.json: {key}: index {indexed.get(key)}, definition {source} (D-50)'


def promise_views(write=False):
    rows, errors = promise_records()
    if not errors:
        for name, text in zip(VIEWS, render_views(rows)):
            path = ROOT / name
            data = text.encode('utf-8')
            if path.is_file() and path.read_bytes() == data:
                continue
            if write:
                path.write_bytes(data)
                print(f'Generated {name}')
            else:
                if name == 'spec/index.json':
                    errors.extend(index_differences(path, rows))
                errors.append(f'{name}: missing or stale promise view. Run {GENERATOR} (CONTRIBUTING rule 1)')
    return report('Promise views', f'{len(rows)} promises', errors)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--base", default="origin/main", help="base reference for promise-ID reuse checks")
    ap.add_argument("--domain", help="a domain the project controls, such as example.org")
    ap.add_argument("--github", help="owner/repo on GitHub")
    ap.add_argument("--core-package")
    ap.add_argument("--api-version")
    ap.add_argument("--meta-prefix")
    ap.add_argument("--identity", action="append", default=[], metavar="KEY=VALUE",
                    help="a run variable or name of `identity`: " + ", ".join(IDENTITY_KEYS))
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--roots", nargs="*", default=list(DEFAULT_ROOTS))
    args = ap.parse_args()
    if args.check and args.write:
        ap.error("choose --check to verify or --write to regenerate")
    if args.check:
        names_result = check(args.roots)
        ids_result = check_promise_ids(args.base)
        try:
            tracking = PromiseChange(args.base)
        except (OSError, UnicodeError, ValueError) as error:
            return report('Promise tracking', 'cannot read the change', [str(error)])
        results = [names_result, ids_result, promise_views()]
        for label, checker in (('Retired promises', check_retired_promises),
                               ('Promise citations', check_added_citations),
                               ('Order names', check_order_names),
                               ('Owed ratchet', check_owed_ratchet),
                               ('Promise rewrites', check_promise_rewrites)):
            try:
                results.append(checker(tracking))
            except (OSError, UnicodeError, ValueError) as error:
                results.append(report(label, 'cannot read the change', [str(error)]))
        return int(any(results))
    old, _ = read_names()
    new = derive(args, old)
    for item in args.identity:
        key, _, value = item.partition("=")
        if key not in IDENTITY_KEYS:
            sys.exit(f"--identity: {key!r} is not one of {', '.join(IDENTITY_KEYS)}")
        shape = VARIABLE if key in VARIABLE_KEYS else FILE_NAME
        if not shape.fullmatch(value):
            what = "variable" if key in VARIABLE_KEYS else "file name"
            sys.exit(f"--identity: {value!r} is not a {what}")
        new[key] = value
    result = change(new, args.roots, args.write)
    if args.write and not result:
        return promise_views(write=True)
    return result


if __name__ == "__main__":
    sys.exit(main())
