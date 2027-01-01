"""Upgrade the known native Xboard overlay, leaving custom files untouched."""
from hashlib import sha256
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


base = Path('.v2bx-native')
overlay = base / 'overlay'
manifest = 'public/assets/admin/manifest.json'
meta = 'app/Protocols/ClashMeta.php'
previous = {
    'app/Models/Server.php': 'a76b7382f3db6414b4d242a4e2b5a10d4abe4875159aaa52ccbd8d20b8562cd6',
    'app/Http/Requests/Admin/ServerSave.php': 'dff8bc40c9628ed45108124c0a510b3390b76dce67307689b21c8824231a5ede',
    'app/Services/ServerService.php': '0fd47d13c9ee7b8a27036181042b7b1563139b22381ee233f88bbbb76f770c19',
    'app/Protocols/General.php': '6d80c6350b14292c5d46920a14a495f0131a7715b3b23cdea9c4d51902f3af49',
    manifest: 'feeb9e6ceaa53de0904b6de2d9f136ce6d5506cfda330f6da488b0ffb3aba56a',
    meta: '2af619773f8e31f830ed36440e319280d19cc60249587bec3d8779ca70e25cad',
}
old_js = 'public/assets/admin/assets/index-tsubasa-4df16f81321e.js'


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def prepare(stage):
    patch = Path(__file__).with_name('patch.py')
    files = subprocess.check_output([sys.executable, patch, base / 'original', stage], text=True).splitlines()
    js, = [f for f in files if f.endswith('.js')]
    if (overlay / meta).is_file() and digest(overlay / meta) == previous[meta]:
        text = (overlay / meta).read_text()
        key = "                    'port' => (int) $item['port'],\n"
        if text.count(key) != 1:
            raise SystemExit('无法识别 ClashMeta 格式')
        (stage / meta).write_text(text.replace(key, key + """                    ...(!empty($item['ports']) ? [
                        'ports' => $item['ports'],
                        'hop-interval' => (int) ($item['protocol_settings']['hop_interval'] ?? 30),
                    ] : []),
"""))
        files.append(meta)
    changed = {}
    for name in files:
        target = overlay / name
        if target.is_file() and digest(target) == digest(stage / name):
            continue
        if name != js and (name not in previous or digest(target) != previous[name]):
            raise SystemExit(f'保留定制文件，停止更新 {name}')
        if name == js and target.exists():
            raise SystemExit('管理前端文件已存在且内容不一致')
        changed[target] = (stage / name).read_bytes()
    if overlay / manifest in changed:
        for path in [base / 'files', base / 'override.yaml', Path('compose.override.yaml')]:
            value = path.read_text()
            if old_js not in value:
                raise SystemExit(f'管理前端路径不匹配 {path}')
            changed[path] = value.replace(old_js, js).encode()
    return changed, js


def upgrade(container, stage):
    changes, js = prepare(stage)
    if not changes:
        print('Tsubasa 已是当前版本')
        return
    run = ['docker', 'exec', container]
    for path, data in changes.items():
        if path.parent == base or path.parent == Path('.'):
            continue
        name = str(path.relative_to(overlay))
        if name.endswith('.php'):
            subprocess.run(['docker', 'exec', '-i', container, 'php', '-l'], input=data, check=True)
        if name == js:
            subprocess.run(['node', '--input-type=module', '--check'], input=data, check=True)
        elif subprocess.check_output([*run, 'sha256sum', name], text=True).split()[0] != digest(path):
            raise SystemExit(f'容器文件与覆盖文件不一致 {name}')
    backup = Path(tempfile.mkdtemp(prefix='.v2bx-backup-', dir='.'))
    for path in changes:
        if path.exists():
            (backup / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, backup / path)
    print('备份目录', backup, flush=True)
    reload_cmd = [*run, 'php', 'artisan', 'octane:reload']

    def copy_live(path):
        if overlay not in path.parents:
            return
        name = str(path.relative_to(overlay))
        actual = subprocess.run([*run, 'sha256sum', name], capture_output=True, text=True)
        if actual.returncode or actual.stdout.split()[0] != digest(path):
            subprocess.run(['docker', 'cp', path, f'{container}:/www/{name}'], check=True)

    try:
        for path, data in changes.items():
            path.write_bytes(data)
            copy_live(path)
        subprocess.run(['docker', 'compose', 'config', '--quiet'], check=True)
        subprocess.run(reload_cmd, check=True)
    except BaseException:
        for path in reversed(list(changes)):
            if (backup / path).is_file():
                path.write_bytes((backup / path).read_bytes())
                copy_live(path)
        subprocess.run(reload_cmd, check=True)
        raise
    print('已启用 Tsubasa 端口范围和跳跃间隔设置')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as tmp:
        upgrade(sys.argv[1], Path(tmp))
