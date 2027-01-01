#!/usr/bin/env python3
"""Smoke test of an installed Kinwell Design: start it on a design, add layers
over its AI connection, save with the keyboard, quit, open the file again and
export it.

    python packaging/smoke.py PATH-TO-THE-APP [FOLDER-FOR-A-FAILURE-PICTURE]

Meant for CI: it writes into the user's app data folder (it turns "Allow AI
connections" on there). It needs only the Python standard library. On Linux it
also needs xdotool and a window manager.
"""

import ctypes
import json
import os
import queue
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

WINDOWS = sys.platform == 'win32'
MAC = sys.platform == 'darwin'

BLANK = {
    'version': 1,
    'document': {
        'formats': [
            {'id': 1, 'name': 'Feed', 'width': 1080, 'height': 1350},
            {'id': 2, 'name': 'Story', 'width': 1080, 'height': 1920},
        ],
        'background': [255, 255, 255, 255],
        'layers': [],
        'assets': [],
        'next_id': 3,
    },
}
WORDS = 'Smoke test: café'


def fail(message):
    raise SystemExit(f'FAILED: {message}')


def data_folder():
    if WINDOWS:
        return Path(os.environ['LOCALAPPDATA']) / 'Kinwell Design'
    if MAC:
        return Path.home() / 'Library/Application Support/Kinwell Design'
    state = os.environ.get('XDG_STATE_HOME') or Path.home() / '.local/state'
    return Path(state) / 'kinwell-design'


class Assistant:
    """What an AI assistant does: talk to the open app through `mcp-stdio`."""

    def __init__(self, app):
        self.process = subprocess.Popen(
            [app, 'mcp-stdio'], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        self.lines = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()
        self.sent = 0
        self.ask('initialize', {
            'protocolVersion': '2025-06-18',
            'capabilities': {},
            'clientInfo': {'name': 'smoke', 'version': '1'},
        })
        self.send({'jsonrpc': '2.0', 'method': 'notifications/initialized'})

    def read(self):
        for line in self.process.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def send(self, message):
        self.process.stdin.write((json.dumps(message) + '\n').encode())
        self.process.stdin.flush()

    def ask(self, method, params):
        self.sent += 1
        self.send({'jsonrpc': '2.0', 'id': self.sent, 'method': method, 'params': params})
        deadline = time.monotonic() + 90
        while True:
            try:
                line = self.lines.get(timeout=max(0.1, deadline - time.monotonic()))
            except queue.Empty:
                fail(f'no answer to {method}')
            if line is None:
                fail(f'mcp-stdio stopped while asked for {method}')
            answer = json.loads(line)
            if answer.get('id') == self.sent:
                if 'error' in answer:
                    fail(f'{method}: {answer["error"]}')
                return answer['result']

    def tool(self, name, arguments):
        result = self.ask('tools/call', {'name': name, 'arguments': arguments})
        text = '\n'.join(p.get('text', '') for p in result.get('content', []))
        return not result.get('isError'), text

    def design(self):
        """The open design, once the app is ready to answer."""
        deadline = time.monotonic() + 90
        while True:
            done, text = self.tool('get_design', {})
            if done:
                return json.loads(text)
            if time.monotonic() > deadline:
                fail(f'the app cannot be reached: {text}')
            time.sleep(1)

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=30)
        except subprocess.TimeoutExpired:
            self.process.kill()


def run(*command):
    done = subprocess.run(command, capture_output=True, text=True, timeout=60)
    if done.returncode != 0:
        fail(f'{command[0]} exit code {done.returncode}: {done.stderr.strip()}')


def press_on_windows(app, keys):
    """Brings the app forward, then holds `keys` down one after the other and
    lets them go, as a hand does. Keys sent all at once, or before the window
    is in front, can arrive without Ctrl."""
    user32 = ctypes.windll.user32
    run('powershell', '-NoProfile', '-Command',
        f'(New-Object -ComObject WScript.Shell).AppActivate({app.pid})')

    def in_front():
        pid = ctypes.c_ulong()
        user32.GetWindowThreadProcessId(user32.GetForegroundWindow(), ctypes.byref(pid))
        return pid.value == app.pid

    wait_for('the app window did not come to the front', in_front)
    time.sleep(0.8)
    for key, up in [*((k, 0) for k in keys), *((k, 2) for k in reversed(keys))]:
        user32.keybd_event(key, user32.MapVirtualKeyW(key, 0), up, 0)
        time.sleep(0.1)


def press(app, keys):
    """Brings the app's window forward and presses `keys`: 'save' or 'quit'."""
    if WINDOWS:
        control, s_key, alt, f4 = 0x11, 0x53, 0x12, 0x73
        press_on_windows(app, {'save': (control, s_key), 'quit': (alt, f4)}[keys])
    elif MAC:
        letter = {'save': 's', 'quit': 'q'}[keys]
        run(
            'osascript',
            '-e', 'tell application "System Events"',
            '-e', f'set frontmost of (first process whose unix id is {app.pid}) to true',
            '-e', 'delay 0.8',
            '-e', f'keystroke "{letter}" using command down',
            '-e', 'end tell',
        )
    else:
        chord = {'save': 'ctrl+s', 'quit': 'alt+F4'}[keys]
        run('xdotool', 'search', '--sync', '--onlyvisible', '--all', '--pid', str(app.pid),
            '--name', '.', 'windowactivate', '--sync')
        time.sleep(0.8)
        run('xdotool', 'key', chord)


def picture_of_the_screen(folder):
    path = Path(folder) / 'smoke-failed.png'
    path.parent.mkdir(parents=True, exist_ok=True)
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


def start(app, file):
    return subprocess.Popen([app, str(file)])


def happens(check, seconds):
    deadline = time.monotonic() + seconds
    while not check():
        if time.monotonic() > deadline:
            return False
        time.sleep(0.5)
    return True


def wait_for(what, check, seconds=30):
    if not happens(check, seconds):
        fail(what)


def quit_app(app):
    press(app, 'quit')
    try:
        code = app.wait(timeout=30)
    except subprocess.TimeoutExpired:
        fail('the app did not quit')
    if code != 0:
        fail(f'the app quit with exit code {code}')


def export(app, file, folder):
    """The exported pictures, by name, with their sizes."""
    done = subprocess.run([app, '--export', str(folder), str(file)], timeout=120)
    if done.returncode != 0:
        fail(f'export exit code {done.returncode}')
    pictures = {}
    for path in sorted(folder.glob('*.png')):
        data = path.read_bytes()
        if data[:8] != b'\x89PNG\r\n\x1a\n':
            fail(f'{path.name} is not a PNG')
        pictures[path.name] = (struct.unpack('>II', data[16:24]), data)
    return pictures


def saved_with_the_words(file):
    try:
        return WORDS in file.read_text(encoding='utf-8')
    except (OSError, UnicodeDecodeError):
        return False


def layers(design):
    return sorted(layer['name'] for layer in design['layers'])


def smoke(app, work, processes):
    home = data_folder()
    home.mkdir(parents=True, exist_ok=True)
    (home / 'assistant.json').write_text('{"keep_connections": true}', encoding='utf-8')
    (home / 'guide-seen').write_bytes(b'')
    # Work left by an earlier run would be offered first, over the whole window.
    shutil.rmtree(home / ('Recovery' if WINDOWS or MAC else 'recovery'), ignore_errors=True)

    file = work / 'smoke.kinwell'
    file.write_text(json.dumps(BLANK), encoding='utf-8')
    before = export(app, file, work / 'before')

    print('1. Start on a design')
    window = start(app, file)
    processes.append(window)
    assistant = Assistant(app)
    if assistant.design()['layers']:
        fail('the blank design has layers')

    print('2. Create and edit')
    done, text = assistant.tool('edit_design', {
        'summary': 'Smoke test',
        'commands': [
            {'op': 'add_layer', 'kind': 'rect', 'format': 1, 'name': 'Box',
             'x': 90, 'y': 600, 'width': 900, 'height': 500,
             'style': {'fill': '#10b0b8'}},
            {'op': 'add_layer', 'kind': 'text', 'format': 1, 'name': 'Headline',
             'x': 90, 'y': 200, 'width': 900, 'height': 120, 'text': WORDS},
        ],
    })
    if not done:
        fail(f'edit_design: {text}')
    if layers(assistant.design()) != ['Box', 'Headline']:
        fail('the new layers are not in the design')

    print('3. Save with the keyboard')
    time.sleep(2)
    # A runner's desktop now and then swallows a first key press.
    for attempt in (1, 2, 3):
        press(window, 'save')
        if happens(lambda: saved_with_the_words(file), 15):
            break
        print(f'   not saved after press {attempt}', flush=True)
    else:
        fail('the file was not saved')

    print('4. Quit and open the file again')
    quit_app(window)
    assistant.close()
    window = start(app, file)
    processes.append(window)
    assistant = Assistant(app)
    if layers(assistant.design()) != ['Box', 'Headline']:
        fail('the reopened design lacks the layers')
    quit_app(window)
    assistant.close()

    print('5. Export')
    after = export(app, file, work / 'after')
    sizes = sorted(size for size, _ in after.values())
    if sizes != [(1080, 1350), (1080, 1920)]:
        fail(f'exported sizes {sizes}')
    for name, (_, data) in after.items():
        if name not in before or before[name][1] == data:
            fail(f'{name} does not show the new layers')
    print('The smoke test passed.')


def main():
    if not os.environ.get('CI'):
        fail('only for CI: it writes into the app data of the person running it')
    if len(sys.argv) not in (2, 3):
        fail('usage: smoke.py PATH-TO-THE-APP [FOLDER-FOR-A-FAILURE-PICTURE]')
    app = str(Path(sys.argv[1]).resolve())
    processes = []
    work = Path(tempfile.mkdtemp(prefix='kinwell-smoke-'))
    try:
        smoke(app, work, processes)
    except BaseException:
        if len(sys.argv) == 3:
            picture_of_the_screen(sys.argv[2])
        raise
    finally:
        for process in processes:
            if process.poll() is None:
                process.kill()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == '__main__':
    main()
