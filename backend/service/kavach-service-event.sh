#!/usr/bin/env bash
# ---------------------------------------------------------------------------
#  KAVACH backend service events -> logs/service-events.log
#
#  Called by systemd (backend/service/kavach-backend.service):
#    ExecStartPre=...kavach-service-event.sh start
#    ExecStopPost=...kavach-service-event.sh stop     (systemd sets SERVICE_RESULT / EXIT_CODE / EXIT_STATUS)
#
#  Records every start and stop: HOW it ended (clean stop, killed with SIGKILL, out of memory, crash,
#  error exit) and WHO did it (sudo command from the journal, system shutdown, ...). The file is
#  readable in the console (LOGS -> FILES), with GET /api/logs/files/service-events.log, or with
#  `tail -f ~/Adith/backend/logs/service-events.log`.
#  Never fails (a logging problem must not stop the backend from starting).
# ---------------------------------------------------------------------------
DIR="$(cd "$(dirname "$0")/.." && pwd)"
LOG="$DIR/logs/service-events.log"
UNIT="kavach-backend"
mkdir -p "$DIR/logs" 2>/dev/null
now() { date '+%Y-%m-%d %H:%M:%S %Z'; }

# the sudo command of the last 20 s that matches the event ($1 = regex), as 'user "x" ran: <cmd>'
who_sudo() {
  journalctl --since "-20s" -o cat _COMM=sudo 2>/dev/null \
    | grep -E "COMMAND=.*($1)" | tail -1 \
    | sed -E 's/^ *([^ ]+) *:.*COMMAND=(.*)$/user "\1" ran: \2/'
}
SYSTEMCTL_STOP='systemctl (stop|restart|kill|disable --now)[^;]*kavach-backend'
KILL_CMDS='systemctl kill[^;]*kavach-backend|/kill |/pkill |/killall '
START_CMDS='systemctl (start|restart|enable --now)[^;]*kavach-backend'


case "$1" in
start)
  restarts="$(systemctl show -p NRestarts --value "$UNIT" 2>/dev/null)"
  up_s="$(cut -d. -f1 /proc/uptime)"
  why="started"
  [ -n "$up_s" ] && [ "$up_s" -lt 180 ] && why="started at boot (computer up ${up_s}s)"
  [ -n "$restarts" ] && [ "$restarts" != "0" ] && why="$why - automatic restart #$restarts by systemd"
  # an automatic restart is systemd's own doing: only a manual start gets a "who"
  if [ -z "$restarts" ] || [ "$restarts" = "0" ]; then
    w="$(who_sudo "$START_CMDS")"
    [ -n "$w" ] && why="$why - $w"
  fi
  line="$(now)  START  $why"
  ;;
stop)
  res="${SERVICE_RESULT:-?}"; code="${EXIT_CODE:-?}"; st="${EXIT_STATUS:-?}"
  case "$code/$st" in
    exited/0)   how="stopped cleanly (exit 0)" ;;
    exited/*)   how="EXITED WITH ERROR code $st" ;;
    killed/TERM|killed/INT|killed/HUP) how="stopped by SIG$st" ;;
    killed/KILL) how="KILLED with SIGKILL (kill -9, or it did not stop within the timeout)" ;;
    killed/*)   how="KILLED by SIG$st" ;;
    dumped/*)   how="CRASHED (signal $st, core dump)" ;;
    *)          how="ended: $code $st" ;;
  esac
  if journalctl -k --since "-3min" -o cat 2>/dev/null | grep -qiE 'out of memory.*ugv_backend|oom.*ugv_backend'; then
    how="KILLED BY THE KERNEL: OUT OF MEMORY"
  fi
  # what systemd is doing with the unit: a stop job = someone stopped it, restart job = restart
  job="$(systemctl list-jobs --no-legend 2>/dev/null | awk -v u="$UNIT.service" '$2==u {print $3}' | head -1)"
  state="$(systemctl is-system-running 2>/dev/null)"
  if [ "$state" = "stopping" ]; then
    who="system shutdown / reboot"
  else
    case "$job" in
      stop|restart)
        who="$(who_sudo "$SYSTEMCTL_STOP")"
        [ -z "$who" ] && who="systemctl $job" ;;
      *)
        who="$(who_sudo "$KILL_CMDS")"
        [ -z "$who" ] && who="not requested through systemctl (the process exited, or was killed directly by a user's kill / pkill)" ;;
    esac
  fi
  next="systemd will restart it automatically"
  [ "$job" = "stop" ] && next="stays stopped until: sudo systemctl start $UNIT"
  [ "$job" = "restart" ] && next="restarting now (systemctl restart)"
  [ "$state" = "stopping" ] && next="computer is shutting down"
  line="$(now)  STOP   $how - by: $who - $next  [result=$res code=$code status=$st]"
  ;;
*)
  line="$(now)  $*"
  ;;
esac

echo "$line" >> "$LOG" 2>/dev/null
echo "$line"                                    # also into the systemd journal
# keep the file small: last 5000 events
if [ "$(wc -l < "$LOG" 2>/dev/null || echo 0)" -gt 5000 ]; then
  tail -n 5000 "$LOG" > "$LOG.tmp" 2>/dev/null && mv "$LOG.tmp" "$LOG"
fi
exit 0
