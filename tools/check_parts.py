#!/usr/bin/env python3
"""Check part entries, file claims, agent instructions and the generated parts map.

Run python3 tools/check_parts.py from the repository root; --write updates only
docs/PARTS.md, and only when every other check passes. Requires Git and PyYAML.
"""

import argparse
from collections import defaultdict
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys

try:
    import yaml
except ImportError:
    yaml = None


ROOT = Path(__file__).resolve().parents[1]
KEYS = ("name", "kind", "owner", "status", "provides", "dependsOn")
KINDS = ("group", "spec", "crate", "package", "cases", "evidence", "tools", "documents")
OWNERS = ("core", "packages", "coordinator")
STATUSES = ("built", "partial", "planned", "retiring")
MAP = "docs/PARTS.md"
MAP_FAULT = f"{MAP}: not in step with the entries; run python3 tools/check_parts.py --write"


def git_files():
    def git(*args):
        return subprocess.run(["git", *args], cwd=ROOT, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, check=True).stdout.decode("utf-8")

    try:
        if Path(git("rev-parse", "--show-toplevel").strip()).resolve() != ROOT:
            return None, "this directory is not the top of a Git working tree"
        names = git("ls-files", "--cached", "--others", "--exclude-standard", "-z")
        return {name for name in names.split("\0") if name}, None
    except FileNotFoundError:
        return None, "the git command was not found"
    except subprocess.CalledProcessError:
        return None, "Git could not list files in this directory (not a Git working tree or Git failed)"
    except (OSError, UnicodeError):
        return None, "Git's file list could not be read"


def entry_path(directory):
    return str(PurePosixPath(directory) / ".part.yaml")


def read_yaml(path):
    # SafeLoader otherwise silently accepts duplicate mapping keys.
    class UniqueLoader(yaml.SafeLoader):
        pass

    def mapping(loader, node, deep=False):
        result = {}
        for key_node, value_node in node.value:
            key = loader.construct_object(key_node, deep=deep)
            try:
                duplicate = key in result
            except TypeError:
                raise yaml.constructor.ConstructorError(None, None, "invalid mapping key", node.start_mark)
            if duplicate:
                raise yaml.constructor.ConstructorError(None, None, "duplicate mapping key", node.start_mark)
            result[key] = loader.construct_object(value_node, deep=deep)
        return result

    UniqueLoader.add_constructor(yaml.resolver.BaseResolver.DEFAULT_MAPPING_TAG, mapping)
    return yaml.load(path.read_text(encoding="utf-8"), Loader=UniqueLoader)


def manifest_name(directory):
    """The local package address, or the Cargo package name when there is no address."""
    manifest = ROOT / directory / "conduit.yaml"
    if manifest.is_file():
        data = read_yaml(manifest)
        if not isinstance(data, dict):
            raise ValueError("conduit.yaml is not a mapping")
        if "address" in data:
            if not isinstance(data["address"], str) or not data["address"]:
                raise ValueError("conduit.yaml has no usable address")
            return data["address"]
    cargo = ROOT / directory / "Cargo.toml"
    if cargo.is_file():
        # Only the [package] name is needed; this also works on Python without tomllib.
        section = re.search(r"(?ms)^\s*\[package\][ \t]*(?:#[^\n]*)?\n(.*?)(?=^\s*\[|\Z)",
                            cargo.read_text(encoding="utf-8"))
        if section:
            match = re.search(r'''(?m)^\s*name\s*=\s*("(?:[^"\\]|\\.)*"|'[^']*')[ \t]*(?:#[^\n]*)?$''',
                              section[1])
            if not match:
                raise ValueError("Cargo.toml [package] name cannot be verified")
            value = match[1]
            return json.loads(value) if value.startswith('"') else value[1:-1]
    return None


def check_entries(directories, errors):
    entries = {}
    names, provided = defaultdict(list), defaultdict(list)
    for directory in sorted(directories):
        path = entry_path(directory)

        def fault(key, message):
            errors.append(f"{path}: {key}: {message}")

        try:
            data = read_yaml(ROOT / path)
        except (OSError, UnicodeError, yaml.YAMLError):
            fault("yaml", "cannot read a valid YAML entry")
            continue
        if not isinstance(data, dict):
            errors.append(f"{path}: not a mapping")
            continue
        entries[directory] = data
        for key in KEYS:
            if key not in data:
                fault(key, "missing")
        for key in data:
            if key not in KEYS:
                fault(key, "unknown key")
        name = data.get("name")
        if isinstance(name, str) and re.fullmatch(r"[a-z][a-z0-9-]*", name):
            names[name].append(path)
        elif "name" in data:
            fault("name", "must begin with a lower-case letter and contain only lower-case letters, digits and hyphens")
        for key, choices in (("kind", KINDS), ("owner", OWNERS), ("status", STATUSES)):
            if key in data and data[key] not in choices:
                fault(key, "must be one of " + ", ".join(choices))
        for key in ("provides", "dependsOn"):
            value = data.get(key)
            if not isinstance(value, list) or any(not isinstance(item, str) or not item.strip()
                                                  for item in value):
                if key in data:
                    fault(key, "must be a list of nonempty names")
                continue
            if key == "provides":
                for item in sorted(set(value)):
                    if value.count(item) > 1:
                        fault(key, f"{item} is repeated")
                    provided[item].append(path)
        try:
            expected = manifest_name(directory)
            if expected is not None and (not isinstance(data.get("provides"), list)
                                         or expected not in data["provides"]):
                fault("provides", f"missing manifest name {expected}")
        except (OSError, UnicodeError, ValueError, yaml.YAMLError):
            fault("provides", "cannot verify the manifest's name")

    for key, index in (("name", names), ("provides", provided)):
        for name, paths in sorted(index.items()):
            for path in paths:
                others = [other for other in paths if other != path]
                if others:
                    errors.append(f"{path}: {key}: {name} also in {', '.join(others)}")
    for directory, data in entries.items():
        depends = data.get("dependsOn")
        if isinstance(depends, list):
            for name in depends:
                if isinstance(name, str) and name.strip() and not any(
                        path != entry_path(directory) for path in provided.get(name, [])):
                    errors.append(f"{entry_path(directory)}: dependsOn: {name} is not provided by another entry")
    return entries


def render(entries):
    text = """# The parts of Conduit

Generated by `python3 tools/check_parts.py --write` from each part's `.part.yaml`;
edit an entry, not this file
([DEC-197](decisions/log.md#dec-197-2026-11-24-a-checked-catalog-entry-for-each-part)).
The parts are the root, each top-level directory except `.github`, each directory
directly under `engine/crates/` and `packages/`, and any other directory with an entry;
each file Git lists, tracked or untracked and not ignored, belongs to the nearest
entry above it, but the root claims only root files and files under `.github/`.
Kinds are `group` (a directory whose own files serve the parts inside it), `spec`
(the binding text), `crate` (a Rust crate that is not a Conduit package), `package`
(a Conduit package), `cases` (the conformance cases), `evidence` (experiments),
`tools` (the gate and its checkers), and `documents` (documents that do not bind).
Owners are roles: `core` and `packages` are the tracks whose pairs take a part's
orders, and `coordinator` answers for parts outside both and plans and merges orders.
Statuses are `built` (in use), `partial` (in use with a named piece still to build),
`planned` (not built yet), and `retiring` (a decision names its move or removal).

| Part | Directory | Kind | Owner | Status | Provides | Depends on |
| --- | --- | --- | --- | --- | --- | --- |
"""
    for directory, entry in sorted(entries.items()):
        agents = str(PurePosixPath("..") / directory / "AGENTS.md")
        cells = [f"[{entry['name']}]({agents})", f"`{directory}`",
                 entry["kind"], entry["owner"], entry["status"]]
        cells.extend(", ".join(f"`{name}`" for name in entry[key]) for key in ("provides", "dependsOn"))
        text += "| " + " | ".join(cells) + " |\n"
    return text


def main(args=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="update docs/PARTS.md when entries pass")
    options = parser.parse_args(args)
    files, reason = git_files() if yaml is not None else (None, "PyYAML is missing")
    if files is None:
        print(f"Parts: nothing was checked: {reason}")
        print("Errors: 1")
        return 2

    required = {"."}
    directories = set()
    for name in files:
        path = PurePosixPath(name)
        parts = path.parts
        if len(parts) > 1 and parts[0] != ".github":
            required.add(parts[0])
        if len(parts) > 2 and parts[0] == "packages":
            required.add(str(PurePosixPath(*parts[:2])))
        if len(parts) > 3 and parts[:2] == ("engine", "crates"):
            required.add(str(PurePosixPath(*parts[:3])))
        if path.name == ".part.yaml" and (ROOT / name).is_file():
            directories.add(str(path.parent))
    print(f"Parts: {len(directories)} entries, {len(files)} files")
    errors = [f"{directory}: no .part.yaml in a part's directory"
              for directory in sorted(required - directories)]
    for name in sorted(files):
        parents = PurePosixPath(name).parents
        claimed = any(str(parent) in directories for parent in parents if str(parent) != ".")
        if not claimed and "." in directories:
            claimed = len(PurePosixPath(name).parts) == 1 or name.startswith(".github/")
        if not claimed:
            errors.append(f"{name}: no part claims this file")
    entries = check_entries(directories, errors)
    for directory in sorted(directories):
        agents = str(PurePosixPath(directory) / "AGENTS.md")
        try:
            text = (ROOT / agents).read_text(encoding="utf-8")
        except (OSError, UnicodeError):
            text = ""
        if not re.search(r"(?<!!)\[[^\]\n]+\]\(\s*(?:\.part\.yaml|<\.part\.yaml>)(?:\s+[\"'][^\n]*[\"'])?\s*\)", text):
            errors.append(f"{agents}: missing, or no link to .part.yaml")
    if not errors:
        wanted = render(entries)
        try:
            current = (ROOT / MAP).read_bytes()
        except OSError:
            current = None
        if current != wanted.encode("utf-8"):
            if options.write:
                try:
                    (ROOT / MAP).write_bytes(wanted.encode("utf-8"))
                    print(f"Wrote {MAP}")
                except OSError:
                    errors.append(f"{MAP}: cannot write the generated map")
            else:
                errors.append(MAP_FAULT)
    for error in errors:
        print(error)
    print(f"Errors: {len(errors)}")
    return 1 if errors else 0


if __name__ == "__main__":
    fallback = "/usr/bin/python3"
    if (yaml is None and os.path.exists(fallback)
            and os.path.realpath(sys.executable) != os.path.realpath(fallback)):
        os.execv(fallback, [fallback, str(Path(__file__).resolve()), *sys.argv[1:]])
    sys.exit(main())
