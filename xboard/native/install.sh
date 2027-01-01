#!/bin/sh
# Run on the Docker host. Stage all changes and retain the original files.
set -eu
here=$(CDPATH='' cd "$(dirname "$0")" && pwd)
cd "${1:?请提供 Xboard Compose 目录}"
container=${2:-xboard-xboard-1}
test -f compose.yaml
test "$(docker compose ps -q xboard)" = "$(docker inspect --format '{{.Id}}' "$container")"
service=app/Services/TsubasaService.php
dest=.v2bx-native/overlay/$service
if [ -f "$dest" ] && cmp -s .v2bx-native/override.yaml compose.override.yaml; then
    old=$(sha256sum "$dest" | cut -d' ' -f1)
    live=$(docker exec "$container" sha256sum "$service" | cut -d' ' -f1)
    [ "$old" = "$live" ] || { echo '运行中的 TsubasaService 与覆盖文件不一致，请先检查'; exit 1; }
    if cmp -s "$here/TsubasaService.php" "$dest"; then exec python3 "$here/upgrade.py" "$container"; fi
    [ "$old" = feb91a9edd919c38a4de4b9bf955da87f89e40c49a10a92fe99a356fbb0df9ac ] || { echo '保留定制的 TsubasaService，停止更新'; exit 1; }
    docker exec -i "$container" php -l < "$here/TsubasaService.php"
    cp -p "$dest" .v2bx-native/TsubasaService-0.2.0.php
    update_service() {
        cat "$1" > "$dest" || return 1
        if [ "$(docker exec "$container" sha256sum "$service" | cut -d' ' -f1)" != "$(sha256sum "$dest" | cut -d' ' -f1)" ]; then
            docker cp "$dest" "$container:/www/$service" || return 1
        fi
        docker exec "$container" php artisan octane:reload
    }
    if ! update_service "$here/TsubasaService.php"; then
        update_service .v2bx-native/TsubasaService-0.2.0.php
        exit 1
    fi
    echo '已更新 Tsubasa 跨节点设备同步'
    exec python3 "$here/upgrade.py" "$container"
fi
for f in compose.override.yaml compose.override.yml docker-compose.override.yml docker-compose.override.yaml .v2bx-native; do
    [ ! -e "$f" ] || { echo "检测到 $f，保留现有配置并退出" >&2; exit 1; }
done
work=$(mktemp -d .v2bx-stage.XXXXXX)
remote=$(docker exec "$container" mktemp -d /tmp/tsubasa.XXXXXX)
trap 'docker exec "$container" rm -rf "$remote"; rm -rf "$work"' EXIT
mkdir "$work/original"
docker exec "$container" tar cf - app/Models/Server.php app/Http/Requests/Admin/ServerSave.php \
    app/Services/ServerService.php app/Http/Middleware/Server.php app/Protocols/General.php \
    app/Http/Controllers/V1/Server/UniProxyController.php public/assets/admin/manifest.json \
    public/assets/admin/assets/index-CEIYH7i8.js | tar xf - -C "$work/original"
python3 "$here/patch.py" "$work/original" "$work/overlay" > "$work/files"
node --input-type=module --check < "$(find "$work/overlay" -name '*.js')"
docker cp "$work/overlay" "$container:$remote/overlay"
docker cp "$here/schema.php" "$container:$remote/schema.php"
docker exec "$container" sh -ec 'find "$1" -name "*.php" | while read -r file; do php -l "$file" || exit 1; done' sh "$remote"
{
    echo 'services:'
    echo '  xboard:'
    echo '    volumes:'
    while read -r file; do
        echo "      - ./.v2bx-native/overlay/$file:/www/$file:ro"
    done < "$work/files"
} > "$work/override.yaml"
docker compose -f compose.yaml -f "$work/override.yaml" config --quiet
docker exec "$container" php "$remote/schema.php"
mv "$work" .v2bx-native
cp .v2bx-native/override.yaml compose.override.yaml
if ! docker exec "$container" cp -R "$remote/overlay/." /www/ || ! docker exec "$container" php artisan octane:reload; then
    docker cp .v2bx-native/original/. "$container:/www/"
    mv compose.override.yaml .v2bx-native/failed.yaml
    docker exec "$container" php artisan octane:reload
    exit 1
fi
echo '已更新节点管理、订阅和 UniProxy。原文件保存在 .v2bx-native/original/。'
