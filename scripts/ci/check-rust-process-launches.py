#!/usr/bin/env python3
"""Fail when Rust code in core/ or linux/ starts a process outside the launch boundary.

`tablepro_process::command` and `tokio_command` (core/crates/process/src/launch.rs) are the one place that
calls `Command::new`: they take a checked absolute `Program` and a named environment policy. pty-process's
`Command::new` counts as a launch too; its `Command::from` takes a command made there. std cannot start a
child on a pseudo console, so the `CreateProcess*` calls belong to core/crates/process/src/pty/windows.rs
alone. A Flatpak's terminal starts its program on the host through the session helper's HostCommand, which
belongs to core/crates/process/src/flatpak/ alone (core ADR 0134). Clippy's disallowed-methods says the same, but only for the code Linux compiles; this scan also reads
the macOS, Windows and iOS `cfg` code. Tests, `#[cfg(test)]` items, the test-only crates and a crate's
`build.rs`, which runs host tools while cargo builds and ships in no app, are not scanned.

Usage:
    check-rust-process-launches.py [path...]    # default: core/ and linux/
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

DEFAULT_PATHS = [ROOT / "core", ROOT / "linux"]

LAUNCHER = "core/crates/process/src/launch.rs"
CONPTY_LAUNCHER = "core/crates/process/src/pty/windows.rs"
HOST_LAUNCHER = "core/crates/process/src/flatpak/"
PTY_CRATE = "pty_process"

COMMAND_LAUNCH = "makes a process Command outside tablepro_process::command"
WINDOWS_LAUNCH = "starts a process outside tablepro_process::pty"
HOST_LAUNCH = "starts a host process outside tablepro_process::flatpak"

SKIPPED_DIRS = {"target", "tests"}
TEST_CRATES = ("core/crates/test-fixtures/", "core/crates/test-support/")

LEXEME = re.compile(r"//|/\*|'|(?<![A-Za-z0-9_])(?:br|cr|r)#*\"|\"")
COMMENT_EDGE = re.compile(r"/\*|\*/")
STRING_BODY = re.compile(r'(?:[^"\\]|\\.)*"', re.DOTALL)
NOT_NEWLINE = re.compile(r"[^\n]")
BRACKET = re.compile(r"[\[\](){}]")
CHAR_LITERAL = re.compile(r"'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]{1,6}\}|.)|[^\\'\n])'")
USE = re.compile(r"\buse\s+([^;]+);")
CFG_ATTRIBUTE = re.compile(r"#\s*(!?)\s*\[\s*cfg\s*\(")
MOD_DECLARATION = re.compile(r"(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;")
INLINE_MOD = re.compile(r"\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{")
PATH_ATTRIBUTE = re.compile(r"#\s*\[\s*path\s*=\s*\"([^\"]*)\"\s*\]")
OWN_COMMAND = re.compile(r"\b(?:struct|enum|type|trait|union)\s+Command\b")
CREATE_PROCESS = re.compile(r"\bCreateProcess(?:A|W|AsUserA|AsUserW|WithLogonW|WithTokenW)\b")
HOST_COMMAND = re.compile(r"\bhost_command(?:_signal)?\s*\(|\bflatpak\s*::\s*Development\b|\bDevelopment\s*::\s*(?:new|with_connection)\b")
PAIRS = {"(": ")", "[": "]", "{": "}"}


def is_scanned(path, root):
    relative = path.relative_to(root).as_posix()
    if relative.startswith(TEST_CRATES) or is_build_script(path):
        return False
    return not any(part in SKIPPED_DIRS for part in relative.split("/")[:-1])


def is_build_script(path):
    return path.name == "build.rs" and (path.parent / "Cargo.toml").is_file()


def blank(source):
    """Return the source with comments and literal contents turned to spaces, offsets and newlines kept."""
    pieces, i = [], 0

    def keep(end):
        pieces.append(source[i:end])

    def clear(start, end):
        pieces.append(NOT_NEWLINE.sub(" ", source[start:end]))

    while True:
        match = LEXEME.search(source, i)
        if not match:
            break
        token, start = match.group(0), match.start()
        if token == "//":
            end = source.find("\n", start)
            end = len(source) if end < 0 else end
            keep(start)
            clear(start, end)
        elif token == "/*":
            depth, end = 1, match.end()
            while depth:
                inner = COMMENT_EDGE.search(source, end)
                if not inner:
                    end = len(source)
                    break
                depth += 1 if inner.group(0) == "/*" else -1
                end = inner.end()
            keep(start)
            clear(start, end)
        elif token == "'":
            literal = CHAR_LITERAL.match(source, start)
            end = literal.end() if literal else start + 1
            keep(start + 1)
            clear(start + 1, max(start + 1, end - 1))
            pieces.append(source[max(start + 1, end - 1):end])
        else:
            hashes = token.count("#")
            if token == '"':
                body = STRING_BODY.match(source, match.end())
                inside = body.end() - 1 if body else len(source)
            else:
                found = source.find('"' + "#" * hashes, match.end())
                inside = len(source) if found < 0 else found
            end = min(len(source), inside + 1 + hashes)
            keep(match.end())
            clear(match.end(), inside)
            pieces.append(source[inside:end])
        i = end
    keep(len(source))
    return "".join(pieces)


def closing(text, start):
    """Index just past the bracket that closes the one at `start`."""
    stack = [PAIRS[text[start]]]
    for match in BRACKET.finditer(text, start + 1):
        c = match.group(0)
        if c in PAIRS:
            stack.append(PAIRS[c])
        elif c == stack[-1]:
            stack.pop()
            if not stack:
                return match.end()
    return len(text)


def split_top_level(text):
    parts, depth, current = [], 0, ""
    for c in text:
        if c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
        if c == "," and depth == 0:
            parts.append(current)
            current = ""
        else:
            current += c
    if current.strip():
        parts.append(current)
    return [part.strip() for part in parts]


def requires_test(predicate):
    predicate = re.sub(r"\s+", "", predicate)
    if predicate == "test":
        return True
    if predicate.startswith("all(") and predicate.endswith(")"):
        return any(requires_test(part) for part in split_top_level(predicate[4:-1]))
    return False


def item_end(text, start):
    """Where the item, statement or field that starts at `start` ends."""
    i, depth = start, 0
    while i < len(text):
        c = text[i]
        if c in "([":
            depth += 1
        elif c in ")]":
            depth -= 1
        elif depth == 0 and c == "{":
            return closing(text, i)
        elif depth == 0 and c == ";":
            return i + 1
        elif depth <= 0 and c in ",}":
            return i
        i += 1
    return i


def skip_attributes(text, i):
    while True:
        while i < len(text) and text[i].isspace():
            i += 1
        if text.startswith("#", i):
            bracket = text.find("[", i)
            if bracket < 0 or text[i + 1:bracket].strip() not in ("", "!"):
                return i
            i = closing(text, bracket)
        else:
            return i


def enclosing_mods(text, offset):
    names = []
    for match in INLINE_MOD.finditer(text):
        brace = match.end() - 1
        if brace < offset < closing(text, brace):
            names.append(match.group(1))
    return names


def depth_at(text, offset):
    return text.count("{", 0, offset) - text.count("}", 0, offset)


class Parsed:
    def __init__(self, path, source):
        self.path = path
        self.text = blank(source)
        self.test_only = False
        self.test_regions = []
        self.test_modules = []
        self.modules = []
        for match in CFG_ATTRIBUTE.finditer(self.text):
            paren = match.end() - 1
            end = closing(self.text, paren)
            if not requires_test(self.text[paren + 1:end - 1]):
                continue
            if match.group(1):
                if depth_at(self.text, match.start()) == 0:
                    self.test_only = True
                continue
            item = skip_attributes(self.text, closing(self.text, self.text.find("[", match.start())))
            stop = item_end(self.text, item)
            self.test_regions.append((match.start(), stop))
            declared = MOD_DECLARATION.match(self.text, item)
            if declared:
                attributes = source[match.start():item]
                self.test_modules.append(self.module_files(declared.group(1), attributes, item))
        for match in MOD_DECLARATION.finditer(self.text):
            start = match.start()
            if start and (self.text[start - 1].isalnum() or self.text[start - 1] == "_"):
                continue
            self.modules.append(self.module_files(match.group(1), "", start))

    def module_files(self, name, attributes, offset):
        nested = enclosing_mods(self.text, offset)
        path_attribute = PATH_ATTRIBUTE.search(attributes)
        if path_attribute and not nested:
            return [self.path.parent / path_attribute.group(1)]
        owns_folder = self.path.name in ("mod.rs", "lib.rs", "main.rs")
        folder = self.path.parent if owns_folder else self.path.parent / self.path.stem
        for part in nested:
            folder = folder / part
        return [folder / f"{name}.rs", folder / name / "mod.rs"]

    def in_test(self, offset):
        return any(start <= offset < end for start, end in self.test_regions)


def use_leaves(tree):
    """Yield (path, alias) for each name a use tree brings in."""
    tokens = re.findall(r"::|[{},*]|[A-Za-z_][A-Za-z0-9_]*", tree)
    leaves = []

    def parse(i, prefix):
        path = list(prefix)
        while i < len(tokens):
            token = tokens[i]
            if token == "::":
                i += 1
            elif token == "{":
                i += 1
                while i < len(tokens) and tokens[i] != "}":
                    if tokens[i] == ",":
                        i += 1
                        continue
                    i = parse(i, path)
                return i + 1
            elif token in (",", "}"):
                return i
            elif token == "*":
                leaves.append((path + ["*"], None))
                return i + 1
            else:
                path.append(token)
                i += 1
                if i < len(tokens) and tokens[i] == "as":
                    leaves.append((path, tokens[i + 1] if i + 1 < len(tokens) else None))
                    return i + 2
                if i >= len(tokens) or tokens[i] != "::":
                    leaves.append((path, None))
                    return i
        return i

    parse(0, [])
    return leaves


def launch_patterns(text):
    modules, names, foreign = {"process", PTY_CRATE}, set(), bool(OWN_COMMAND.search(text))
    for match in USE.finditer(text):
        for path, alias in use_leaves(match.group(1)):
            last, parent = path[-1], path[:-1]
            module = parent[-1] if last == "self" and parent else last
            if last == "Command":
                if "process" in parent or PTY_CRATE in parent:
                    names.add(alias or "Command")
                elif alias is None:
                    foreign = True
            elif module == "process":
                modules.add(alias or "process")
            elif last == "*" and (parent[-1:] == ["process"] or PTY_CRATE in parent):
                names.add("Command")
            elif PTY_CRATE in path and module in (PTY_CRATE, "blocking"):
                modules.add(alias or module)
    if not foreign:
        names.add("Command")
    patterns = [
        re.compile(r"\b" + re.escape(module) + r"\s*::\s*(?:blocking\s*::\s*)?Command\s*::\s*new\b")
        for module in modules
    ]
    patterns += [re.compile(r"(?<![\w:])" + re.escape(name) + r"\s*::\s*new\b") for name in names]
    return patterns


def violations(parsed, root):
    relative = parsed.path.relative_to(root).as_posix()
    if parsed.test_only:
        return []
    checks = []
    if relative != LAUNCHER:
        checks += [(pattern, COMMAND_LAUNCH) for pattern in launch_patterns(parsed.text)]
    if relative != CONPTY_LAUNCHER:
        checks.append((CREATE_PROCESS, WINDOWS_LAUNCH))
    if not relative.startswith(HOST_LAUNCHER):
        checks.append((HOST_COMMAND, HOST_LAUNCH))
    found = {}
    for pattern, message in checks:
        for match in pattern.finditer(parsed.text):
            if not parsed.in_test(match.start()):
                found.setdefault(parsed.text.count("\n", 0, match.start()) + 1, message)
    return [f"{relative}:{line}: {message}" for line, message in sorted(found.items())]


def scan(roots, root=ROOT):
    files = []
    for base in roots:
        candidates = [base] if base.is_file() else sorted(base.rglob("*.rs"))
        files.extend(path.resolve() for path in candidates if is_scanned(path.resolve(), root))
    parsed = {path: Parsed(path, path.read_text(encoding="utf-8")) for path in dict.fromkeys(files)}
    test_files = set()
    pending = [candidate for item in parsed.values() for group in item.test_modules for candidate in group]
    while pending:
        candidate = pending.pop()
        if candidate in test_files or candidate not in parsed:
            continue
        test_files.add(candidate)
        pending.extend(path for group in parsed[candidate].modules for path in group)
    found = []
    for path, item in parsed.items():
        if path not in test_files:
            found.extend(violations(item, root))
    return found


def main(argv):
    roots = [Path(arg).resolve() for arg in argv] or DEFAULT_PATHS
    found = scan(roots)
    for line in found:
        print(line)
    if found:
        print(
            f"{len(found)} launch(es) outside the launch boundary. Find the program with "
            "tablepro_process::Program and start it with tablepro_process::command or tokio_command, "
            "or tablepro_process::pty::spawn for a terminal's shell."
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
