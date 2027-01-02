#!/usr/bin/env python3
"""What an installed Kinwell Design does under weight: a long session on large
designs, being killed with work unsaved or half saved, and saving where there is
no room or no permission. Prints how long things took and how much memory the
app held.

    python packaging/stability.py PATH-TO-THE-APP [FOLDER-FOR-PICTURES]

Meant for CI, on Windows and macOS. It uses smoke.py's helpers and needs
smoke.py to have run first (the access token exists). It makes and mounts a
small disk, which needs an administrator on Windows.
"""

import base64
import json
import os
import random
import shutil
import stat
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from smoke import (  # noqa: E402
    MAC, WINDOWS, Assistant, data_folder, fail, happens, press_on_windows, run, wait_for,
)

SESSION_SECONDS = int(os.environ.get('SESSION_SECONDS', '240'))
# No single step of a person's work should take longer than this.
SLOW_SECONDS = 10

PROBLEMS = []
OUT = Path('dist/screenshots')


def problem(text):
    PROBLEMS.append(text)
    print(f'PROBLEM: {text}', flush=True)


def say(text):
    print(text, flush=True)


def megabytes(count):
    return f'{count / 1e6:.0f} MB'


# --- designs -----------------------------------------------------------------

def photo(width, height, seed):
    """A PNG that is about as heavy as a photograph: soft noise over a ramp."""
    tables = [bytes((base + b % 24) % 256 for b in range(256)) for base in range(200)]
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        rows += os.urandom(width * 3).translate(tables[(y * 200 // height + seed * 47) % 200])

    def chunk(kind, data):
        body = kind + data
        return struct.pack('>I', len(data)) + body + struct.pack('>I', zlib.crc32(body))

    header = struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0)
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', header)
            + chunk(b'IDAT', zlib.compress(bytes(rows), 1)) + chunk(b'IEND', b''))


SIZES = [('Feed', 1080, 1350), ('Story', 1080, 1920), ('Square', 1080, 1080)]


def design(file, formats, photos):
    assets = [
        {'id': 10 + i, 'name': f'photo-{i}.png', 'data': base64.b64encode(data).decode()}
        for i, data in enumerate(photos)
    ]
    document = {
        'formats': [
            {'id': i + 1, 'name': n, 'width': w, 'height': h}
            for i, (n, w, h) in enumerate(SIZES[:formats])
        ],
        'background': [255, 255, 255, 255],
        'layers': [],
        'assets': assets,
        'next_id': 100,
    }
    file.write_text(json.dumps({'version': 1, 'document': document}), encoding='utf-8')


# --- the app -----------------------------------------------------------------

class Memory:
    """How much the process holds, sampled while it runs."""

    def __init__(self, process):
        self.process = process
        self.now = 0
        self.peak = 0
        self.stop = threading.Event()
        threading.Thread(target=self.watch, daemon=True).start()

    def read(self):
        pid = self.process.pid
        if WINDOWS:
            import ctypes
            from ctypes import wintypes

            class Counters(ctypes.Structure):
                _fields_ = [('cb', wintypes.DWORD), ('faults', wintypes.DWORD)] + [
                    (name, ctypes.c_size_t) for name in (
                        'peak_working_set', 'working_set', 'peak_paged', 'paged',
                        'peak_nonpaged', 'nonpaged', 'pagefile', 'peak_pagefile', 'private')
                ]

            kernel = ctypes.windll.kernel32
            kernel.OpenProcess.restype = wintypes.HANDLE
            handle = kernel.OpenProcess(0x1000, False, pid)
            if not handle:
                return 0, 0
            counters = Counters()
            counters.cb = ctypes.sizeof(counters)
            kernel.K32GetProcessMemoryInfo(
                wintypes.HANDLE(handle), ctypes.byref(counters), counters.cb)
            kernel.CloseHandle(wintypes.HANDLE(handle))
            return counters.working_set, counters.peak_working_set
        if MAC:
            done = subprocess.run(
                ['ps', '-o', 'rss=', '-p', str(pid)], capture_output=True, text=True)
            now = int(done.stdout.strip() or 0) * 1024
            return now, now
        try:
            text = Path(f'/proc/{pid}/status').read_text()
        except OSError:
            return 0, 0
        values = dict(line.split(':', 1) for line in text.splitlines())
        kilobytes = lambda key: int(values.get(key, '0 kB').split()[0]) * 1024
        return kilobytes('VmRSS'), kilobytes('VmHWM')

    def watch(self):
        while not self.stop.wait(0.25) and self.process.poll() is None:
            now, peak = self.read()
            if now:
                self.now = now
                self.peak = max(self.peak, peak, now)


class Stalls:
    """Windows only: how long the window takes to answer the system, which is
    what makes it say "Not Responding"."""

    def __init__(self, process):
        self.process = process
        self.worst = 0.0
        self.stop = threading.Event()
        if WINDOWS:
            threading.Thread(target=self.watch, daemon=True).start()

    def window(self):
        import ctypes
        from ctypes import wintypes
        user = ctypes.windll.user32
        found = []

        @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
        def look(handle, _):
            pid = wintypes.DWORD()
            user.GetWindowThreadProcessId(handle, ctypes.byref(pid))
            if pid.value == self.process.pid and user.IsWindowVisible(handle):
                found.append(handle)
            return True

        user.EnumWindows(look, 0)
        return found[0] if found else None

    def watch(self):
        import ctypes
        user = ctypes.windll.user32
        while not self.stop.wait(0.1) and self.process.poll() is None:
            handle = self.window()
            if handle is None:
                continue
            answer = ctypes.c_size_t()
            began = time.monotonic()
            user.SendMessageTimeoutW(
                ctypes.c_void_p(handle), 0, 0, 0, 0, 60000, ctypes.byref(answer))
            self.worst = max(self.worst, time.monotonic() - began)

    def take(self):
        worst, self.worst = self.worst, 0.0
        return worst


KEYS = {
    'save': ((0x11, 0x53), 'keystroke "s" using command down', 'ctrl+s'),
    'next': ((0x11, 0x09), 'key code 48 using control down', 'ctrl+Tab'),
    'tab': ((0x09,), 'key code 48', 'Tab'),
    'enter': ((0x0D,), 'key code 36', 'Return'),
    'escape': ((0x1B,), 'key code 53', 'Escape'),
}


class App:
    """The running app, with what is watched about it."""

    def __init__(self, path, processes, *files):
        errors = OUT / f'stability-app-{len(processes)}.txt'
        self.errors = errors
        with errors.open('wb') as out:
            self.process = subprocess.Popen([path, *map(str, files)], stdout=out, stderr=out)
        processes.append(self.process)
        self.memory = Memory(self.process)
        self.stalls = Stalls(self.process)
        self.assistant = Assistant(path)

    def press(self, name):
        windows, mac, linux = KEYS[name]
        if WINDOWS:
            press_on_windows(self.process, windows)
        elif MAC:
            run('osascript',
                '-e', 'tell application "System Events"',
                '-e', f'set frontmost of (first process whose unix id is {self.process.pid}) to true',
                '-e', 'delay 0.5',
                '-e', mac,
                '-e', 'end tell')
        else:
            run('xdotool', 'search', '--sync', '--onlyvisible', '--all', '--pid',
                str(self.process.pid), '--name', '.', 'windowfocus', '--sync')
            time.sleep(0.3)
            run('xdotool', 'key', linux)

    def design(self):
        return self.assistant.design()

    def edit(self, *commands):
        done, text = self.assistant.tool(
            'edit_design', {'summary': 'Stability', 'commands': list(commands)})
        if not done:
            fail(f'edit_design {commands}: {text[:500]}')

    def kill(self):
        self.memory.stop.set()
        self.stalls.stop.set()
        self.process.kill()
        self.process.wait(timeout=30)
        self.assistant.close()

    def alive(self, doing):
        if self.process.poll() is not None:
            said = self.errors.read_text(errors='replace')[-3000:]
            fail(f'the app stopped while {doing}, code {self.process.returncode}: {said}')


def picture(name):
    path = OUT / f'stability-{name}.png'
    if WINDOWS:
        script = (
            'Add-Type -AssemblyName System.Drawing, System.Windows.Forms; '
            '$s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; '
            '$i = New-Object System.Drawing.Bitmap $s.Width, $s.Height; '
            '[System.Drawing.Graphics]::FromImage($i).CopyFromScreen(0, 0, 0, 0, $i.Size); '
            f"$i.Save('{path.resolve()}')"
        )
        subprocess.run(['powershell', '-NoProfile', '-Command', script], timeout=60)
    elif MAC:
        subprocess.run(['screencapture', '-x', str(path)], timeout=60)
    else:
        subprocess.run(['import', '-window', 'root', str(path)], timeout=60)


def contains(file, words):
    try:
        return words.encode() in file.read_bytes()
    except OSError:
        return False


def save(app, file, words, what):
    """Ctrl+S, and how long until the words are in the file."""
    time.sleep(1)
    for attempt in (1, 2, 3):
        began = time.monotonic()
        app.press('save')
        if happens(lambda: contains(file, words), 30):
            took = time.monotonic() - began
            say(f'   saved {what} ({megabytes(file.stat().st_size)}) within {took:.1f} s of the keys')
            return
        say(f'   not saved after press {attempt}')
    picture(f'not-saved-{what}')
    fail(f'{what} was not saved')


def formats_of(app):
    return len(app.design()['formats'])


def switch_to(app, formats):
    """Ctrl+Tab until the design with this many formats is in front."""
    for _ in range(4):
        if formats_of(app) == formats:
            return
        app.press('next')
        time.sleep(1)
    picture('tabs')
    fail(f'Ctrl+Tab did not bring the design with {formats} formats to the front')


def place_photos(app, count):
    for i in range(count):
        app.edit({'op': 'add_image', 'picture': 10 + i, 'format': 1, 'name': f'Photo {i}',
                  'x': 40 + 500 * (i % 2), 'y': 60 + 620 * (i // 2), 'width': 480})
    app.edit(
        {'op': 'add_layer', 'kind': 'rect', 'format': 1, 'name': 'Box',
         'x': 90, 'y': 900, 'width': 900, 'height': 300, 'style': {'fill': '#10b0b8'}},
        {'op': 'add_layer', 'kind': 'text', 'format': 1, 'name': 'Headline',
         'x': 90, 'y': 960, 'width': 900, 'height': 120, 'text': 'Headline'})


def ids(app):
    found = app.design()['layers']
    return {layer['name']: layer['id'] for layer in found}


def words(app):
    return json.dumps(app.design()['layers'], ensure_ascii=False)


# --- the long session --------------------------------------------------------

def opened(app, formats, photos):
    def ready():
        app.alive('opening')
        seen = app.design()
        return len(seen['formats']) == formats and len(seen.get('pictures', [])) == photos

    wait_for('the design did not finish opening', ready, 180)


def session(path, work, processes):
    say('== A long session on two large designs ==')
    big, second = work / 'big.kinwell', work / 'second.kinwell'
    design(big, 3, [photo(4000, 3000, i) for i in range(4)])
    design(second, 2, [photo(4000, 3000, i + 4) for i in range(2)])
    say(f'   files of {megabytes(big.stat().st_size)} and {megabytes(second.stat().st_size)}')

    began = time.monotonic()
    app = App(path, processes, big, second)
    app.design()
    say(f'   first answer {time.monotonic() - began:.1f} s after starting')
    wait_for('neither design opened', lambda: formats_of(app) in (2, 3), 180)
    time.sleep(3)
    say(f'   both asked for, {time.monotonic() - began:.1f} s after starting; '
        f'holds {megabytes(app.memory.now)}')
    picture('opened')
    designs = {3: (big, 4), 2: (second, 2)}
    for count, (_, photos) in designs.items():
        switch_to(app, count)
        opened(app, count, photos)
        place_photos(app, photos)
    say(f'   photos placed; holds {megabytes(app.memory.now)}, peak {megabytes(app.memory.peak)}')
    app.stalls.take()

    times, held, stalls = {}, [], []
    random.seed(1)

    def timed(what, act):
        start = time.monotonic()
        act()
        times.setdefault(what, []).append(time.monotonic() - start)

    def tool(name, arguments):
        done, text = app.assistant.tool(name, arguments)
        if not done:
            fail(f'{name}: {text[:500]}')

    began = time.monotonic()
    step, current, slept = 0, formats_of(app), False
    while time.monotonic() - began < SESSION_SECONDS:
        step += 1
        app.alive('being edited')
        found = ids(app)
        shot = found[f'Photo {random.randrange(designs[current][1])}']
        kind = step % 8
        if kind == 0:
            timed('move a photo', lambda: app.edit(
                {'op': 'set_geometry', 'layer': shot, 'format': 1,
                 'x': random.randrange(500), 'y': random.randrange(800)}))
        elif kind == 1:
            timed('adjust a photo', lambda: app.edit(
                {'op': 'adjust_photo', 'layer': shot,
                 'photo': {'brightness': random.randrange(-30, 30),
                           'contrast': random.randrange(-30, 30)}}))
        elif kind == 2:
            timed('change words', lambda: app.edit(
                {'op': 'set_text', 'layer': found['Headline'], 'text': f'Step {step}'}))
        elif kind == 3:
            timed('add and delete', lambda: (
                app.edit({'op': 'add_layer', 'kind': 'ellipse', 'format': 1, 'name': 'Dot',
                          'x': 10, 'y': 10, 'width': 200, 'height': 200}),
                app.edit({'op': 'delete_layer', 'layer': ids(app)['Dot']})))
        elif kind == 4:
            # Together: each design has its own history.
            timed('change words', lambda: app.edit(
                {'op': 'set_text', 'layer': found['Headline'], 'text': f'Step {step}'}))
            timed('undo', lambda: tool('undo_ai_edit', {}))
        elif kind == 5:
            timed('change words', lambda: app.edit(
                {'op': 'set_text', 'layer': found['Headline'], 'text': f'Step {step}'}))
            timed('undo', lambda: tool('undo_ai_edit', {}))
            timed('redo', lambda: tool('redo_ai_edit', {}))
        elif kind == 6:
            timed('draw every format', lambda: app.assistant.ask(
                'tools/call', {'name': 'render_design', 'arguments': {'max_side': 1080}}))
        else:
            timed('read the design', app.design)
        time.sleep(0.4)
        if step % 30 == 0:
            held.append(app.memory.now)
            stalls.append(app.stalls.take())
            current = 5 - current
            start = time.monotonic()
            switch_to(app, current)
            times.setdefault('switch designs (with the key press)', []).append(
                time.monotonic() - start)
        if not slept and time.monotonic() - began > SESSION_SECONDS / 2:
            # Long enough for the app to let go of the photos' full size.
            slept = True
            time.sleep(40)
            say(f'   at rest it holds {megabytes(app.memory.now)}')

    held.append(app.memory.now)
    stalls.append(app.stalls.take())
    say(f'   {step} steps in {SESSION_SECONDS} s')
    say(f'   {"step":40} {"times":>5} {"median":>7} {"95%":>7} {"worst":>7}')
    for what, taken in times.items():
        ordered = sorted(taken)
        high = ordered[int(len(ordered) * 0.95)]
        say(f'   {what:40} {len(taken):5} {statistics.median(taken):7.2f} '
            f'{high:7.2f} {ordered[-1]:7.2f}')
        if ordered[-1] > SLOW_SECONDS:
            problem(f'"{what}" once took {ordered[-1]:.1f} s')
    say(f'   memory every 30 steps: {", ".join(megabytes(m) for m in held)}')
    say(f'   peak {megabytes(app.memory.peak)}')
    if WINDOWS:
        say(f'   longest the window did not answer, every 30 steps: '
            f'{", ".join(f"{s:.2f} s" for s in stalls)}')
        if max(stalls) > 2:
            problem(f'the window did not answer for {max(stalls):.1f} s')
    if len(held) >= 6:
        third = len(held) // 3
        first, last = statistics.mean(held[:third]), statistics.mean(held[-third:])
        if last > first * 1.4 + 2e8:
            problem(f'memory grew from {megabytes(first)} to {megabytes(last)}')
    picture('after-session')

    for count, (file, _) in designs.items():
        switch_to(app, count)
        app.edit({'op': 'set_text', 'layer': ids(app)['Headline'], 'text': f'Saved {count}'})
        save(app, file, f'Saved {count}', file.stem)
    return app, designs


# --- killed ------------------------------------------------------------------

def recovery_copies():
    folder = data_folder() / ('Recovery' if WINDOWS or MAC else 'recovery')
    return sorted(folder.glob('*.kinwell'))


def killed_with_unsaved_work(path, app, designs, processes):
    say('== Killed with two designs unsaved ==')
    for count in designs:
        switch_to(app, count)
        app.edit({'op': 'set_text', 'layer': ids(app)['Headline'], 'text': f'Unsaved {count}'})
    # A copy is written ten seconds after an edit.
    time.sleep(25)
    app.kill()
    copies = recovery_copies()
    say(f'   copies left: {", ".join(f"{c.name} {megabytes(c.stat().st_size)}" for c in copies)}')
    for count in designs:
        if not any(contains(c, f'Unsaved {count}') for c in copies):
            problem(f'no copy holds the unsaved work of the design with {count} formats')

    began = time.monotonic()
    app = App(path, processes)
    app.design()
    time.sleep(3)
    picture('recover-dialog')
    back = set()
    for round_ in range(2):
        before = words(app)
        # In each row: Delete, then Recover.
        app.press('tab')
        app.press('tab')
        app.press('enter')

        def arrived():
            app.alive('recovering')
            return words(app) != before and 'Unsaved' in words(app)

        if not happens(arrived, 90):
            picture(f'not-recovered-{round_}')
            problem(f'design {round_ + 1} was not recovered with the keyboard')
            break
        back.add(formats_of(app))
        say(f'   recovered the design with {formats_of(app)} formats, '
            f'{time.monotonic() - began:.1f} s after starting')
        time.sleep(2)
    picture('recovered')
    for count, (file, _) in designs.items():
        if count not in back:
            continue
        switch_to(app, count)
        if f'Unsaved {count}' not in words(app):
            problem(f'the recovered design with {count} formats lacks the last edit')
            continue
        save(app, file, f'Unsaved {count}', f'recovered {file.stem}')
    app.kill()


def killed_while_saving(path, work, processes):
    say('== Killed while saving ==')
    file = work / 'big.kinwell'
    shutil.rmtree(recovery_copies()[0].parent, ignore_errors=True) if recovery_copies() else None
    old = 'Headline'
    for delay in (0.0, 0.1, 0.25, 0.5):
        app = App(path, processes, file)
        opened(app, 3, 4)
        old = next(
            (p for p in (old, 'Saved 3', 'Unsaved 3') if contains(file, f'"{p}"')), old)
        new = f'Kill after {delay}'
        if 'Headline' not in ids(app):
            # The session did not get as far as saving.
            place_photos(app, 4)
            save(app, file, 'Headline', 'big')
        app.edit({'op': 'set_text', 'layer': ids(app)['Headline'], 'text': new})
        time.sleep(1)
        app.press('save')
        time.sleep(delay)
        app.kill()
        try:
            text = file.read_text(encoding='utf-8')
            document = json.loads(text)['document']
        except (OSError, ValueError, KeyError) as error:
            problem(f'killed {delay} s into saving, the file cannot be read: {error}')
            return
        state = 'new' if new in text else 'old'
        left = sorted(p.name for p in work.glob('big*') if p != file)
        say(f'   killed {delay} s after the keys: the file is whole, with the {state} words, '
            f'{len(document["assets"])} photos; beside it {left or "nothing"}')
        if len(document['assets']) != 4:
            problem(f'killed {delay} s into saving, photos are missing from the file')
        old = new if state == 'new' else old


# --- no room, no permission ----------------------------------------------------

class SmallDisk:
    """A disk of 48 MB, made for the purpose."""

    def __init__(self, work):
        self.work = work
        if WINDOWS:
            self.image = work / 'small.vhd'
            self.folder = work / 'disk'
            self.folder.mkdir()
            self.diskpart(
                f'create vdisk file="{self.image}" maximum=48 type=fixed',
                'attach vdisk',
                'create partition primary',
                'format fs=ntfs quick',
                f'assign mount="{self.folder}"')
        elif MAC:
            self.image = work / 'small.dmg'
            self.folder = work / 'disk'
            self.folder.mkdir()
            run('hdiutil', 'create', '-size', '48m', '-fs', 'HFS+', '-volname', 'Small',
                str(self.image))
            run('hdiutil', 'attach', str(self.image), '-nobrowse', '-mountpoint',
                str(self.folder))
        else:
            self.folder = work / 'disk'
            self.folder.mkdir()
            run('mount', '-t', 'tmpfs', '-o', 'size=48m', 'tmpfs', str(self.folder))

    def diskpart(self, *lines):
        script = self.work / 'diskpart.txt'
        script.write_text('\n'.join([*lines, '']), encoding='ascii')
        run('diskpart', '/s', str(script))

    def fill(self):
        filler = self.folder / 'filler'
        with filler.open('wb', buffering=0) as out:
            for size in (1 << 20, 1 << 14, 1 << 10):
                try:
                    while out.write(b'\x01' * size):
                        pass
                except OSError:
                    pass
        say(f'   filled the disk: {shutil.disk_usage(self.folder).free} bytes free')

    def empty(self):
        (self.folder / 'filler').unlink()

    def close(self):
        try:
            if WINDOWS:
                self.diskpart(f'select vdisk file="{self.image}"', 'detach vdisk')
            elif MAC:
                run('hdiutil', 'detach', str(self.folder), '-force')
            else:
                run('umount', str(self.folder))
        except (SystemExit, OSError, subprocess.SubprocessError) as error:
            say(f'   could not remove the small disk: {error}')


def refused(app, file, words_, what):
    """Ctrl+S where it cannot work: the file must stay as it was."""
    before = file.read_bytes()
    time.sleep(1)
    app.press('save')
    time.sleep(2)
    picture(what)
    time.sleep(6)
    picture(f'{what}, later')
    app.alive(f'saving with {what}')
    app.design()
    # Whatever it said is put away again.
    app.press('escape')
    after = file.read_bytes() if file.exists() else None
    if after != before:
        state = 'gone' if after is None else f'{len(after)} bytes, was {len(before)}'
        if after is not None and words_.encode() in after:
            say(f'   {what}: the file was written all the same')
        else:
            problem(f'{what}: the file was damaged ({state})')
        return False
    left = sorted(p.name for p in file.parent.glob('*.tmp'))
    if left:
        problem(f'{what}: left behind {left}')
    say(f'   {what}: the file is as it was, the app is still running')
    return True


def no_room(path, work, processes):
    say('== Saving on a full disk ==')
    disk = SmallDisk(work)
    try:
        file = disk.folder / 'card.kinwell'
        design(file, 2, [photo(1800, 1350, 9)])
        say(f'   a design of {megabytes(file.stat().st_size)}')
        app = App(path, processes, file)
        opened(app, 2, 1)
        place_photos(app, 1)
        save(app, file, 'Headline', 'card')
        app.edit({'op': 'set_text', 'layer': ids(app)['Headline'], 'text': 'While full'})
        disk.fill()
        refused(app, file, 'While full', 'full disk')

        export = disk.folder / 'export'
        done = subprocess.run(
            [path, '--export', str(export), str(file)], capture_output=True, text=True,
            errors='replace', timeout=120)
        say(f'   exporting there: exit code {done.returncode}, {done.stderr.strip()[-300:]}')
        if done.returncode == 0:
            whole = all(p.stat().st_size for p in export.glob('*.png'))
            if not whole:
                problem('export to a full disk said it worked and left empty files')
        shutil.rmtree(export, ignore_errors=True)

        disk.empty()
        save(app, file, 'While full', 'card once there is room')
        app.kill()
    finally:
        disk.close()


def read_only(file, folder, locked):
    if WINDOWS:
        os.chmod(file, stat.S_IREAD if locked else stat.S_IREAD | stat.S_IWRITE)
    else:
        os.chmod(file, 0o444 if locked else 0o644)
        os.chmod(folder, 0o555 if locked else 0o755)


def no_permission(path, work, processes):
    say('== Saving without permission ==')
    folder = work / 'locked'
    folder.mkdir()
    file = folder / 'card.kinwell'
    design(file, 2, [photo(1800, 1350, 9)])
    app = App(path, processes, file)
    opened(app, 2, 1)
    place_photos(app, 1)
    save(app, file, 'Headline', 'card')
    app.edit({'op': 'set_text', 'layer': ids(app)['Headline'], 'text': 'While locked'})
    read_only(file, folder, True)
    try:
        refused(app, file, 'While locked', 'read-only file and folder')
    finally:
        read_only(file, folder, False)
    save(app, file, 'While locked', 'card once allowed')
    if not WINDOWS:
        app.edit({'op': 'set_text', 'layer': ids(app)['Headline'], 'text': 'File alone locked'})
        os.chmod(file, 0o444)
        refused(app, file, 'File alone locked', 'read-only file in an open folder')
        os.chmod(file, 0o644)
    app.kill()


def main():
    global OUT
    if not os.environ.get('CI'):
        fail('only for CI: it writes into the app data of the person running it')
    if len(sys.argv) not in (2, 3):
        fail('usage: stability.py PATH-TO-THE-APP [FOLDER-FOR-PICTURES]')
    path = str(Path(sys.argv[1]).resolve())
    if len(sys.argv) == 3:
        OUT = Path(sys.argv[2])
    OUT.mkdir(parents=True, exist_ok=True)
    home = data_folder()
    home.mkdir(parents=True, exist_ok=True)
    (home / 'assistant.json').write_text('{"keep_connections": true}', encoding='utf-8')
    (home / 'guide-seen').write_bytes(b'')
    shutil.rmtree(home / ('Recovery' if WINDOWS or MAC else 'recovery'), ignore_errors=True)

    processes = []
    work = Path(tempfile.mkdtemp(prefix='kinwell-stability-')).resolve()

    def part(act, *arguments):
        """Runs one part. The others still run after one fails."""
        try:
            return act(path, *arguments, processes)
        except (Exception, SystemExit) as error:
            traceback.print_exc()
            picture(f'failed-{act.__name__}')
            problem(f'{act.__name__}: {error}')
            return None
        finally:
            if act is not session:
                stop_all()

    def stop_all():
        for process in processes:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=30)

    try:
        made = part(session, work)
        if made:
            app, designs = made
            part_killed = lambda p, procs: killed_with_unsaved_work(p, app, designs, procs)
            part_killed.__name__ = 'killed_with_unsaved_work'
            part(part_killed)
        stop_all()
        if (work / 'big.kinwell').exists():
            part(killed_while_saving, work)
        part(no_room, work)
        part(no_permission, work)
    finally:
        stop_all()
        shutil.rmtree(work, ignore_errors=True)
    if PROBLEMS:
        fail(f'{len(PROBLEMS)} problems:\n  ' + '\n  '.join(PROBLEMS))
    say('The stability test passed.')


if __name__ == '__main__':
    main()
