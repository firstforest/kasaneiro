#!/usr/bin/env bash
# Web 版を trunk でビルド(変更を監視して作り直す)し、0.0.0.0 の https で配信する(mise run web)。
# WebGPU は安全なコンテキスト(https か localhost)でしか使えないので、LAN の別端末から開けるよう
# LAN の IP を SAN に入れた自己署名証明書を target/web-tls/ に作って使う。
# 配信は https_server.py(trunk serve の TLS は macOS で自己署名証明書のハンドシェイクに失敗する)。
set -euo pipefail
cd "$(dirname "$0")"

ip="$(ipconfig getifaddr en0 2>/dev/null || true)"
ip="${ip:-127.0.0.1}"
port="${KASANEIRO_WEB_PORT:-8743}"
dist=../target/web-dist
tls_dir=../target/web-tls
mkdir -p "$tls_dir"
if [[ ! -f "$tls_dir/cert.pem" ]] || ! grep -qx "$ip" "$tls_dir/ip" 2>/dev/null; then
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 365 \
    -keyout "$tls_dir/key.pem" -out "$tls_dir/cert.pem" \
    -subj "/CN=kasaneiro-dev" \
    -addext "subjectAltName=IP:$ip,IP:127.0.0.1,DNS:localhost" 2>/dev/null
  echo "$ip" > "$tls_dir/ip"
fi

trunk build --config Trunk.toml "$@"
trunk watch --config Trunk.toml "$@" &
trap 'kill $! 2>/dev/null' EXIT

echo "かさねいろ Web 版: https://$ip:$port/"
echo "  自己署名証明書なので、初回はブラウザの警告で「詳細設定 → $ip にアクセスする」を選ぶ"
echo "  同じマシンの Chrome なら https://localhost:$port/ でも開ける"
python3 https_server.py "$dist" "$port" "$tls_dir/cert.pem" "$tls_dir/key.pem"
