#!/usr/bin/env python3
"""The AI connection of an installed Kinwell Design, from end to end, as an
assistant such as Claude Desktop uses it: one helper process that stays running
while the app is closed, opened, closed and opened again.

    python packaging/ai_smoke.py PATH-TO-THE-APP [FOLDER-FOR-A-FAILURE-PICTURE]

Meant for CI, after smoke.py, whose helpers it uses and whose warnings apply.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from smoke import (  # noqa: E402
    BLANK, MAC, WINDOWS, Assistant, data_folder, fail, happens,
    picture_of_the_screen, press, quit_app, start,
)

FEED, STORY = 1, 2


def closed(assistant):
    """With no app open, a call fails and says what to do."""
    done, text = assistant.tool('get_design', {})
    if done or 'not reachable' not in text:
        fail(f'with the app closed, get_design answered: {text[:300]}')


def check(app):
    """What the app's own "Check the connection" button hears."""
    done = subprocess.run(
        [app, 'mcp-stdio', '--check'], capture_output=True, text=True, timeout=90
    )
    return done.stdout.strip()


def edit(assistant, summary, *commands):
    done, text = assistant.tool(
        'edit_design', {'summary': summary, 'commands': list(commands)}
    )
    if not done:
        fail(f'edit_design "{summary}": {text}')
    return assistant.design()


def layer(design, name):
    found = [one for one in design['layers'] if one['name'] == name]
    if len(found) != 1:
        fail(f'{len(found)} layers called {name}')
    return found[0]


def placements(design, name):
    """The layer's placement in each format, by the format's id."""
    return {one['format']: one for one in layer(design, name)['placements']}


def names(design):
    return sorted(one['name'] for one in design['formats'])


def draws(assistant, count):
    """The app draws every format and sends the pictures back."""
    result = assistant.ask(
        'tools/call', {'name': 'render_design', 'arguments': {'max_side': 256}}
    )
    pictures = [part for part in result['content'] if part['type'] == 'image']
    if result.get('isError') or len(pictures) != count:
        fail(f'render_design sent {len(pictures)} pictures, not {count}')


def step(assistant, tool, formats):
    done, text = assistant.tool(tool, {})
    if not done:
        fail(f'{tool}: {text}')
    found = names(assistant.design())
    if found != formats:
        fail(f'after {tool} the formats are {found}')


def save(window, file, words):
    def saved():
        try:
            return words in file.read_text(encoding='utf-8')
        except (OSError, UnicodeDecodeError):
            return False

    time.sleep(2)
    # A runner's desktop now and then swallows a first key press.
    for attempt in (1, 2, 3):
        press(window, 'save')
        if happens(saved, 15):
            return
        print(f'   not saved after press {attempt}', flush=True)
    fail('the file was not saved')


def connection(app, work, processes):
    home = data_folder()
    home.mkdir(parents=True, exist_ok=True)
    (home / 'assistant.json').write_text('{"keep_connections": true}', encoding='utf-8')
    (home / 'guide-seen').write_bytes(b'')
    shutil.rmtree(home / ('Recovery' if WINDOWS or MAC else 'recovery'), ignore_errors=True)
    file = work / 'assistant.kinwell'
    file.write_text(json.dumps(BLANK), encoding='utf-8')

    print('1. The assistant starts before the app', flush=True)
    assistant = Assistant(app)
    closed(assistant)

    print('2. The app opens and the assistant gets through', flush=True)
    window = start(app, file)
    processes.append(window)
    if assistant.design()['layers']:
        fail('the blank design has layers')
    said = check(app)
    if said != 'works':
        fail(f'the connection check says: {said}')

    print('3. Edit every format, then one alone', flush=True)
    design = edit(
        assistant, 'Start',
        {'op': 'add_layer', 'kind': 'rect', 'format': FEED, 'name': 'Box',
         'x': 90, 'y': 600, 'width': 900, 'height': 500,
         'style': {'fill': '#10b0b8'}},
        {'op': 'add_layer', 'kind': 'text', 'format': FEED, 'name': 'Headline',
         'x': 90, 'y': 200, 'width': 900, 'height': 120, 'text': 'Both formats'},
    )
    for name in ('Box', 'Headline'):
        if sorted(placements(design, name)) != [FEED, STORY]:
            fail(f'{name} is not in both formats')
    design = edit(
        assistant, 'Story only',
        {'op': 'set_style', 'layer': layer(design, 'Headline')['id'],
         'scope': 'one', 'format': STORY, 'style': {'fill': '#ff0000'}},
        {'op': 'set_text', 'layer': layer(design, 'Headline')['id'],
         'scope': 'one', 'format': STORY, 'text': 'Story: café'},
    )
    own = placements(design, 'Headline')
    if own[STORY].get('text_override') != 'Story: café' or own[FEED].get('text_override'):
        fail(f'the words of one format: {own}')
    if not own[STORY].get('style_overrides') or own[FEED].get('style_overrides'):
        fail(f'the colour of one format: {own}')

    print('4. Add a format, draw, undo and redo', flush=True)
    design = edit(
        assistant, 'Square',
        {'op': 'add_format', 'name': 'Square', 'width': 1080, 'height': 1080},
    )
    three, two = ['Feed', 'Square', 'Story'], ['Feed', 'Story']
    if names(design) != three or len(placements(design, 'Headline')) != 3:
        fail('the new format lacks the layers')
    draws(assistant, 3)
    step(assistant, 'undo_ai_edit', two)
    step(assistant, 'redo_ai_edit', three)

    print('5. Save, quit, and the assistant is told the app is gone', flush=True)
    save(window, file, 'Square')
    quit_app(window)
    closed(assistant)

    print('6. Open again: the same assistant carries on', flush=True)
    window = start(app, file)
    processes.append(window)
    design = assistant.design()
    if names(design) != three:
        fail(f'reopened with the formats {names(design)}')
    if placements(design, 'Headline')[STORY].get('text_override') != 'Story: café':
        fail('the words of one format were lost')
    done, text = assistant.tool('undo_ai_edit', {})
    if done:
        fail(f'undo reached back into the earlier session: {text}')
    edit(
        assistant, 'Again',
        {'op': 'set_text', 'layer': layer(design, 'Headline')['id'],
         'text': 'Reconnected'},
    )
    save(window, file, 'Reconnected')
    quit_app(window)
    assistant.close()
    print('The AI connection test passed.')


def main():
    if not os.environ.get('CI'):
        fail('only for CI: it writes into the app data of the person running it')
    if len(sys.argv) not in (2, 3):
        fail('usage: ai_smoke.py PATH-TO-THE-APP [FOLDER-FOR-A-FAILURE-PICTURE]')
    app = str(Path(sys.argv[1]).resolve())
    processes = []
    work = Path(tempfile.mkdtemp(prefix='kinwell-ai-smoke-'))
    try:
        connection(app, work, processes)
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
