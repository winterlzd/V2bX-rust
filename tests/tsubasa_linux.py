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
binary, *panel_args = sys.argv[1:]
client_bin = os.getenv('TSUBASA_TEST_CLIENT', '/usr/local/lib/v2bx/tsubasa-tun')
key = secrets.token_hex(24)
lock = threading.Lock()


def query(action, **params):
    with lock:
        bridge.stdin.write(json.dumps(dict(action=action, **params)) + '\n')
        bridge.stdin.flush()
        reply = bridge.stdout.readline()
        if not reply.startswith(('[', '{', '"')) and not reply.strip().isdigit():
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
        if action in ('push', 'alive'):
            args['data'] = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        if action == 'push':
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

    if panel_args:
        container, fixture, *override = panel_args
        command = ['docker', 'exec', '-i', container, 'php', fixture, *override]
    else:
        command = [sys.executable, Path(__file__).with_name('tsubasa_panel.py')]
    bridge = proc(*command, stdin=sp.PIPE, stdout=sp.PIPE, text=True)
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
    query('limits', speed=1, devices=1)
    users = query('user')['users']
    assert len(users) == 2 and query('link', id=3) == ''
    link = urlsplit(query('link', id=1).strip())
    assert link.scheme == 'tsubasa' and link.username == users[0]['uuid']
    config = query('config')
    assert link.port == int(config['server_port']) == 15300
    assert parse_qs(link.query)['ports'][0] == config['ports'] == '16000-16999'
    assert int(parse_qs(link.query)['hop-interval'][0]) == config['hop_interval'] == 30
    addr = parse_qs(link.query)['ip'][0]
    assert addr == users[0]['ip'] + '/24'
    print('PASS group isolation, subscription, unique users')
    server = stack.enter_context(HTTPServer(('127.0.0.1', 0), Panel))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    node = tmp / '1.json'
    node.write_text(json.dumps(dict(ApiHost=f'http://127.0.0.1:{server.server_port}', NodeID=1,
                                    NodeType='tsubasa', ApiKey=key, HopInterface='sv',
                                    AllowedHopPorts='16000-16999', ListenIP='192.0.2.1', TunAddress='10.9.0.1/24')))
    proc(binary, '-d', tmp, 'server', '--bin-dir', str(Path(binary).resolve().parent))
    state = tmp / '.state/1.json/status'
    wait_for(lambda: state.exists() and '运行中' in state.read_text())
    status = state.read_text()
    proc(*ns, client_bin, '-mode', 'client', '-server', f'{link.hostname}:16017',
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
    wait_for(lambda: query('devices') == 1)
    def throughput(upload):
        # Transmit 4 Mbps for 3 seconds. Measure delivered payload independently.
        send = '''import socket,time,sys
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
start=time.monotonic()
for i in range(1500):
    s.sendto(b'x'*1000,(sys.argv[1],19100))
    time.sleep(max(0,start+(i+1)*.002-time.monotonic()))'''
        recv = '''import socket,time
s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
s.bind(('',19100))
s.settimeout(.3)
total=0
end=time.monotonic()+3.6
while time.monotonic()<end:
    try: total+=len(s.recv(2048))
    except socket.timeout: pass
print(total)'''
        receiver = proc(*([] if upload else ns), 'python3', '-c', recv, stdout=sp.PIPE)
        time.sleep(.2)
        run(*(ns if upload else []), 'python3', '-c', send, '10.9.0.1' if upload else users[0]['ip'])
        return int(receiver.communicate(timeout=5)[0])*8/3e6
    for upload in [True, False]:
        rate = throughput(upload)
        print('1 Mbps limit, payload Mbps', 'up' if upload else 'down', round(rate,3), flush=True)
        assert .3 < rate < 1.08
    # A second client with the same credential but a different source IP.
    client2 = proc('unshare', '--net', 'sleep', '100')
    wait_for(lambda: os.readlink(f'/proc/{client2.pid}/ns/net') != os.readlink('/proc/self/ns/net'))
    ns2 = ['nsenter', '-t', str(client2.pid), '-n']
    run('ip','link','add','sv2','type','veth','peer','name','cl2','netns',str(client2.pid))
    for prefix, name, ip in [([], 'sv2','198.51.100.1'),(ns2,'cl2','198.51.100.2')]:
        run(*prefix,'ip','link','set','lo','up')
        run(*prefix,'ip','addr','add',ip+'/24','dev',name)
        run(*prefix,'ip','link','set',name,'up')
    run(*ns2,'ip','route','add','default','via','198.51.100.1')
    def second():
        return proc(*ns2, client_bin,'-mode','client','-server',f'{link.hostname}:{link.port}',
                    '-tun-addr',addr,'-fec',env=dict(os.environ,TSUBASA_PASSWORD=link.username),stderr=sp.DEVNULL)
    def ping(prefix):
        return sp.run(prefix+['ping','-c','1','-W','1','10.9.0.1'],stdout=sp.DEVNULL).returncode == 0
    denied = second()
    time.sleep(1)
    assert not ping(ns2) and ping(ns)
    denied.terminate()
    denied.wait(timeout=8)
    query('limits',speed=0,devices=2)
    node.touch()
    wait_for(lambda: 'device_limit = 2' in (state.parent/'peers.toml').read_text())
    time.sleep(.5)
    assert throughput(True) > 1.5
    second()
    wait_for(lambda: ping(ns2))
    assert ping(ns) and ping(ns2)
    node.touch()
    wait_for(lambda: query('devices') == 2)
    query('remote', ips=['192.0.2.2'])
    query('limits',speed=1,devices=1)
    node.touch()
    wait_for(lambda: 'other_ips' in (state.parent/'peers.toml').read_text())
    time.sleep(.5)
    assert not ping(ns2) and ping(ns) and state.read_text() == status
    query('remote', ips=[])
    print('PASS second IP rejected, hot limit increase, remote deduplication and reduction')
    query('ban', id=1)
    node.touch()
    wait_for(lambda: 'u1]' not in (state.parent / 'peers.toml').read_text())
    assert sp.run(ns + ['ping', '-c', '2', '-W', '1', '10.9.0.1'], stdout=sp.DEVNULL).returncode == 1
    assert state.read_text() == status and query('link', id=1) == ''
    query('expire', id=2)
    node.touch()
    wait_for(lambda: '等待可用用户' in state.read_text())
    assert query('devices') == 0
    assert b'v2bx_hop_1' not in sp.check_output(['nft', 'list', 'tables'])
    print('PASS ban revokes active session without restarting server, last account expiry stops listener')
