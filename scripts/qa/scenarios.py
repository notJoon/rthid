#!/usr/bin/env python3
"""Replay iTerm2 QA scenarios for rthid and save screenshots to check by eye.

Scenarios:
  fit-zoom-fit  Original at Fit, '+' to the first zoom step, '-' back to Fit.
                The image must be visible in the first and last shots.
  narrow        Dithered 1x1 image, then drop a 40x3000 image (one cell column
                at Fit). No bar from the previous square may stay on the first row
                (#30).
  resize        Resize the window three times, quit, and count rthid lines left
                in the shell scrollback. Prints `leaked N`; N must be 0 (#29).

Regression scenarios work in /tmp/rthid-qa-work (recreated on each run, and the
same path for every build because dialogs size to it), save the screen text after
every step to OUT/text/*.txt and print short checks. Run them with two
builds and `--compare` the output directories:
  editor        Dither, zoom/pan, minimap toggle, brush stroke, undo/redo, key
                overlay, new layer, Ctrl+S, PNG export, quit and reopen the session.
  presets       Edit a preset copy and save it (P), save a template, change Dot and
                restore the template (T), delete the preset. Keeps config.toml.
  export        PNG, ZIP and SVG export, overwrite confirmation, F2 DPI field.
  life          G runs Life, a dialog pauses it, G stops it and restores the frame.
                Prints `life running=… paused=… resumed=… restored=…`, all `yes`.
  minimap       Zoom in, then click, drag, and drag off the minimap. Cell positions
                assume the default --size.

Every scenario runs in one new iTerm2 window with its own config file, so the
user's config is untouched. See iterm2.py for the required permissions.

Usage:
  cargo build --release
  python3 scripts/qa/scenarios.py [--out-dir /tmp/rthid-qa] [--bin PATH] [--at X,Y]
      [--size 1280x760] [--keep-window] [SCENARIO ...]
  python3 scripts/qa/scenarios.py --compare DIR_A DIR_B

Regression check between two builds:
  python3 scripts/qa/scenarios.py --bin bin/main --out-dir /tmp/qa-main editor presets export life minimap
  python3 scripts/qa/scenarios.py --bin bin/pr --out-dir /tmp/qa-pr editor presets export life minimap
  python3 scripts/qa/scenarios.py --compare /tmp/qa-main /tmp/qa-pr
--compare diffs the screen text and the files the app wrote (ZIPs by member)
and exits 1 on any difference.
"""
import argparse
import difflib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import zipfile
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import iterm2  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SAMPLE = os.path.join(REPO, 'sample', 'pratt.PNG')
# Lines only rthid draws: help line, status line and panel borders.
# One path for every build: dialogs size to it and sessions store it.
WORK = os.path.join(os.path.realpath('/tmp'), 'rthid-qa-work')
LEAK = re.compile(r'o: open \||Fit \((?:sextant|quadrant)\)|┌rthid|┌Parameters|┌Brush|┌Layers')


def write_png(path, width, height, rgb):
    rows = b''.join(b'\0' + b''.join(bytes(rgb(x, y)) for x in range(width)) for y in range(height))
    chunk = lambda kind, data: (struct.pack('>I', len(data)) + kind + data
                                + struct.pack('>I', zlib.crc32(kind + data)))
    with open(path, 'wb') as f:
        f.write(b'\x89PNG\r\n\x1a\n'
                + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0))
                + chunk(b'IDAT', zlib.compress(rows)) + chunk(b'IEND', b''))


def default_bin():
    meta = subprocess.run(['cargo', 'metadata', '--format-version', '1', '--no-deps'],
                          cwd=REPO, capture_output=True, text=True, check=True)
    return os.path.join(json.loads(meta.stdout)['target_directory'], 'release', 'rthid')


class Run:
    def __init__(self, args):
        self.out, self.bin = args.out_dir, args.bin
        self.width, self.height = args.size
        self.wid = iterm2.open_window(self.width, self.height, f"cd '{self.out}'", args.at)
        time.sleep(1)

    def rthid(self, image, config=None):
        # Clear the screen and scrollback first so leak counts start from zero.
        iterm2.send(self.wid, "clear; printf '\\e[3J'\r")
        time.sleep(1)
        config = config or f'{self.out}/config.toml'
        iterm2.send(self.wid, f"'{self.bin}' '{image}' --config '{config}'\r")
        time.sleep(3)

    def screen(self):
        rows = int(iterm2.size(self.wid).split(', ')[1])
        return '\n'.join(iterm2.contents(self.wid).splitlines()[-rows:])

    def status(self):
        return self.screen().splitlines()[-1].strip()

    def dump(self, name):
        os.makedirs(os.path.join(self.out, 'text'), exist_ok=True)
        with open(os.path.join(self.out, 'text', f'{name}.txt'), 'w') as f:
            f.write(self.screen() + '\n')
        print(f'  {name}: {self.status()}')

    def work(self):
        """Start a regression scenario in a fresh WORK with the sample and an empty config."""
        shutil.rmtree(WORK, ignore_errors=True)
        os.makedirs(WORK)
        shutil.copy(SAMPLE, os.path.join(WORK, 'pratt.png'))
        open(os.path.join(WORK, 'config.toml'), 'w').close()
        iterm2.send(self.wid, f"cd '{WORK}'\r")

    def keys(self, text, wait=1.5):
        iterm2.send(self.wid, text)
        time.sleep(wait)

    def shot(self, name):
        print(iterm2.capture(self.wid, os.path.join(self.out, f'{name}.png')))

    def quit(self):
        self.keys('q')
        if 'discard changes' in self.screen():
            self.keys('y')

    def keep(self, *names):
        """Copy files the app wrote in WORK into OUT/files for --compare."""
        files = os.path.join(self.out, 'files')
        os.makedirs(files, exist_ok=True)
        for name in names:
            src, dst = os.path.join(WORK, name), os.path.join(files, name)
            if os.path.isdir(src):
                shutil.rmtree(dst, ignore_errors=True)
                shutil.copytree(src, dst)
            elif os.path.exists(src):
                shutil.copy(src, dst)
            else:
                print(f'  missing {name}')


def fit_zoom_fit(run):
    run.rthid(SAMPLE)
    run.shot('fit-zoom-fit-1-fit')
    run.keys('+')
    run.shot('fit-zoom-fit-2-zoomed')
    run.keys('-')
    run.shot('fit-zoom-fit-3-fit')
    run.quit()


def narrow(run):
    tiny, tall = (os.path.join(run.out, name) for name in ('tiny1x1.png', 'narrow40x3000.png'))
    # White dithers to white with the default palette, so a leftover bar stands out.
    write_png(tiny, 1, 1, lambda x, y: (255, 255, 255))
    write_png(tall, 40, 3000, lambda x, y: (x * 6, y % 256, 64))
    run.rthid(tiny)
    run.keys(' ')
    run.keys('{paste ' + tall + '}', wait=2.5)
    run.shot('narrow-after-drop')
    run.quit()


def resize(run):
    run.rthid(SAMPLE)
    for width, height in [(800, 500), (300, 150)] * 3:
        iterm2.resize(run.wid, width, height)
        time.sleep(0.5)
    iterm2.resize(run.wid, run.width, run.height)
    time.sleep(1.5)
    run.quit()
    leaked = [line for line in iterm2.contents(run.wid).splitlines() if LEAK.search(line)]
    print(f'leaked {len(leaked)}')
    for line in leaked[:5]:
        print('  ' + line.rstrip()[:120])


def steps(run, prefix, *pairs):
    for name, keys in pairs:
        for key in keys:
            run.keys(key, wait=0.4)
        time.sleep(1.5)
        run.dump(f'{prefix}-{name}')


def editor(run):
    run.work()
    run.rthid('pratt.png', 'config.toml')
    steps(run, 'editor',
          ('dither', [' ']),
          ('zoom-pan', ['+', '+', '{wheel down 50 20}', '{drag 50 20 30 15}', 'm']),
          ('brush-stroke', ['b', '{drag 40 20 70 25}']),
          ('undo', ['u']),
          ('redo', ['U']),
          ('keys', ['?']),
          ('keys-all', ['\x1b[B', '\x1b[B', '\t', '?', '\x1b[B']),
          ('keys-closed', ['\x1b']),
          ('layers', ['n', '\t', '\t', '\t', 'v', 'v', '\x1b[A']),
          ('save', ['\x13']),
          ('export-png', ['E', '\r']))
    run.quit()
    run.rthid('pratt.rthid', 'config.toml')
    steps(run, 'editor', ('reopen', []), ('reopen-undo', ['u']))
    run.quit()
    run.keep('pratt.rthid', 'pratt-image.png')


def presets(run):
    run.work()
    run.rthid('pratt.png', 'config.toml')
    steps(run, 'presets',
          ('dither', [' ']),
          ('list', ['P']),
          ('edit-copy', ['e']),
          ('color', ['j', '\r', '\x7f' * 7, '#c33\r']),
          ('save-apply', ['s']),
          ('templates', ['T']),
          ('template-name', ['n', 'qa-template']),
          ('template-saved', ['\r']),
          ('dot-changed', ['j', 'l', 'l']),
          ('template-restored', ['T', '\r']),
          ('delete-ask', ['P', '\x1b[B' * 7, 'x']),
          ('delete', ['y']),
          ('closed', ['\x1b']))
    run.quit()
    run.keep('config.toml')


def export(run):
    run.work()
    run.rthid('pratt.png', 'config.toml')
    steps(run, 'export',
          ('dither', [' ']),
          ('png', ['E', '\r']),
          ('zip-dialog', ['E', '\t']),
          ('zip', ['\r']),
          ('svg-dialog', ['E', '\t', '\t']),
          ('svg', ['\r']),
          ('overwrite-ask', ['E', '\t', '\r']),
          ('overwrite', ['y']),
          ('dpi-field', ['E', '\x1bOQ']),
          ('closed', ['\x1b']))
    run.quit()
    run.keep('pratt-image.png', 'pratt-image.zip', 'pratt-image.svg')


def life(run):
    run.work()
    run.rthid('pratt.png', 'config.toml')
    run.keys(' ', wait=2)
    # ponytail: Life frames depend on timing, so check that the screen moves or holds,
    # not which frame it shows. Help and status lines are left out.
    preview = lambda: run.screen().splitlines()[:-2]
    still = preview()
    run.keys('G', wait=1)
    a = preview()
    time.sleep(1)
    b = preview()
    run.keys('E', wait=1)
    c = preview()
    time.sleep(1.5)
    d = preview()
    run.keys('\x1b', wait=1)
    e = preview()
    run.keys('G', wait=1.5)
    yes = lambda ok: 'yes' if ok else 'no'
    print(f'life running={yes(still != a != b)} paused={yes(c == d)} '
          f'resumed={yes(e != d)} restored={yes(preview() == still)}')
    run.dump('life-stopped')
    run.quit()


def minimap(run):
    run.work()
    run.rthid('pratt.png', 'config.toml')
    steps(run, 'minimap',
          ('zoomed', [' ', '+', '+']),
          ('click', ['{click 113 4}']),
          ('drag', ['{drag 113 4 124 6}']),
          ('drag-off', ['{drag 124 6 80 20}']))
    run.quit()


SCENARIOS = {'fit-zoom-fit': fit_zoom_fit, 'narrow': narrow, 'resize': resize, 'editor': editor,
             'presets': presets, 'export': export, 'life': life, 'minimap': minimap}


def compare(a, b):
    """Diff OUT/text and OUT/files of two runs; returns the number of differing files."""
    def read(root, rel):
        path = os.path.join(root, rel)
        if rel.endswith('.zip'):
            with zipfile.ZipFile(path) as z:
                return {n: z.read(n) for n in sorted(z.namelist())}
        return open(path, 'rb').read()

    def listing(root):
        found = set()
        for sub in ('text', 'files'):
            for d, _, names in os.walk(os.path.join(root, sub)):
                found |= {os.path.relpath(os.path.join(d, n), root) for n in names}
        return found

    left, right = listing(a), listing(b)
    bad = 0
    for rel in sorted(left ^ right):
        print(f'only in {a if rel in left else b}: {rel}')
        bad += 1
    for rel in sorted(left & right):
        x, y = read(a, rel), read(b, rel)
        if x == y:
            continue
        bad += 1
        print(f'differs: {rel}')
        if rel.endswith('.txt') or rel.endswith('.toml'):
            sys.stdout.writelines(difflib.unified_diff(
                x.decode().splitlines(True), y.decode().splitlines(True), a, b, n=0))
    print(f'{len(left & right)} files compared, {bad} differ')
    return bad


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('scenarios', nargs='*', metavar='SCENARIO', help=', '.join(SCENARIOS))
    p.add_argument('--out-dir', default='/tmp/rthid-qa')
    p.add_argument('--bin')
    p.add_argument('--at', default='0,25', type=lambda s: tuple(map(int, s.split(','))),
                   help='top left corner of the window in global screen points')
    p.add_argument('--size', default='1280x760', type=lambda s: tuple(map(int, s.split('x'))),
                   help='window size in points')
    p.add_argument('--keep-window', action='store_true')
    p.add_argument('--compare', nargs=2, metavar='DIR')
    args = p.parse_args()
    if args.compare:
        sys.exit(1 if compare(*args.compare) else 0)
    unknown = set(args.scenarios) - set(SCENARIOS)
    if unknown:
        p.error(f'unknown scenario: {", ".join(sorted(unknown))}')
    args.out_dir = os.path.abspath(args.out_dir)
    args.bin = os.path.abspath(args.bin or default_bin())
    os.makedirs(args.out_dir, exist_ok=True)
    run = Run(args)
    try:
        for name in args.scenarios or SCENARIOS:
            print(f'== {name}')
            SCENARIOS[name](run)
    finally:
        if not args.keep_window:
            iterm2.send(run.wid, 'exit\r')


if __name__ == '__main__':
    main()
