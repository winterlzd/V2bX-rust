"""Generate an overlay from the installed Xboard files. Never modify the input."""
import hashlib
import json
from pathlib import Path
import sys

source, output = map(Path, sys.argv[1:])
files = {}


def edit(name, before, after):
    data = files.get(name) or (source / name).read_text()
    if data.count(before) != 1:
        raise SystemExit(f'Xboard 版本或定制不匹配，停止生成 {name} ({before[:48]})')
    files[name] = data.replace(before, after)


model = 'app/Models/Server.php'
edit(model, "    public const TYPE_MIERU = 'mieru';", "    public const TYPE_MIERU = 'mieru';\n    public const TYPE_TSUBASA = 'tsubasa';")
edit(model, '        self::TYPE_MIERU,', '        self::TYPE_MIERU,\n        self::TYPE_TSUBASA,')
edit(model, '        self::TYPE_MIERU => [', '''        self::TYPE_TSUBASA => [
            'tun_address' => ['type' => 'string', 'default' => '10.90.0.1/24'],
            'hop_interval' => ['type' => 'integer', 'default' => 30],
        ],
        self::TYPE_MIERU => [''')

save = 'app/Http/Requests/Admin/ServerSave.php'
edit(save, '        $rules = $this->getBaseRules();', r'''        $rules = $this->getBaseRules();
        if ($type === 'tsubasa') {
            $rules['server_port'] = 'required|integer|between:1,65535';
            $rules['protocol_settings.hop_interval'] = 'sometimes|integer|between:5,86400';
            $rules['port'] = ['required', function ($field, $value, $fail) {
                if ((!is_string($value) && !is_int($value)) ||
                    !preg_match('/^([1-9][0-9]{0,4})(?:-([1-9][0-9]{0,4}))?$/D', (string)$value, $match)
                    || (int)$match[1] > 65535 || (isset($match[2]) &&
                        ((int)$match[1] < 1024 || (int)$match[2] > 65535 || (int)$match[1] >= (int)$match[2]))) {
                    $fail('请填写 UDP 端口，或本机授权的递增范围，例如 16000-16999');
                }
            }];
            $rules['host'] = ['required', 'string', 'max:253', 'regex:/^[a-zA-Z0-9.\[\]:-]+$/D'];
            $rules['group_ids.*'] = 'integer|min:1';
            $rules['group_ids'] = ['nullable', 'array', function ($field, $value, $fail) {
                $node = new Server(['type' => 'tsubasa', 'group_ids' => $value]);
                if (\App\Services\ServerService::getAvailableUsers($node)->count() > 64) {
                    $fail('Tsubasa 每个节点最多 64 名有效用户，请拆分权限组');
                }
            }];
            $rules['protocol_settings.tun_address'] = ['sometimes', 'string', function ($field, $value, $fail) {
                $ip = explode('/', $value)[0];
                if (!filter_var($ip, FILTER_VALIDATE_IP, FILTER_FLAG_IPV4) || !str_ends_with($value, '.1/24')
                    || !preg_match('~^(10\.|172\.(1[6-9]|2[0-9]|3[01])\.|192\.168\.)\d+(\.\d+)*\.1/24$~D', $value)) {
                    $fail('请填写私网网关，例如 10.90.0.1/24');
                }
            }];
        }''')

service = 'app/Services/ServerService.php'
edit(service, "            'mieru' => [", """            'tsubasa' => [
                ...$baseConfig,
                'enabled' => TsubasaService::enabled($node),
                'tun_address' => $protocolSettings['tun_address'],
                'ports' => str_contains($node->port, '-') ? $node->port : null,
                'hop_interval' => $protocolSettings['hop_interval'],
            ],
            'mieru' => [""")
edit(service, "        return HookManager::filter('server.users.get', $users, $node);", """        $users = HookManager::filter('server.users.get', $users, $node);
        return $node->type === 'tsubasa' && $node->exists ? TsubasaService::peers($node, $users) : $users;""")
edit(service, '            $server->password = $server->generateServerPassword($user);', '''            if ($server->type === 'tsubasa') {
                $peer = self::getAvailableUsers($server)->firstWhere('id', $user->id);
                if (!$peer) return null;
                if (isset($server->ports)) {
                    $server->port = (int)$server->server_port;
                }
                $server->tun_ip = $peer->ip . '/24';
            }
            $server->password = $server->generateServerPassword($user);''')
edit(service, '            return $server;\n        })->toArray();', '            return $server;\n        })->filter()->values()->toArray();')

middleware = 'app/Http/Middleware/Server.php'
edit(middleware, '        $request->validate([', '''        if ($request->input('node_type') === 'tsubasa' && $request->bearerToken()) {
            $request->merge(['token' => $request->bearerToken()]);
        }
        $request->validate([''')
edit(middleware, '        if (!$serverInfo) {', '''        if (!$serverInfo && $normalizedNodeType === 'tsubasa' && $request->is('*/UniProxy/config')) {
            return response()->json(['protocol' => 'tsubasa', 'enabled' => false]);
        }
        if (!$serverInfo) {''')
controller = 'app/Http/Controllers/V1/Server/UniProxyController.php'
edit(controller, '        ServerService::processTraffic($node, $res);', r'''        if ($node->type === 'tsubasa') {
            \App\Services\TsubasaService::push($node, $res, (string)$request->header('X-Tsubasa-Batch'));
        } else {
            ServerService::processTraffic($node, $res);
        }''')

general = 'app/Protocols/General.php'
edit(general, '        Server::TYPE_HTTP,', '        Server::TYPE_HTTP,\n        Server::TYPE_TSUBASA,')
edit(general, "                default => '',", r'''                Server::TYPE_TSUBASA => 'tsubasa://' . rawurlencode($item['password']) . '@'
                    . Helper::wrapIPv6($item['host']) . ':' . $item['port'] . '?ip=' . rawurlencode($item['tun_ip'])
                    . (isset($item['ports']) ? '&ports=' . rawurlencode($item['ports'])
                        . '&hop-interval=' . (int)$item['protocol_settings']['hop_interval'] : '')
                    . '&obfs=tls#' . rawurlencode($item['name']) . "\r\n",
                default => '',''')

files['app/Services/TsubasaService.php'] = Path(__file__).with_name('TsubasaService.php').read_text()
manifest = 'public/assets/admin/manifest.json'
entry = json.loads((source / manifest).read_text())['index.html']['file']
if entry != 'assets/index-CEIYH7i8.js':
    raise SystemExit(f'需要先适配 Xboard 管理前端 {entry}')
js = 'public/assets/admin/' + entry
for old, new in [
    ('e.AnyTLS="anytls"', 'e.Tsubasa="tsubasa"'),
    ('{type:"anytls",label:"AnyTLS"}', '{type:"tsubasa",label:"Tsubasa"}'),
    ('anytls:"#7E57C2"', 'tsubasa:"#087E83"'),
    ('{value:iqt.Mieru,label:rqt.find(e=>e.type===iqt.Mieru)?.label,color:sqt[iqt.Mieru]}',
     '{value:iqt.Tsubasa,label:"Tsubasa",color:sqt.tsubasa}'),
    ('anytls:{schema:K4t(e,t),component:Z4t}', '''tsubasa:{schema:py({tun_address:cy().default("10.90.0.1/24"),hop_interval:dy().min(5).max(86400).default(30)}),component:({form:e})=>Q.jsxs("div",{className:"space-y-2",children:[Q.jsx($y,{control:e.control,name:"tun_address",render:({field:e})=>Q.jsxs(Gy,{children:[Q.jsx(Zy,{children:"Tsubasa · TUN 网关"}),Q.jsx(Yy,{children:Q.jsx(u8e,{...e,placeholder:"10.90.0.1/24"})})]})}),Q.jsx($y,{control:e.control,name:"hop_interval",render:({field:e})=>Q.jsxs(Gy,{children:[Q.jsx(Zy,{children:"跳跃间隔（秒）"}),Q.jsx(Yy,{children:Q.jsx(u8e,{...e,type:"number",min:5,max:86400,onChange:t=>e.onChange(Number(t.target.value))})})]})}),Q.jsx("p",{className:"text-xs text-muted-foreground",children:"填写与后端一致的独立私网网关，每节点最多 64 人。连接端口可填授权范围（如 16000-16999），服务端口仍填单个 UDP 端口。"})]})}'''),
]:
    edit(js, old, old + ',' + new)
name = 'assets/index-tsubasa-' + hashlib.sha256(files[js].encode()).hexdigest()[:12] + '.js'
files['public/assets/admin/' + name] = files.pop(js)
edit(manifest, entry, name)
for name, data in files.items():
    dest = output / name
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(data)
    print(name)
