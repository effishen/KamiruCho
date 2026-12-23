#!/usr/bin/env bash
set -euo pipefail
umask 077
ulimit -c 0
invocation=$PWD
cd "$(dirname "$(realpath "$0")")"
workspace="$PWD"
# A sibling checkout workspace can expose this same entry point via a symlink.
if [[ -L ../kamirucho.sh && ../kamirucho.sh -ef ./kamirucho.sh ]];then workspace=$(dirname "$PWD");fi
export KAMIRU_STATE="${KAMIRU_STATE:-$workspace/data}"
export KAMIRU_CONFIG="${KAMIRU_CONFIG:-$workspace/secrets}"
export KAMIRU_WEB="$PWD/web/dist"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$workspace/build/rust}"
export CARGO_HOME="${CARGO_HOME:-$workspace/tools/cargo}"
export COREPACK_HOME="${COREPACK_HOME:-$workspace/cache/corepack}"
export npm_config_cache="${npm_config_cache:-$workspace/cache/npm}"
export XDG_CACHE_HOME="$workspace/cache"
export KAMIRU_ARCHIVE_ROOT="$workspace/media/archive"
export KAMIRU_ARCHIVE_LABEL="$KAMIRU_ARCHIVE_ROOT"
export KAMIRU_RECORDINGS="$workspace/media/recordings"
export KAMIRU_UPDATES="$workspace/updates"
export KAMIRU_MODELS="$workspace/cache/models"
unset KAMIRU_ARCHIVE
export GST_DEBUG=0
unset GST_DEBUG_FILE GST_DEBUG_DUMP_DOT_DIR SSLKEYLOGFILE
runtime="$workspace/runtime"
settings="$workspace/config"
certs="$workspace/certificates"
log(){ printf '[%s] %s\n' "$(date +%s)" "$*"; }
source "$PWD/packaging/service.sh"

# Explain the default before doing any setup. Only a person at a terminal waits.
manual_start_notice(){
    local launcher=$0
    if [[ "$launcher" != */* ]];then launcher="./$launcher";fi
    printf '%s\n' 'KamiruCho runs manually by default. It will not start at boot.' >&2
    printf 'After the first manual start, run %q --install-service to install the systemd service and start automatically at boot.\n' "$launcher" >&2
    if [[ "${1:-}" == --foreground ]];then
        printf '%s\n' 'Stop the foreground process before installing the service.' >&2
    fi
    if [[ -t 0 && -t 2 ]];then
        printf '%s\n' 'Continuing automatically in 3 seconds. Press Ctrl+C to cancel.' >&2
        sleep 3
    fi
}
source "$PWD/packaging/recovery.sh"
case "$*" in
    --help|-h)
        log "run $0 to start or manage Core. Use status, stop, restart or --update."
        log "service options --install-service, --uninstall-service, --repair-service, --fresh-service"
        log "use --repair-service and --fresh-service only for an incomplete installation";exit 0;;
    ""|start|--no-update|--foreground|restart|--force-restart|--install-service|--repair-service|--fresh-service|--uninstall-service|status|doctor|"doctor --fix")
        choose_recovery "$@";;
esac
case "$*" in
    ""|start|--no-update|--foreground|restart|--force-restart)
        if ! managed;then manual_start_notice "${1:-}";fi;;
esac

if [[ "$recovery" == cleanup ]];then
    mkdir -p "$runtime"
    exec 9>>"$runtime/launcher.lock"
    flock -n 9 || { log "another launcher is busy";exit 1; }
    remove_registration
    exit 0
fi
mkdir -p "$KAMIRU_STATE" "$KAMIRU_CONFIG" "$settings" "$certs" "$runtime" "$workspace/logs" "$workspace/cache"
mkdir -p "$KAMIRU_RECORDINGS" "$KAMIRU_UPDATES" "$KAMIRU_ARCHIVE_ROOT"
[[ ! -L "$KAMIRU_ARCHIVE_ROOT" && "$(realpath -e "$KAMIRU_ARCHIVE_ROOT")" == "$KAMIRU_ARCHIVE_ROOT" ]] || exit 1
if [[ -s "$settings/archive" ]];then export KAMIRU_ARCHIVE="$(<"$settings/archive")";fi
if [[ ! -e "$KAMIRU_CONFIG/tls.crt" && ! -L "$KAMIRU_CONFIG/tls.crt" ]];then
    ln -s "$(realpath --relative-to="$KAMIRU_CONFIG" "$certs")/tls.crt" "$KAMIRU_CONFIG/tls.crt"
fi
exec 9>"$runtime/launcher.lock"
flock -n 9 || { echo "Another launcher is busy"; exit 1; }
bin="$CARGO_TARGET_DIR/debug/kamirucho"
pidfile="$runtime/core.pid"
events="$workspace/logs/core.log"
address="$settings/address"
if [[ -n "$recovery" ]];then
    recovery_check
    recovery_addr="$KAMIRU_ADDR"
    # A truncated operator file must not block an address chosen for recovery.
    if [[ -e "$address" && ! "$(<"$address")" =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}:[0-9]{1,5}$ ]];then
        log "restore the selected address in $address"
        printf '%s\n' "$recovery_addr" > "$address"
    fi
fi
if [[ ! -e "$address" ]]; then printf '%s\n' "${KAMIRU_ADDR:-127.0.0.1:8443}" > "$address"; fi
export KAMIRU_ADDR="$(<"$address")"
[[ "$KAMIRU_ADDR" =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}:[0-9]{1,5}$ ]] || exit 1
url="https://$KAMIRU_ADDR"
running(){
    [[ -s "$pidfile" ]] && read -r pid stamp < "$pidfile" &&
    [[ "$pid" =~ ^[0-9]+$ && -e /proc/$pid/exe && "$(awk '{print $22}' "/proc/$pid/stat")" == "$stamp" ]] || return 1
    local actual
    actual=$(readlink "/proc/$pid/exe") || return 1
    [[ "$actual" == "$bin" || "$actual" == "$bin (deleted)" || "$actual" == "$workspace"/releases/*/kamirucho ]]
}
source "$PWD/packaging/dependencies.sh"
export KAMIRU_TMP="$runtime"
if ! managed && [[ -s "$runtime/manual-release" ]];then
    release="$workspace/releases/$(<"$runtime/manual-release")"
    verify_release "$release" || exit 1
    bin="$release/kamirucho"
    export KAMIRU_WEB="$release/web"
fi
ready(){ curl --noproxy '*' -fs --max-time 2 --cacert "$KAMIRU_CONFIG/tls.crt" "$url/ready"; }
status(){
    if managed;then service_status;return;fi
    if ! running; then log "core stopped";return 1;fi
    local version
    if ! version=$(ready); then log "core running but not ready PID=$pid";return 1;fi
    log "core ready version=$version mode=manual PID=$pid"
    activity
    if [[ -t 1 ]]; then printf '%s\n' "$url"; fi
}
stop(){
    activity
    if managed;then service_privileges;sudo systemctl stop "$unit";log "service stopped";return;fi
    if ! running;then log "core stopped";return;fi
    kill -TERM "$pid"
    for _ in {1..100};do if ! running;then log "core stopped";return;fi;sleep .1;done
    log "shutdown timed out";return 1
}
build(){
    prerequisites build fix
    if managed;then prepare_service;return;fi
    build_manual
}
build_manual(){
    log "building Core"
    cargo build --locked -j 2 --quiet
    log "building web interface"
    (cd web; corepack npm@11.12.0 ci --ignore-scripts --no-audit --no-fund && corepack npm@11.12.0 run build -- --emptyOutDir false)
    if git rev-parse --verify HEAD >/dev/null 2>&1 && [[ -z "$(git status --porcelain)" ]]; then
        git rev-parse HEAD > "$runtime/built-revision"
    else
        : > "$runtime/built-revision"
    fi
    if [[ -f "$runtime/manual-release" ]];then unlink "$runtime/manual-release";fi
    bin="$CARGO_TARGET_DIR/debug/kamirucho"
    export KAMIRU_WEB="$PWD/web/dist"
    "$bin" --check-state
    "$bin" --version > "$runtime/source.version"
    log "build complete"
}
show_initial_login(){
    if [[ -t 0 && -t 1 && -t 2 ]];then
        python3 -IB packaging/runtime.py initial-login ||
            log "cannot verify the initial login. Check $KAMIRU_STATE/core.sqlite and $KAMIRU_CONFIG/admin.initial"
    fi
}
restart_core(){
    local before
    before=$(python3 -IB packaging/runtime.py continuous) || before=unknown
    if managed;then service_privileges;activate restart;else
        if [[ -x "$bin" && -s "$runtime/source.version" && ! -f "$runtime/manual-release" ]];then "$bin" --check-state;fi
        stop;start start
    fi
    # A camera can be offline while Core is healthy. Keep the other writers
    # running and report missing saves separately from activation failures.
    if ! python3 -IB packaging/runtime.py confirm "$before";then
        log "recording verification incomplete, check Recordings > Settings"
        return 2
    fi
}
start(){
    if managed;then
        if ! systemctl is-active --quiet "$unit";then
            service_privileges;sudo systemctl start "$unit"; service_ready
        fi
        service_status;return
    fi
    if running;then status;return;fi
    if [[ ! -x "$bin" || ! -s "$KAMIRU_WEB/index.html" ]];then build;fi
    if [[ ! -e "$KAMIRU_CONFIG/tls.crt" ]];then
        openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 365 -subj /CN=KamiruCho -addext "subjectAltName=IP:${KAMIRU_ADDR%:*}" -addext 'basicConstraints=critical,CA:FALSE' -keyout "$KAMIRU_CONFIG/tls.key" -out "$certs/tls.crt" 2>/dev/null
    fi
    if [[ "$1" == --foreground ]];then
        exec 9>&-
        # The launcher becomes Core. Keep the terminal display separate from Core logs.
        if [[ -t 0 && -t 1 && -t 2 ]];then
            (
                for _ in {1..80};do
                    kill -0 "$$" 2>/dev/null || exit 0
                    if [[ /proc/$$/exe -ef "$bin" ]] && ready >/dev/null;then
                        printf '%s\n' "$url"
                        show_initial_login
                        exit 0
                    fi
                    sleep .15
                done
            ) <&0 &
        fi
        exec "$bin"
    fi
    nohup setsid "$bin" 9>&- </dev/null >>"$events" 2>/dev/null &
    pid=$!
    printf '%s %s\n' "$pid" "$(awk '{print $22}' "/proc/$pid/stat")" > "$pidfile"
    for _ in {1..80};do if running && ready >/dev/null;then status;return;fi;sleep .15;done
    log "startup failed, inspect core.log";return 1
}
confirm(){
    local reply
    [[ -t 0 ]] || return 1
    read -r -p "$1 [y/N] " reply && [[ "$reply" == y || "$reply" == Y ]]
}
update_source(){
    local mode=$1 current next
    [[ "$(git branch --show-current)" == main && "$(git rev-parse --abbrev-ref '@{upstream}' 2>/dev/null)" == origin/main ]] ||
        { log "update requires main tracking origin/main"; return 1; }
    [[ -z "$(git status --porcelain)" ]] ||
        { log "local changes detected, leaving the checkout untouched"; return 1; }
    log "checking origin/main for source updates"
    GIT_TERMINAL_PROMPT=0 timeout 30 git fetch --quiet --no-tags origin main 2>/dev/null ||
        { log "update check failed, check Git access and connectivity"; return 1; }
    current=$(git rev-parse HEAD)
    next=$(git rev-parse FETCH_HEAD)
    git merge-base --is-ancestor "$current" "$next" ||
        { log "cannot fast-forward, leaving local commits untouched"; return 1; }
    if [[ "$current" != "$next" ]]; then
        log "available update ${current:0:12} to ${next:0:12}"
        git --no-pager diff --shortstat "$current" "$next"
        log "comparing the release archive with the fetched Git tree"
        python3 -IB packaging/verify.py source "$next" ||
            { log "no matching source archive, leaving current files and service unchanged";return 1; }
        confirm "Fast-forward this checkout and prepare the build?" ||
            { log "update deferred"; return 0; }
        [[ "$(git rev-parse HEAD)" == "$current" && -z "$(git status --porcelain)" ]] ||
            { log "checkout changed during review, aborting"; return 1; }
        git merge --quiet --ff-only "$next"
        # Re-enter through the new launcher so changes to the build steps apply.
        exec 9>&-
        if [[ "$mode" == restart ]];then
            ./kamirucho.sh build && exec ./kamirucho.sh --force-restart
        else
            ./kamirucho.sh build && log "update prepared, restart to activate"
        fi
        return
    fi
    log "source is current"
    if [[ ! -x "$bin" || ! -s "$KAMIRU_WEB/index.html" || ! -f "$runtime/built-revision" ]] ||
        [[ "$(<"$runtime/built-revision")" != "$current" ]]; then
        build
        log "build prepared, restart to activate"
    fi
    if [[ "$mode" == restart ]];then restart_core;fi
}
if [[ -n "$recovery" ]];then
    if running;then log "manual Core is running. Stop it before service recovery.";exit 1;fi
    export KAMIRU_ADDR="$recovery_addr"
    url="https://$KAMIRU_ADDR"
    case "$recovery" in
        repair) repair_service;;
        fresh)
            prerequisites build fix
            # Do not discard the registration if this checkout cannot build.
            build_manual
            fresh_workspace
            remove_registration
            log "write $address and initialise new accounts and keys in $KAMIRU_CONFIG"
            printf '%s\n' "$KAMIRU_ADDR" > "$address"
            start start
            service_install;;
    esac
    show_initial_login
    exit 0
fi
if [[ "${1:-}" == --verify && $# == 2 ]];then
    file=$(realpath -e -- "$invocation/$2" 2>/dev/null || true)
    if [[ "$2" == /* ]];then file=$2;fi
    python3 -IB packaging/verify.py archive "$file" || { log "release verification failed";exit 1; }
    exit 0
fi
if [[ "${1:-}" == --grant-archive && $# == 2 ]];then
    archive=$(realpath -e "$2")
    [[ -d "$archive" && "$archive" =~ ^/[a-zA-Z0-9._/-]+$ && "$archive" != "$workspace" &&
        "$archive" != "$workspace/"* && "$workspace" != "$archive/"* ]] ||
        { log "use a separate dedicated directory outside the workspace";exit 1; }
    [[ -f "$archive/.kamirucho-volume" || -z "$(find "$archive" -mindepth 1 -maxdepth 1 -print -quit)" ]] ||
        { log "archive destination must be empty or already paired"; exit 1; }
    confirm "Grant the recorder access to this local directory?" || exit 1
    if managed;then
        service_privileges
        sudo -u kamirucho test -w "$archive" || { log "service account needs write access first";exit 1; }
    fi
    printf '%s\n' "$archive" > "$settings/archive"
    log "grant saved, reinstall service or restart manual mode to apply it"
    exit 0
fi
case "$*" in
    "")
        if ! managed && ! running;then
            start start
            show_initial_login
            exit 0
        fi
        start start
        show_initial_login
        if [[ -t 0 ]];then
            read -r -p "[U]pdate source, [R]estart, or Enter to keep running: " choice || exit 0
            case "$choice" in
                u|U) update_source prepare;;
                r|R) if confirm "Restart and disconnect active viewers?";then restart_core;fi;;
            esac
        fi;;
    build) build;;
    start|--foreground) start "$1";show_initial_login;;
    --no-update) start start;show_initial_login;;
    --update) update_source prepare;;
    "--update --force-restart"|"--force-restart --update") update_source restart;;
    status) status;;
    stop) stop;;
    restart|--force-restart) restart_core;show_initial_login;;
    --install-service) prerequisites build fix;service_install;show_initial_login;;
    "--prepare ai"|"--prepare codex"|"--prepare claude")
        prerequisites ai fix
        ownership=manual
        if managed;then ownership=managed;fi
        /usr/bin/python3 -IB packaging/ai.py "$2" "$ownership";;
    "--prepare vision") prerequisites vision fix;vision_model;;
    "--prepare motion") prerequisites motion fix;;
    "--prepare extensions") prerequisites extensions fix;;
    "--prepare recording") prerequisites recording fix;;
    --uninstall-service) service_remove;;
    --rollback) managed || { log "no managed release";exit 1; };service_privileges;activate rollback;;
    plugins)
        if managed;then bin="$appdir/current/kamirucho";fi
        [[ -x "$bin" ]] || { log "build Core before inspecting plugins";exit 1; }
        "$bin" --inspect-plugins "$workspace/drivers"
        "$bin" --inspect-plugins "$workspace/plugins" "$KAMIRU_STATE/core.sqlite";;
    doctor|"doctor --fix")
        if [[ "$*" == "doctor --fix" ]];then prerequisites build fix;else prerequisites runtime;fi
        for component in rtspsrc rtph264depay h264parse rtph264pay appsink;do
            gst-inspect-1.0 "$component" >/dev/null || { log "missing GStreamer component $component";exit 1; }
        done
        log "media components present"
        openssl x509 -checkend 86400 -in "$KAMIRU_CONFIG/tls.crt" -noout >/dev/null
        log "local certificate valid for at least one day"
        if managed;then compatible_release "$(realpath "$appdir/current")";log "installed release checksums verified";fi
        status;;
    logs|"logs -f") exec 9>&-; if managed;then exec journalctl -u "$unit" -o cat --no-pager -n 60 "${@:2}";fi; tail -n 60 "${@:2}" "$events";;
    *) echo "Usage: ./kamirucho.sh [build|start|status|stop|restart|doctor [--fix]|plugins|--prepare extensions|--prepare ai|--prepare codex|--prepare claude|--prepare motion|--prepare vision|--prepare recording|--verify ARCHIVE|--grant-archive DIR|--install-service|--uninstall-service|--rollback|logs [-f]|--foreground|--no-update|--update [--force-restart]|--force-restart]";exit 2;;
esac
