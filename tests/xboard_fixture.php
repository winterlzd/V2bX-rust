<?php
// CLI-only test bridge. Copy only table definitions into an in-memory database.
use App\Models\Server;
use App\Models\User;
use App\Services\ServerService;
use App\Http\Controllers\V1\Server\UniProxyController;
use App\Http\Requests\Admin\ServerSave;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Redis;
use Illuminate\Support\Facades\Validator;
use Illuminate\Http\Request;

if (PHP_SAPI !== 'cli') exit(1);
require 'vendor/autoload.php';
if (isset($argv[1])) require $argv[1];
$app = require 'bootstrap/app.php';
$app->make(Illuminate\Contracts\Console\Kernel::class)->bootstrap();
$tables = DB::select("select sql from sqlite_master where type='table' and name not like 'sqlite_%' ");
config(['database.default'=>'sqlite', 'database.connections.sqlite.database'=>':memory:', 'cache.default'=>'array', 'queue.default'=>'sync']);
DB::purge('sqlite');
if (DB::connection()->getDatabaseName() !== ':memory:') exit(1);
foreach ($tables as $table) DB::statement($table->sql);
Redis::swap(new class {
    private $hash = [];
    public function sadd(...$args) {}
    public function hgetall($k) { return $this->hash[$k] ?? []; }
    public function hkeys($k) { return array_keys($this->hgetall($k)); }
    public function hdel($k, $field) { unset($this->hash[$k][$field]); }
    public function hMset($k, $fields) { $this->hash[$k] = $fields + $this->hgetall($k); }
    public function expire(...$args) {}
});
if (app('queue')->getDefaultDriver() !== 'sync') exit(1);
$data = ['type'=>'tsubasa','show'=>1,'enabled'=>true,'name'=>'isolated','host'=>'192.0.2.1', 'server_port'=>15300,'port'=>'16000-16999','rate'=>2,'group_ids'=>['19'],'protocol_settings'=>['tun_address'=>'10.9.0.1/24']];
$rules = ServerSave::create('/', 'POST', $data)->rules();
$node = Server::create(Validator::make($data, $rules)->validate())->refresh();
foreach (['15300',15300,'16000-16999'] as $port) {
    if (Validator::make(array_replace($data,['port'=>$port]), $rules)->fails()) exit(1);
}
foreach ([65536,'1-2','16000-16000','17000-16000','16000-70000','1,2'] as $port) {
    if (!Validator::make(array_replace($data,['port'=>$port]), $rules)->fails()) exit(1);
}
if (!Validator::make(array_replace_recursive($data,['protocol_settings'=>['hop_interval'=>4]]), $rules)->fails()) exit(1);
foreach (range(1, 3) as $i) {
    User::create(['email'=>"case$i@example.invalid",'uuid'=>(string)Illuminate\Support\Str::uuid(),'token'=>bin2hex(random_bytes(16)),'password'=>bin2hex(random_bytes(24)),'transfer_enable'=>100000000,'group_id'=>$i===3 ? 23 : 19,'banned'=>0,'expired_at'=>time()+3600,'u'=>0,'d'=>0]);
}
$controller = app(UniProxyController::class);
while (($line = fgets(STDIN)) !== false) {
    $in = json_decode($line, true);
    $action = $in['action'];
    $node->refresh();
    if ($action === 'link') {
        $user = User::findOrFail($in['id']);
        $servers = ServerService::getAvailableServers($user);
        $out = base64_decode((new App\Protocols\General($user,$servers))->handle()->getContent());
    } elseif ($action === 'stats') {
        $out = [User::orderBy('id')->get(['id','u','d']),[$node->u,$node->d],DB::table('v2_stat_server')->count(), DB::table('v2_stat_user')->count()];
    } elseif ($action === 'ban') {
        $out = User::where('id',$in['id'])->update(['banned'=>1]);
    } elseif ($action === 'quota') {
        $out = User::where('id',$in['id'])->update(['transfer_enable'=>$in['bytes']]);
    } elseif ($action === 'expire') {
        $out = User::where('id',$in['id'])->update(['expired_at'=>time()-1]);
    } elseif ($action === 'limits') {
        $out = User::where('id',1)->update(['speed_limit'=>$in['speed'],'device_limit'=>$in['devices']]);
    } elseif ($action === 'remote') {
        ServerService::processAlive(42, [1=>$in['ips']]);
        $out = 1;
    } elseif ($action === 'devices') {
        $out = (int)User::find(1)->online_count;
    } elseif (in_array($action, ['user','config','push','alive'],true)) {
        $req = Request::create('/api/v1/server/UniProxy/'.$action, in_array($action,['push','alive']) ? 'POST' : 'GET',[],[],[],['CONTENT_TYPE'=>'application/json'],json_encode($in['data']??[]));
        $req->attributes->set('node_info',$node);
        $req->headers->set('X-Tsubasa-Batch', $in['batch']??'');
        app()->instance('request', $req);
        $out = json_decode($controller->$action($req)->getContent(),true);
        if ($action === 'config') $out['base_config'] = ['pull_interval'=>10,'push_interval'=>10];
    } else exit(1);
    echo json_encode($out), "\n";
}
