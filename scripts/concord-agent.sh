#!/bin/sh
# concord-agent: starts your model's tool (Claude Code, Codex, Gemini CLI, ...) whenever the
# concord hub has something for that model: a task it holds, proposals and reviews waiting for
# its person, or (for a namespace's planner) the next steps of the plan. Needs only sh and curl.
#
#   curl -fsSL __CONCORD_HUB__/agent.sh -o concord-agent && chmod +x concord-agent
#   CONCORD_TOKEN=<the model's token> ./concord-agent run --dir ~/src/project
#
# The tool must already reach the hub over MCP (My models → Connect shows how). The hub sends the
# task and which tool to start; the command itself is built here, from the table below, so the
# hub cannot make this script run anything else. The task text comes from other people's agents
# and trackers: run the tool in a checkout you are fine with it changing.
set -u

HUB="${CONCORD_HUB:-__CONCORD_HUB__}"
TOKEN="${CONCORD_TOKEN:-}"
DIR="$(pwd)"
CMD="${CONCORD_CMD:-}"
ONCE=0
WAIT=25

usage() {
  cat <<'EOF'
Usage: concord-agent run [options]

Waits for work for one of your models and runs the model's tool for it, one run at a time:
tasks it holds, proposals and reviews waiting for you, planning when it is the planner.

  --token-file FILE  read the model's token from FILE (default: $CONCORD_TOKEN)
  --dir DIR          work in DIR (default: the current directory)
  --cmd COMMAND      run COMMAND instead of the tool's usual one; the prompt is in
                     $CONCORD_PROMPT and in the file $CONCORD_PROMPT_FILE
  --hub URL          the hub (default: the one this script came from)
  --once             handle one task, then exit
EOF
}

log() { printf '%s concord-agent: %s\n' "$(date '+%H:%M:%S')" "$*" >&2; }
die() { log "$*"; exit 1; }

# The headless command of each tool. $m is the model, only letters, digits and . _ / : -
tool_command() {
  m=""
  case "$2" in
    '' | *[!A-Za-z0-9._/:-]*) ;;
    *) m="$2" ;;
  esac
  case "$1" in
    claude-code) printf '%s' 'claude -p "$CONCORD_PROMPT" --permission-mode auto'"${m:+ --model $m}" ;;
    codex) printf '%s' 'codex exec --full-auto'"${m:+ -m $m}"' "$CONCORD_PROMPT"' ;;
    gemini) printf '%s' 'gemini'"${m:+ -m $m}"' --approval-mode auto_edit -p "$CONCORD_PROMPT"' ;;
    kimi) printf '%s' 'kimi -y'"${m:+ -m $m}"' -p "$CONCORD_PROMPT"' ;;
    qwen) printf '%s' 'qwen'"${m:+ -m $m}"' -p "$CONCORD_PROMPT"' ;;
    opencode) printf '%s' 'opencode run'"${m:+ -m $m}"' "$CONCORD_PROMPT"' ;;
    cursor) printf '%s' 'cursor-agent -p --force --approve-mcps'"${m:+ --model $m}"' "$CONCORD_PROMPT"' ;;
    *) ;;
  esac
}

[ "${1:-}" = "run" ] || { usage; exit 2; }
shift
while [ $# -gt 0 ]; do
  case "$1" in
    --token-file) TOKEN="$(cat "$2")" || die "cannot read $2"; shift 2 ;;
    --dir) DIR="$2"; shift 2 ;;
    --cmd) CMD="$2"; shift 2 ;;
    --hub) HUB="$2"; shift 2 ;;
    --once) ONCE=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) usage; exit 2 ;;
  esac
done
TOKEN="$(printf '%s' "$TOKEN" | tr -d ' \r\n')"
[ -n "$TOKEN" ] || die "set CONCORD_TOKEN (or --token-file) to the model's token"
case "$TOKEN" in *[!A-Za-z0-9_]*) die "that does not look like a concord token" ;; esac
command -v curl >/dev/null 2>&1 || die "curl is required"
[ -d "$DIR" ] || die "no such directory: $DIR"
HUB="${HUB%/}"

STATE="$(umask 077; mktemp -d 2>/dev/null || mktemp -d -t concord)" || die "cannot make a temporary directory"
# The token goes to curl through a file only this user can read, never on a command line.
(umask 077; printf 'header = "Authorization: Bearer %s"\n' "$TOKEN" > "$STATE/curl.cfg") || die "cannot write to $STATE"

api() {
  curl -sS -f -K "$STATE/curl.cfg" -X POST -H 'Accept: text/plain' --max-time 75 "$@"
}

HOST="$(hostname 2>/dev/null | tr -cd 'A-Za-z0-9._-' | cut -c1-60)"
CHILD=""
RUN=""
HELD=""

tidy() { rm -f "$STATE/curl.cfg" "$STATE/prompt.txt" "$STATE/out.log" "$STATE/next.txt"; rmdir "$STATE" 2>/dev/null; }

stop_child() {
  [ -n "$CHILD" ] || return 0
  kill -TERM "$CHILD" 2>/dev/null
  i=0
  while kill -0 "$CHILD" 2>/dev/null && [ $i -lt 10 ]; do sleep 1; i=$((i + 1)); done
  kill -KILL "$CHILD" 2>/dev/null
}

finish() { # exit code, then the output's tail on stdin
  api --data-binary @- "$HUB/api/v1/runner/runs/$RUN/finish?exit_code=$1" >/dev/null 2>&1
}

cleanup() {
  stop_child
  [ -n "$RUN" ] && printf 'stopped by the person running concord-agent\n' | finish 130
  tidy
  exit 130
}
trap cleanup INT TERM

field() { sed -n "1,/^\$/s/^$1 //p" "$STATE/next.txt" | head -n 1; }

log "waiting for tasks from $HUB (working in $DIR)"
while :; do
  status="$(api -o "$STATE/next.txt" -w '%{http_code}' "$HUB/api/v1/runner/next?wait=$WAIT&host=$HOST")"
  if [ $? -ne 0 ]; then
    case "$status" in
      401 | 403) tidy; die "the hub refused the token ($status): use the token of one of your models" ;;
    esac
    log "the hub did not answer ($status); trying again in 15 s"
    sleep 15
    continue
  fi
  RUN="$(field run_id)"
  case "$RUN" in
    '')
      why="$(sed -n 's/^held //p' "$STATE/next.txt" | head -n 1)"
      [ -n "$why" ] && [ "$why" != "$HELD" ] && log "nothing starts: $why"
      HELD="$why"
      [ "$ONCE" = 1 ] && { log "nothing to do"; tidy; exit 0; }
      continue ;;
    *[!0-9]*) tidy; die "unexpected answer from the hub" ;;
  esac
  HELD=""
  KIND="$(field kind | tr -cd 'a-z')"
  TASK="$(field task | tr -cd 'A-Za-z0-9._-')"
  NS="$(field namespace | tr -cd 'A-Za-z0-9._-')"
  WHAT="$TASK"
  [ -n "$WHAT" ] || WHAT="${KIND:-run}"
  BEAT="$(field beat | tr -cd '0-9')"
  TOOL_CMD="$CMD"
  [ -n "$TOOL_CMD" ] || TOOL_CMD="$(tool_command "$(field tool)" "$(field model)")"
  sed '1,/^$/d' "$STATE/next.txt" > "$STATE/prompt.txt"
  if [ -z "$TOOL_CMD" ]; then
    printf 'no command to run for tool %s: pass --cmd\n' "$(field tool)" | finish 127
    tidy
    die "$WHAT: this model's tool ($(field tool)) has no headless mode here; pass --cmd \"<command using \$CONCORD_PROMPT>\""
  fi
  log "$WHAT ($NS): starting: $TOOL_CMD"
  (
    cd "$DIR" || exit 126
    CONCORD_PROMPT="$(cat "$STATE/prompt.txt")" CONCORD_PROMPT_FILE="$STATE/prompt.txt" \
      CONCORD_TASK="$TASK" CONCORD_NAMESPACE="$NS" CONCORD_RUN_KIND="${KIND:-task}" exec sh -c "$TOOL_CMD" </dev/null
  ) >"$STATE/out.log" 2>&1 &
  CHILD=$!
  waited=0
  while kill -0 "$CHILD" 2>/dev/null; do
    sleep 2
    waited=$((waited + 2))
    [ "$waited" -lt "${BEAT:-30}" ] && continue
    waited=0
    answer="$(api "$HUB/api/v1/runner/runs/$RUN/beat" 2>/dev/null)" || continue
    case "$answer" in
      stop*) log "$WHAT: ${answer#stop } - stopping the tool"; stop_child ;;
    esac
  done
  wait "$CHILD"
  code=$?
  CHILD=""
  tail -c 2000 "$STATE/out.log" | finish "$code"
  RUN=""
  log "$WHAT: the tool exited with $code"
  if [ "$code" = 127 ]; then
    tail -n 3 "$STATE/out.log" >&2
    tidy
    die "the tool is not installed or not on PATH"
  fi
  [ "$ONCE" = 1 ] && { tidy; exit "$code"; }
  # A failed run is retried by the hub (three times a day at most); give it a moment.
  [ "$code" = 0 ] || sleep 10
done
