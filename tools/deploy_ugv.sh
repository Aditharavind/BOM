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
#    with its start/stop event log (logs/service-events.log)
#  * installs a nightly cron job that deletes backend log files older than 7 days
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
rsync -az --delete --exclude target/ --exclude logs/ --exclude web/ --exclude dist/ --exclude config.toml --exclude 'config.toml.bak-*' backend/ "$HOST:$DIR/"
rsync -az --delete "$WEB/" "$HOST:$DIR/web/"
# integration kit for the vehicle-software teams (download page http://<ugv>:7600)
ssh "$HOST" "mkdir -p $DIR/dist"
rsync -az tools/kavach_vehicle_link.py docs/VEHICLE_INTEGRATION.md "$HOST:$DIR/dist/"
# APK download page on the vehicle (http://<ugv>:7600): the latest android/build_apk.sh output
if [ -f dist/kavach-c2.apk ]; then
  rsync -az dist/kavach-c2.apk dist/kavach-c2.apk.txt "$HOST:$DIR/dist/"
else
  echo "note: dist/kavach-c2.apk not built - run android/build_apk.sh to serve it from the vehicle"
fi
ssh "$HOST" "cd $DIR && { [ ! -f config.toml ] || cmp -s config.toml config.ugv.toml || cp config.toml config.toml.bak-\$(date +%Y%m%d-%H%M%S); } && cp config.ugv.toml config.toml"

echo "== building on the vehicle and restarting the service"
ssh -t "$HOST" "set -e; cd $DIR; source ~/.cargo/env 2>/dev/null || true; cargo build --release
  chmod +x service/kavach-service-event.sh
  sudo cp service/kavach-backend.service /etc/systemd/system/kavach-backend.service
  if systemctl list-unit-files | grep -q '^vajra-backend'; then sudo systemctl disable --now vajra-backend; sudo rm -f /etc/systemd/system/vajra-backend.service; fi
  sudo systemctl daemon-reload
  sudo systemctl enable kavach-backend
  sudo systemctl restart kavach-backend
  ( crontab -l 2>/dev/null | grep -v '# kavach-logs' || true; echo \"30 3 * * * find \$HOME/$DIR/logs -type f -name '*.log' -mtime +7 -delete  # kavach-logs: keep 1 week\" ) | crontab -
  sleep 3; systemctl --no-pager --lines=5 status kavach-backend; echo; crontab -l | grep kavach-logs"

IP="${HOST#*@}"
echo
echo "Console:  http://$IP:8088      API docs: http://$IP:8088/swagger-ui/"
