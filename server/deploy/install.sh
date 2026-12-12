#!/usr/bin/env bash
set -euo pipefail

PUBLIC_URL="${1:?Nutzung: install.sh <öffentliche-url> [port]}"
PORT="${2:-8811}"
SRC="$HOME/lightclips-server"
DATA=/var/lib/lightclips

echo "==> Port $PORT prüfen"
if ss -ltn | grep -qE ":$PORT\b" && ! systemctl is-active --quiet lightclips; then
  echo "Port $PORT ist schon belegt – anderen Port angeben"; exit 1
fi

echo "==> Bauen (Release)"
cd "$SRC"
"$HOME/.cargo/bin/cargo" build --release

echo "==> Installieren"
sudo install -m755 target/release/lightclips-server /usr/local/bin/lightclips-server
id lightclips &>/dev/null || sudo useradd --system --home-dir "$DATA" --shell /usr/bin/nologin lightclips
sudo mkdir -p "$DATA/clips"
sudo chown -R lightclips:lightclips "$DATA"
sudo chmod 750 "$DATA"

sudo tee /usr/local/bin/lightclips >/dev/null <<EOF
exec sudo -u lightclips LIGHTCLIPS_DATA=$DATA /usr/local/bin/lightclips-server "\$@"
EOF
sudo chmod 755 /usr/local/bin/lightclips

echo "==> Konfiguration"
/usr/local/bin/lightclips setup "$PUBLIC_URL" "$PORT"
sudo -u lightclips sed -i "s/\"bind\": \"127.0.0.1:$PORT\"/\"bind\": \"0.0.0.0:$PORT\"/" "$DATA/config.json"

echo "==> systemd-Dienst"
sudo tee /etc/systemd/system/lightclips.service >/dev/null <<EOF
[Unit]
Description=LightClips Server
After=network-online.target
Wants=network-online.target

[Service]
User=lightclips
Group=lightclips
Environment=LIGHTCLIPS_DATA=$DATA
ExecStart=/usr/local/bin/lightclips-server serve
Restart=on-failure
RestartSec=3
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
ReadWritePaths=$DATA

[Install]
WantedBy=multi-user.target
EOF
sudo systemctl daemon-reload
sudo systemctl enable --now lightclips
sudo systemctl restart lightclips
sleep 1
systemctl is-active lightclips
curl -fsS "http://127.0.0.1:$PORT/api/health" && echo "  <- Health-Check OK"
