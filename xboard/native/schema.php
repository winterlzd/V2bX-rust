<?php
// Run from the Xboard root with php /path/to/schema.php.
require 'vendor/autoload.php';
$app = require 'bootstrap/app.php';
$app->make(Illuminate\Contracts\Console\Kernel::class)->bootstrap();
use Illuminate\Support\Facades\Schema;
use Illuminate\Database\Schema\Blueprint;

if (!Schema::hasTable('v2bx_tsubasa_peers')) {
    Schema::create('v2bx_tsubasa_peers', function (Blueprint $table) {
        $table->unsignedBigInteger('server_id');
        $table->unsignedBigInteger('user_id');
        $table->unsignedSmallInteger('slot');
        $table->primary(['server_id', 'user_id']);
        $table->unique(['server_id', 'slot']);
    });
}
