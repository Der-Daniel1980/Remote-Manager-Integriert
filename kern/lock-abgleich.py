#!/usr/bin/env python3
"""Nimmt die Versionen aus der Cargo.lock von RustDesk in unsere auf, damit der Kern mit denselben Bibliotheken baut wie das Original.

Nach kern/uebernehmen.sh im Projektordner ausführen: python3 kern/lock-abgleich.py
Vorhandene Einträge bleiben; was am Ende niemand braucht, entfernt der nächste Aufruf von cargo selbst.
"""
import os
import re

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def packages(path):
    with open(os.path.join(ROOT, path), encoding='utf-8') as f:
        text = f.read().replace('\r\n', '\n')
    head, *rest = re.split(r'(?m)^\[\[package\]\]\n', text)
    out = {}
    for block in rest:
        block = re.split(r'(?m)^\[(?:\[patch|metadata|patch)', block)[0]
        field = lambda k: (re.search(rf'(?m)^{k} = "(.*?)"', block) or [None, None])[1]
        out[(field('name'), field('version'), field('source') or '')] = block.rstrip() + '\n'
    return head, out


def main():
    head, ours = packages('Cargo.lock')
    _, theirs = packages('kern/rustdesk/Cargo.lock')
    new = {k: v for k, v in theirs.items() if k[2] and k not in ours}
    ours.update(new)
    with open(os.path.join(ROOT, 'Cargo.lock'), 'w', encoding='utf-8', newline='\n') as f:
        f.write(head + '\n'.join('[[package]]\n' + v for _, v in sorted(ours.items())))
    print(f'{len(new)} Einträge ergänzt')


if __name__ == '__main__':
    main()
