"""In-memory UniProxy stand-in for runners without an Xboard container."""
import json
import sys
import uuid

users = [dict(id=i, ip=f'10.9.0.{i+1}', uuid=str(uuid.uuid4())) for i in (1, 2)]
rows = [dict(id=i, u=0, d=0) for i in (1, 2)]
seen = set()
online = {}
quota = 100000000
remote = []


def run(action, **args):
    global quota, remote
    if action == 'limits':
        users[0].update(speed_limit=args['speed'], device_limit=args['devices'])
    elif action == 'remote':
        remote = args['ips']
    elif action == 'devices':
        return len(set(online.get('1', []) + remote))
    elif action == 'alive':
        online.update(args['data'])
        return dict(data=True)
    elif action == 'config':
        return dict(protocol='tsubasa', server_port=15300, ports='16000-16999', hop_interval=30, tun_address='10.9.0.1/24',
                    base_config=dict(pull_interval=10, push_interval=10))
    elif action == 'user':
        users[0]['other_ips'] = remote
        return dict(users=[u for u in users if not u.get('disabled') and
                           (u['id'] != 1 or rows[0]['u'] + rows[0]['d'] < quota)])
    elif action == 'push':
        if args['batch'] not in seen:
            seen.add(args['batch'])
            for uid, (up, down) in args['data'].items():
                rows[int(uid)-1]['u'] += up*2
                rows[int(uid)-1]['d'] += down*2
        return dict(data=True)
    elif action == 'stats':
        return [rows, [sum(r[k] for r in rows)//2 for k in ('u','d')], len(seen), len(seen)]
    elif action == 'quota':
        quota = args['bytes']
    elif action == 'link':
        for user in run('user')['users']:
            if user['id'] == args['id']:
                return f"tsubasa://{user['uuid']}@192.0.2.1:15300?ip={user['ip']}/24&ports=16000-16999&hop-interval=30"
        return ''
    elif action in ('ban','expire'):
        users[args['id']-1]['disabled'] = True
    else:
        raise ValueError(action)
    return 1


for line in sys.stdin:
    print(json.dumps(run(**json.loads(line))), flush=True)
