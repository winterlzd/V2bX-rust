"""Exercise real core listeners against a loopback UniProxy fixture."""
import json
import socket
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit


def listener():
    sock = socket.socket()
    sock.bind(('127.0.0.1', 0))
    sock.listen()
    return sock


class Panel(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        url = urlsplit(self.path)
        query = parse_qs(url.query)
        assert query['token'] == ['test-only']
        node = int(query['node_id'][0])
        payload = {
            'config': {'server_port': str(ports[node]), 'protocol': 'vless', 'network': 'tcp',
                       'tls': 0, 'base_config': {'pull_interval': 10, 'push_interval': 10}},
            'user': {'users': [{'id': 1, 'uuid': str(client_id)}]},
            'alivelist': {'alive': {}},
        }[url.path.split('/')[-1]]
        body = json.dumps(payload).encode()
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        self.rfile.read(int(self.headers['Content-Length']))
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'{"data":true}')


def wait(node, text):
    file = root / '.state' / f'{node}.json' / 'status'
    end = time.monotonic() + 20
    while time.monotonic() < end:
        if file.exists() and text in (status := file.read_text()):
            return status.split('PID ')[-1].split(' ')[0]
        time.sleep(.1)
    raise TimeoutError(text)


def send_vless(port):
    def read(sock, length):
        data = b''
        while len(data) < length:
            chunk = sock.recv(length - len(data))
            assert chunk, 'unexpected EOF'
            data += chunk
        return data

    with listener() as echo, socket.create_connection(('127.0.0.1', port), 4) as sock:
        echo.settimeout(4)
        # VLESS version, user, no addons, TCP, destination port, IPv4, loopback.
        header = b'\0' + client_id.bytes + b'\0\1' + echo.getsockname()[1].to_bytes(2, 'big')
        sock.sendall(header + b'\1\x7f\0\0\1' + b'ping')
        conn, _ = echo.accept()
        with conn:
            conn.settimeout(4)
            assert read(conn, 4) == b'ping'
            conn.sendall(b'pong')
            assert read(sock, 6) == b'\0\0pong'


client_id = uuid.uuid4()
binary = Path(sys.argv[1]).resolve() / 'v2bx'
with tempfile.TemporaryDirectory() as directory, ThreadingHTTPServer(('127.0.0.1', 0), Panel) as api:
    root = Path(directory)
    threading.Thread(target=api.serve_forever, daemon=True).start()
    with listener() as a, listener() as b, listener() as c:
        ports = [s.getsockname()[1] for s in (a, b, c)]
    for i in (1, 2):
        data = dict(Core='sing', ApiHost=f'http://127.0.0.1:{api.server_port}', ApiKey='test-only',
                    NodeID=i, NodeType='vless', ListenIP='127.0.0.1', EnableSniff=False)
        (root / f'{i}.json').write_text(json.dumps(data))
    daemon = subprocess.Popen([binary, '-d', root, 'server'], cwd=root)
    try:
        pid = wait(1, 'PID')
        sibling = wait(2, 'PID')
        send_vless(ports[1])
        with listener() as busy:
            ports[1] = busy.getsockname()[1]
            assert wait(1, '已占用') == pid
            assert wait(2, 'PID') == sibling
        assert wait(1, f'127.0.0.1:{ports[1]} PID') != pid
        send_vless(ports[1])
        # Broken local edit keeps the last known good listener.
        (root / '1.json').write_text('{')
        wait(1, ' · ')
        send_vless(ports[1])
        (root / '1.json').unlink()
        assert wait(2, 'PID') == sibling
        send_vless(ports[2])
        print('PASS VLESS TCP forwarding, occupied port retry, bad edit and sibling isolation')
    finally:
        daemon.terminate()
        daemon.wait(timeout=15)
        api.shutdown()
    assert daemon.returncode == 0
    assert not list(root.glob('.state/*/status'))
