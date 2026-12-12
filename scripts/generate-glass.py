#!/usr/bin/env python3
"""Regenerate the checked-in native glass sections with slangc -E (2026.24).

Run after editing vendor/shaders/glass.slang. Ordinary Cargo builds only need
the native shaders. Slang expands the shared math before GPUI adds its clip
bindings, without translating, optimizing or reassociating shader expressions.
"""

import argparse
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

VENDOR = Path(__file__).resolve().parents[1] / "vendor"
SOURCE = VENDOR / "shaders/glass.slang"
TARGETS = {"metal": "apple", "hlsl": "windows", "wgsl": "wgpu"}
SECTION = re.compile(
    r"^( *)// BEGIN GENERATED glass\.slang (\w+)\n(.*?)^\1// END GENERATED glass\.slang \2$",
    re.M | re.S,
)


def expand(path, *defines):
    output = subprocess.check_output(["slangc", "-E", *defines, path], text=True)
    # Slang emits a whitespace-separated token stream. Compare tokens so that
    # native comments and formatting survive regeneration of unrelated blocks.
    sections = {}
    for name, code in re.findall(r"BEGIN \( (\w+) \) (.*?)END \( \1 \)", output, re.S):
        if name in sections:
            raise ValueError(f"duplicate section {name}")
        sections[name] = code.strip()
    return sections


def format_code(code, indent):
    """Restore line breaks in changed sections. Never merge shader operators."""
    lines = []
    line = []
    for token in code.split():
        if token == "}":
            indent = indent[:-4]
        line.append(token)
        if token in (";", "{", "}"):
            text = " ".join(line)
            text = re.sub(r" +([;,)\].])", r"\1", text)
            text = re.sub(r"([(\[.]) +", r"\1", text)
            text = re.sub(r"\b(?!if\b|return\b)(\w+) +\(", r"\1(", text)
            text = re.sub(r"vec([234]) < f32 >", r"vec\1<f32>", text)
            if "?" not in text:
                text = text.replace(" : ", ": ")
            lines.append(indent + text)
            line.clear()
        if token == "{":
            indent += "    "
    if line:
        raise ValueError(f"incomplete shader statement: {line}")
    return "\n".join(lines) + "\n"


def native_sections(source, scratch):
    blocks = SECTION.findall(source)
    scratch.write_text(
        "\n".join(f"BEGIN({name})\n{code}END({name})" for _, name, code in blocks)
    )
    return expand(scratch)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="reject stale native shaders")
    args = parser.parse_args()
    if not shutil.which("slangc"):
        parser.error("Install Slang 2026.24 and put slangc on PATH")
    stale = []
    with tempfile.TemporaryDirectory() as directory:
        scratch = Path(directory) / "native.slang"
        for lang, backend in TARGETS.items():
            path = VENDOR / f"gpui-fast-{backend}/src/shaders.{lang}"
            source = path.read_text()
            expected = expand(SOURCE, "-D" + lang.upper())
            actual = native_sections(source, scratch)
            if not expected or actual.keys() != expected.keys():
                missing = actual.keys() ^ expected.keys()
                raise ValueError(f"{path}: mismatched glass sections {missing}")
            if actual == expected:
                continue

            def replace(match):
                indent, name, body = match.groups()
                if expected[name] == actual[name]:
                    return match[0]
                stale.append(f"{path.name}: {name}")
                start = match.start(3) - match.start()
                end = start + len(body)
                return match[0][:start] + format_code(expected[name], indent) + match[0][end:]

            updated = SECTION.sub(replace, source)
            if native_sections(updated, scratch) != expected:
                raise ValueError(f"{path}: formatting changed shader tokens")
            if not args.check:
                path.write_text(updated)
    if stale and args.check:
        raise SystemExit("Run python3 scripts/generate-glass.py to update " + ", ".join(stale))


if __name__ == "__main__":
    main()
