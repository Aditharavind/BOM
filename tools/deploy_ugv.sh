#!/usr/bin/env bash
# ---------------------------------------------------------------------------
#  Deploy the KAVACH backend + web console to the UGV computer and (re)start it.
#
#  Usage:  tools/deploy_ugv.sh                 # ugv@192.168.0.130
#          tools/deploy_ugv.sh ugv@10.0.0.5
#
#  * copies backend/ (not target/, logs/ or the vehicle's own config.toml) to ~/Adith/backend
#  * copies the built web console to ~/Adith/backend/web  -> http://<ugv>:8088 works in any browser
#  * installs backend/config.ugv.toml as the vehicle's config.toml (the old one is kept as
#    config.toml.bak-<date>): edit config.ugv.toml in the repo, not on the vehicle
#  * builds on the vehicle, installs the kavach-backend systemd service (replaces vajra-backend)
#  ssh asks for the password (and sudo on the vehicle asks once).
# ---------------------------------------------------------------------------
set -euo pipefail
cd "$(dirname "$0")/.."
HOST="${1:-ugv@192.168.0.130}"
DIR=Adith/backend

WEB=target/dx/ugv_c2/release/web/public
if [ ! -f "$WEB/index.html" ] || [ -n "$(find src assets -newer "$WEB/index.html" -print -quit)" ]; then
  echo "== building the web console"
  dx build --platform web --release
  touch "$WEB/index.html"
fi

echo "== copying to $HOST:$DIR"
ssh "$HOST" "mkdir -p $DIR/web"
rsync -az --delete --exclude target/ --exclude logs/ --exclude web/ --exclude config.toml --exclude 'config.toml.bak-*' backend/ "$HOST:$DIR/"
rsync -az --delete "$WEB/" "$HOST:$DIR/web/"
ssh "$HOST" "cd $DIR && { [ ! -f config.toml ] || cmp -s config.toml config.ugv.toml || cp config.toml config.toml.bak-\$(date +%Y%m%d-%H%M%S); } && cp config.ugv.toml config.toml"

echo "== building on the vehicle and restarting the service"
ssh -t "$HOST" "set -e; cd $DIR; source ~/.cargo/env 2>/dev/null || true; cargo build --release
  sudo cp kavach-backend.service /etc/systemd/system/kavach-backend.service
  if systemctl list-unit-files | grep -q '^vajra-backend'; then sudo systemctl disable --now vajra-backend; sudo rm -f /etc/systemd/system/vajra-backend.service; fi
  sudo systemctl daemon-reload
  sudo systemctl enable kavach-backend
  sudo systemctl restart kavach-backend
  sleep 3; systemctl --no-pager --lines=5 status kavach-backend"

IP="${HOST#*@}"
echo
echo "Console:  http://$IP:8088      API docs: http://$IP:8088/swagger-ui/"
