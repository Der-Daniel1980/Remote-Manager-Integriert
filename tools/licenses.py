#!/usr/bin/env python3
"""Sammelt die Lizenztexte aller einkompilierten Bibliotheken nach packaging/licenses (kommt in das Windows-Setup).

Nach jeder Änderung an Cargo.lock oder am Sitzungskern (kern/) unter Linux/WSL neu ausführen: python3 tools/licenses.py
Vorher einmal ./build-windows-wsl.sh: Von dort kommen die Quellen der C-Bibliotheken ($RM_KERN_BAU/quellen).
"""
import glob
import json
import os
import re
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, 'packaging', 'licenses')
TARGETS = ['x86_64-pc-windows-gnu', 'x86_64-unknown-linux-gnu']
NAME = re.compile(r'^(licen[sc]e|copying|copyright|notice|unlicense|ofl|ufl)|(licen[sc]e|ofl|ufl)\.(txt|md)$', re.I)
os.environ['PATH'] = os.path.expanduser('~/.cargo/bin') + ':' + os.path.expanduser('~/.local/bin') + ':' + os.environ['PATH']


def run(*args):
    return subprocess.run(args, check=True, stdout=subprocess.PIPE, encoding='utf-8', cwd=ROOT).stdout


def read(path):
    with open(path, encoding='utf-8', errors='replace') as f:
        text = f.read().replace('\r\n', '\n').replace('\f', '\n')
    return '\n'.join(line.rstrip() for line in text.split('\n')).strip('\n')


def link(p):
    if p['source'].startswith('git+'):
        return p['source'][4:].split('#')[0].split('?')[0]
    return 'https://crates.io/crates/' + p['name']


def repository_root(crate_dir):
    """Bei Bibliotheken aus Git liegt die Lizenz oft nur im obersten Ordner des Projekts."""
    d = crate_dir
    while d != os.path.dirname(d) and not os.path.exists(os.path.join(d, '.git')):
        d = os.path.dirname(d)
    return d


def license_files(crate_dir, expression):
    found = [os.path.join(base, f) for base, _, files in os.walk(crate_dir) for f in files if NAME.search(f) and not f.endswith('.rs')]
    found.sort(key=lambda p: (p.count(os.sep), p))
    # Freie Wahl und MIT dabei: der MIT-Text genügt. Texte fremder Teile in Unterordnern bleiben immer dabei.
    top = [p for p in found if os.path.dirname(p) == crate_dir]
    mit = [p for p in top if re.search(r'mit', os.path.basename(p), re.I)]
    if mit and ' AND ' not in expression and 'MIT' in expression:
        found = mit + [p for p in found if p not in top]
    return found


def write(name, text):
    with open(os.path.join(OUT, name), 'w', encoding='utf-8', newline='\n') as f:
        f.write(text + '\n')


def main():
    os.makedirs(OUT, exist_ok=True)
    used = set()
    for target in TARGETS:
        for line in run('cargo', 'tree', '--locked', '-e', 'normal', '--target', target, '--prefix', 'none', '-f', '{p}').splitlines():
            m = re.match(r'^(\S+) v(\S+)', line)
            if m:
                used.add((m.group(1), m.group(2)))
    crates = [p for p in json.loads(run('cargo', 'metadata', '--locked', '--format-version', '1'))['packages']
              if (p['name'], p['version']) in used and p['source']]
    crates.sort(key=lambda p: (p['name'], p['version']))

    texts, missing = {}, []  # Lizenztext -> [Bibliotheken]
    for p in crates:
        expr = re.sub(r'\s*/\s*', ' OR ', p['license'] or '')
        crate_dir = os.path.dirname(p['manifest_path'])
        files = license_files(crate_dir, expr)
        if not files and p['source'].startswith('git+'):
            root = repository_root(crate_dir)
            files = [os.path.join(root, f) for f in sorted(os.listdir(root)) if NAME.search(f) and os.path.isfile(os.path.join(root, f))]
        if not files:
            missing.append(f"{p['name']} {p['version']} ({expr or 'ohne Angabe'}), {p['repository'] or link(p)}")
        for f in files:
            texts.setdefault(read(f), []).append(f"{p['name']} {p['version']} ({expr})")

    # Sitzungskern: Quellen aus RustDesk und die C-Bibliotheken, aus denen er gebaut wird
    stand = dict(l.split('=', 1) for l in read(os.path.join(ROOT, 'kern', 'STAND')).split('\n') if re.match(r'^\w+=', l))
    texts.setdefault(read(os.path.join(ROOT, 'LICENSE')), []).append(
        f"Remote Manager Integriert (AGPL-3.0-only)\n"
        f"RustDesk {stand['version']}, https://github.com/rustdesk/rustdesk, Commit {stand['commit']}, Copyright Purslane Ltd. und Mitwirkende\n"
        "  (AGPL-3.0; Teile davon in kern/rustdesk, Änderungen in kern/patches)")
    texts.setdefault(read(os.path.join(ROOT, 'kern', 'rustdesk', 'libs', 'enigo', 'LICENSE')), []).append('enigo, in RustDesk enthaltene Fassung (MIT)')
    missing.append('scrap, in RustDesk enthaltene Fassung (MIT), Copyright Ram, https://github.com/quadrupleslap/scrap')
    sources = os.path.join(os.environ.get('RM_KERN_BAU') or os.path.expanduser('~/.cache/rm-kern'), 'quellen')
    for title, folder, names in (('libaom', 'aom', ('LICENSE', 'PATENTS')), ('libvpx', 'libvpx', ('LICENSE', 'PATENTS')),
                                 ('libyuv', 'libyuv', ('LICENSE', 'PATENTS')), ('Opus', 'opus', ('COPYING',))):
        for name in names:
            texts.setdefault(read(os.path.join(sources, folder, name)), []).append(f'{title} (C-Bibliothek des Sitzungskerns)')

    # Laufzeitteile, die der Linker (zig) einbindet
    zig = os.path.dirname(os.path.realpath(shutil.which('zig') or sys.exit('zig fehlt im PATH')))
    for title, rel in (('mingw-w64-Laufzeit', 'lib/libc/mingw/COPYING'), ('LLVM libunwind und compiler-rt', 'lib/libunwind/LICENSE.TXT')):
        texts.setdefault(read(os.path.join(zig, rel)), []).append(title)

    line = '=' * 80
    parts = ['In Remote Manager Integriert einkompilierte Bibliotheken und ihre Lizenztexte.\n'
             'Erzeugt mit tools/licenses.py – nicht von Hand ändern.\n'
             'Rust-Standardbibliothek: siehe rust-standardbibliothek.html']
    if missing:
        parts.append('Ohne eigene Lizenzdatei im Paket (Lizenzangabe und Projektadresse):\n' + '\n'.join(missing))
    for text, users in texts.items():
        parts.append(line + '\n' + '\n'.join(dict.fromkeys(users)) + '\n' + line + '\n\n' + text)
    write('bibliotheken.txt', '\n\n'.join(parts))

    std = glob.glob(os.path.join(run('rustc', '--print', 'sysroot').strip(), 'share', 'doc', 'rust', 'COPYRIGHT-library.html'))
    if not std:
        sys.exit('COPYRIGHT-library.html fehlt in der Rust-Werkzeugkette')
    write('rust-standardbibliothek.html', read(std[0]))
    print(f'{len(crates)} Bibliotheken, {len(texts)} verschiedene Lizenztexte, {len(missing)} ohne eigene Datei')
    print('\n'.join(missing))
    print('Lizenzangaben: ' + ' | '.join(sorted({p['license'] or 'ohne' for p in crates})))


main()
