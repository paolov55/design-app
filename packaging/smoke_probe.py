"""Temporary: which way of pressing Ctrl+S does the installed app take?"""

import ctypes
import json
import shutil
import sys
import tempfile
import time
from pathlib import Path

import smoke

VK_CONTROL, VK_S = 0x11, 0x53


def activate(app):
    smoke.run(
        'powershell', '-NoProfile', '-Command',
        f'(New-Object -ComObject WScript.Shell).AppActivate({app.pid})',
    )
    time.sleep(1)


def keys(pause):
    user32 = ctypes.windll.user32
    for key, up in ((VK_CONTROL, 0), (VK_S, 0), (VK_S, 2), (VK_CONTROL, 2)):
        user32.keybd_event(key, user32.MapVirtualKeyW(key, 0), up, 0)
        time.sleep(pause)


WAYS = {
    'SendKeys': lambda app: smoke.press(app, 'save'),
    'SendKeys again': lambda app: smoke.press(app, 'save'),
    'keybd_event with no pauses': lambda app: (activate(app), keys(0)),
    'keybd_event with 100 ms pauses': lambda app: (activate(app), keys(0.1)),
}


def main():
    app, shots = sys.argv[1], Path(sys.argv[2])
    shots.mkdir(exist_ok=True)
    home = smoke.data_folder()
    home.mkdir(parents=True, exist_ok=True)
    (home / 'assistant.json').write_text('{"keep_connections": true}', encoding='utf-8')
    (home / 'guide-seen').write_bytes(b'')
    for attempt in range(2):
        for number, order in enumerate((list(WAYS), list(WAYS)[::-1])):
            shutil.rmtree(home / 'Recovery', ignore_errors=True)
            work = Path(tempfile.mkdtemp())
            file = work / 'smoke.kinwell'
            file.write_text(json.dumps(smoke.BLANK), encoding='utf-8')
            window = smoke.start(app, file)
            assistant = smoke.Assistant(app)
            assistant.design()
            assistant.tool('edit_design', {'summary': 'Probe', 'commands': [
                {'op': 'add_layer', 'kind': 'text', 'format': 1, 'x': 90, 'y': 200,
                 'width': 900, 'height': 120, 'text': smoke.WORDS},
            ]})
            time.sleep(3)
            for way in order:
                WAYS[way](window)
                time.sleep(6)
                saved = smoke.saved_with_the_words(file)
                print(f'run {attempt}.{number}: {way}: {"saved" if saved else "NOT saved"}',
                      flush=True)
                smoke.picture_of_the_screen(shots)
                (shots / 'smoke-failed.png').replace(
                    shots / f'{attempt}-{number}-{order.index(way)}.png')
                if saved:
                    break
            window.kill()
            window.wait()
            assistant.close()


main()
