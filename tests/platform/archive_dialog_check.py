"""Checks on the real GTK operation dialog, called from archive_window_smoke.

The invoking fixture supplies its own private HOME, one synthetic regular file,
a packaged worker and AT-SPI session. Never enter, inspect or record a password.
"""

def check(*, root, binary, sandbox, call, wait, modal, closed, nodes, child_of,
          action_on, keys, atspi, owner, local, read_text, choose_dropdown):
    source = root / 'dialog-input.txt'
    source.write_text('Synthetic regular input for the GUI test.', encoding='utf-8')
    manual = 'dialog-manual-name.zip'
    title = local('Archive name and parameters', 'Имя архива и параметры')
    password = local('Set password', 'Установить пароль')
    def in_window(frame, name, interface=None, role=None):
        entries = nodes()
        by = {entry[0][1]: entry for entry in entries}
        return next((entry for entry in entries if entry[6] == name
                     and child_of(entry, frame[0][1], by)
                     and (role is None or entry[7] == role)
                     and (interface is None or interface in entry[5])), None)

    assert not (root / manual).exists()
    command = call([*sandbox, binary, '--create-zip', '--', source])
    assert command.returncode == 0, command.stderr
    form = wait(lambda: modal(title))
    name = local('New archive name', 'Имя нового архива')
    edit = wait(lambda: in_window(form, name, 'org.a11y.atspi.EditableText'))
    assert read_text(edit) == source.name + '.zip'
    changed = atspi(owner, edit[0][1], 'org.a11y.atspi.EditableText.SetTextContents', manual)
    assert changed.returncode == 0 and 'true' in changed.stdout
    action_on(wait(lambda: in_window(form, local('Set password…', 'Установить пароль…'), role=43)))
    child = wait(lambda: modal(password))
    assert child[0][1] != form[0][1], 'password must be a separate native window'
    for label in [local('Password', 'Пароль'), local('Confirm password', 'Повторите пароль')]:
        assert wait(lambda: in_window(child, label))
    keys('-k', 'Escape')
    wait(lambda: closed(password))
    assert modal(title), 'cancel in the child must leave the parent open'
    choose_dropdown('zip', '7z', 1, field=local('Format', 'Формат'))
    assert read_text(edit) == manual, 'changing format lost the manually entered filename'
    keys('-k', 'Escape')
    wait(lambda: closed(title))
    assert not (root / manual).exists(), 'cancelled dialog published an archive'
    assert source.read_text(encoding='utf-8') == 'Synthetic regular input for the GUI test.'
    print('PASS native archive dialogs: manual name, separate password, child/parent Escape, no publication', flush=True)
