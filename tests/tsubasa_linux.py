"""Run as root under unshare --net with the PHP fixture inside a Docker Xboard."""
import contextlib
import json
import os
import secrets
import subprocess as sp
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

assert os.readlink('/proc/self/ns/net') != os.readlink('/proc/1/ns/net')
binary, container, fixture = sys.argv[1:]
key = secrets.token_hex(24)
lock = threading.Lock()


def query(action, **params):
    with lock:
        bridge.stdin.write(json.dumps(dict(action=action, **params)) + '\n')
        bridge.stdin.flush()
        reply = bridge.stdout.readline()
        if not reply.startswith(('[', '{', '"', '0', '1')):
            raise RuntimeError('Xboard fixture failed')
        return json.loads(reply)


class Panel(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        url = urlsplit(self.path)
        assert self.headers['Authorization'] == 'Bearer ' + key
        assert parse_qs(url.query) == {'node_id': ['1'], 'node_type': ['tsubasa']}
        action = url.path.split('/')[-1]
        args = {}
        if action == 'push':
            args['data'] = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            args['batch'] = self.headers['X-Tsubasa-Batch']
            query(action, **args)  # duplicate delivery must be harmless
        result = query(action, **args)
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps(result).encode())

    do_POST = do_GET


def run(*args):
    sp.run(args, check=True)


def wait_for(check):
    for _ in range(150):
        if check():
            return
        time.sleep(.1)
    raise TimeoutError('transition did not complete')


with contextlib.ExitStack() as stack:
    def proc(*args, **kwargs):
        p = sp.Popen(args, **kwargs)

        def stop():
            p.terminate()
            p.wait(timeout=15)
        stack.callback(stop)
        return p

    bridge = proc('docker', 'exec', '-i', container, 'php', fixture,
                  stdin=sp.PIPE, stdout=sp.PIPE, text=True)
    stack.callback(bridge.stdin.close)
    tmp = Path(stack.enter_context(tempfile.TemporaryDirectory()))
    run('ip', 'link', 'set', 'lo', 'up')
    client = proc('unshare', '--net', 'sleep', '120')
    wait_for(lambda: os.readlink(f'/proc/{client.pid}/ns/net') != os.readlink('/proc/self/ns/net'))
    ns = ['nsenter', '-t', str(client.pid), '-n']
    run('ip', 'link', 'add', 'sv', 'type', 'veth', 'peer', 'name', 'cl', 'netns', str(client.pid))
    for prefix, name, ip, gateway in [([], 'sv', '192.0.2.1', '192.0.2.2'), (ns, 'cl', '192.0.2.2', '192.0.2.1')]:
        run(*prefix, 'ip', 'link', 'set', 'lo', 'up')
        run(*prefix, 'ip', 'addr', 'add', ip + '/24', 'dev', name)
        run(*prefix, 'ip', 'link', 'set', name, 'up')
        run(*prefix, 'ip', 'route', 'add', 'default', 'via', gateway)
    users = query('user')['users']
    assert len(users) == 2 and query('link', id=3) == ''
    link = urlsplit(query('link', id=1).strip())
    assert link.scheme == 'tsubasa' and link.username == users[0]['uuid']
    addr = parse_qs(link.query)['ip'][0]
    assert addr == users[0]['ip'] + '/24'
    print('PASS group isolation, subscription, unique users')
    server = stack.enter_context(HTTPServer(('127.0.0.1', 0), Panel))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    node = tmp / '1.json'
    node.write_text(json.dumps(dict(ApiHost=f'http://127.0.0.1:{server.server_port}', NodeID=1,
                                    NodeType='tsubasa', ApiKey=key, ListenIP='192.0.2.1', TunAddress='10.9.0.1/24')))
    proc(binary, '-d', tmp, 'server', '--bin-dir', '/usr/local/lib/v2bx')
    state = tmp / '.state/1.json/status'
    wait_for(lambda: state.exists() and '运行中' in state.read_text())
    status = state.read_text()
    proc(*ns, '/usr/local/lib/v2bx/tsubasa-tun', '-mode', 'client', '-server', f'{link.hostname}:{link.port}',
         '-tun-addr', addr, '-fec', env=dict(os.environ, TSUBASA_PASSWORD=link.username), stderr=sp.DEVNULL)
    time.sleep(1)
    run(*ns, 'ping', '-c', '3', '-W', '2', '10.9.0.1')
    node.touch()
    wait_for(lambda: query('stats')[1][0] > 0)
    rows, totals, servers, accounts = query('stats')
    assert servers == accounts == 1 and min(totals) > 0
    assert [rows[0]['u'], rows[0]['d']] == [2*x for x in totals]
    assert all(row['u'] == row['d'] == 0 for row in rows[1:])
    print('PASS traffic and duplicate batch, node bytes', totals, 'user bytes', rows[0])
    query('quota', id=1, bytes=rows[0]['u'] + rows[0]['d'])
    assert [u['id'] for u in query('user')['users']] == [2] and query('link', id=1) == ''
    query('quota', id=1, bytes=100000000)
    assert query('link', id=1) != ''
    print('PASS quota exhaustion and restoration')
    query('ban', id=1)
    node.touch()
    wait_for(lambda: 'u1]' not in (state.parent / 'peers.toml').read_text())
    assert sp.run(ns + ['ping', '-c', '2', '-W', '1', '10.9.0.1'], stdout=sp.DEVNULL).returncode == 1
    assert state.read_text() == status and query('link', id=1) == ''
    query('expire', id=2)
    node.touch()
    wait_for(lambda: '等待可用用户' in state.read_text())
    print('PASS ban revokes active session without restarting server, last account expiry stops listener')
