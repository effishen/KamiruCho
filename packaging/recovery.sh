# Sourced by kamirucho.sh. Inspect the registration before creating any
# workspace files. A stopped service with an intact installation is healthy.
recovery=
missing=
registration_id=
recovery_root=
recovery_instance=
confirmed_instance=

service_incomplete(){
    # Fresh may be preparing a replacement outside the legacy checkout.
    local file
    if [[ -n "$recovery_root" ]];then
        local workspace="$recovery_root" settings="$recovery_root/config" appdir="$recovery_root/releases"
    fi
    missing=
    for file in "$settings/service.env" "$settings/address" "$appdir/current/kamirucho" \
        "$appdir/current/web/index.html" "$appdir/current/SHA256SUMS" \
        "$workspace/data/core.sqlite" "$workspace/secrets"/{admin.hash,vault.key,tls.key,tls.crt};do
        if [[ ! -f "$file" || ! -s "$file" ]];then missing=$file;return 0;fi
    done
    return 1
}

# Inspect the exact unit systemd loaded. The default check requires a stopped
# service. Only the recovery menu can authorize a particular live invocation.
recovery_check(){
    local fragment state pid substate invocation
    local workspace="${recovery_root:-$workspace}"
    recovery_instance=
    if ! managed || [[ -L "$registration" ]] ||
        ! grep -Fqx 'User=kamirucho' "$registration" ||
        ! grep -Fqx "EnvironmentFile=$workspace/config/service.env" "$registration" ||
        ! grep -Fqx 'ExecStart=/usr/bin/env /run/kamirucho/releases/current/kamirucho' "$registration" ||
        [[ "$(sha256sum "$registration")" != "$registration_id" ]];then
        log "cannot verify the registration for $workspace at $registration"
        return 1
    fi
    if ! fragment=$(systemctl show -p FragmentPath --value "$unit") ||
       ! state=$(systemctl show -p ActiveState --value "$unit") ||
       ! pid=$(systemctl show -p MainPID --value "$unit") ||
       ! substate=$(systemctl show -p SubState --value "$unit") || [[ "$fragment" != "$registration" ]];then
        log "cannot verify $registration with systemd. Check systemctl status $unit"
        return 1
    fi
    if [[ "$pid" == 0 && ( "$state" == inactive || "$state" == failed ) ]];then return 0;fi
    if [[ "$pid" == 0 && "$state" == activating && "$substate" == auto-restart && "${1:-}" != stopped ]];then
        recovery_instance=retry
        return 0
    fi
    if [[ "$state" == active && "$substate" == running && "$pid" =~ ^[1-9][0-9]*$ ]] &&
        invocation=$(systemctl show -p InvocationID --value "$unit") &&
        [[ "$invocation" =~ ^[[:xdigit:]]{32}$ ]];then
        recovery_instance="$pid:$invocation"
        case "${1:-}" in
            inspect) log "$unit is running with PID=$pid";return 0;;
            confirmed) if [[ "$recovery_instance" == "$confirmed_instance" ]];then return 0;fi;;
        esac
    fi
    log "cannot verify a safe stop for $unit (state=$state, PID=$pid). Run $0 again to check the service."
    return 1
}

confirm_recovery_stop(){
    local answer
    [[ -n "$recovery_instance" && "$recovery_instance" != retry ]] || return 0
    if [[ ! -t 0 ]];then
        log "$unit is running. Run $0 in a terminal to review the stop. No service changes made."
        return 1
    fi
    log "Stopping the service disconnects viewers and interrupts recording."
    if [[ "$recovery" == fresh ]];then
        log "Fresh creates new accounts and keys. If you need data from the old process, cancel now."
    fi
    log "ACTION REQUIRED Stop $unit (PID=${recovery_instance%%:*}) and continue with $recovery? Type y to continue or press Enter to cancel."
    if ! read -r answer || [[ "$answer" != y && "$answer" != Y ]];then
        log "recovery cancelled. The service is still running."
        exit 0
    fi
    confirmed_instance=$recovery_instance
}

# Call under the launcher lock, after checking the data and any replacement
# build. Approval for one process must never stop a replacement process.
stop_for_recovery(){
    recovery_check confirmed
    if [[ -n "$recovery_instance" || "$recovery" == repair ]];then
        log "stop $unit for $recovery and wait for shutdown"
        sudo systemctl stop "$unit" || { log "could not stop $unit. Registration preserved.";return 1; }
        recovery_check stopped
    fi
}

empty_installation(){
    local root=$1 dir entry
    if [[ -e "$root/config/archive" || -L "$root/config/archive" ]];then
        log "existing archive setting at $root/config/archive. Use Repair or an empty workspace."
        return 1
    fi
    for dir in "$root"/{data,secrets,certificates,releases,media/recordings,media/archive};do
        if [[ -L "$dir" || ( -e "$dir" && ! -d "$dir" ) ]];then
            log "unexpected path $dir. Fresh installation cancelled."
            return 1
        fi
        [[ -d "$dir" ]] || continue
        # A failed first launch can leave just the link to a future certificate.
        if [[ "$dir" == "$root/secrets" && -L "$dir/tls.crt" && ! -e "$dir/tls.crt" &&
            "$(readlink "$dir/tls.crt")" == ../certificates/tls.crt ]];then
            entry=$(find "$dir" -mindepth 1 -maxdepth 1 ! -name tls.crt -print -quit) || return 1
        else
            entry=$(find "$dir" -mindepth 1 -maxdepth 1 -print -quit) || return 1
        fi
        if [[ -n "$entry" ]];then
            log "Fresh unavailable. Existing files in $dir will be kept."
            return 1
        fi
    done
}

fresh_workspace(){
    local original="${recovery_root:-$workspace}" installed="$HOME/.local/share/kamirucho"
    empty_installation "$original" || return 1
    if [[ "$original" != "$installed" ]];then empty_installation "$installed" || return 1;fi
    if [[ -e "$installed/runtime/portable" || -L "$HOME/KamiruChoData" ||
        ( -d "$HOME/KamiruChoData" && -n "$(find "$HOME/KamiruChoData" -mindepth 1 -maxdepth 1 -print -quit)" ) ]];then
        log "portable data found. Run $0 again to check $HOME/KamiruChoData."
        return 1
    fi
}

repair_files(){
    local file
    for file in "$KAMIRU_STATE/core.sqlite" "$KAMIRU_CONFIG"/{admin.hash,vault.key,tls.key} "$certs/tls.crt";do
        if [[ ! -f "$file" || ! -s "$file" ]];then
            log "Repair unavailable. Missing or empty file $file."
            return 1
        fi
    done
}

recovery_address(){
    local addr=${KAMIRU_ADDR:-} answer
    if [[ "$recovery" == repair && -s "$settings/service.env" ]];then
        # Keep systemd's existing address if only the operator file is missing.
        addr=$(sed -n 's/^KAMIRU_ADDR=//p' "$settings/service.env")
    elif [[ -s "$settings/address" && ( -z "$addr" || "$recovery" == repair ) ]];then
        addr=$(<"$settings/address")
    fi
    if [[ "$recovery" == fresh && -t 0 && "$1" != --fresh-service ]];then
        if [[ ! "$addr" =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}:[0-9]{1,5}$ ]];then addr=;fi
        log "ACTION REQUIRED Enter a private IPv4 address and port or press Enter for ${addr:-127.0.0.1:8443}."
        read -r answer || exit 0
        addr=${answer:-${addr:-127.0.0.1:8443}}
    elif [[ "$recovery" == fresh ]];then
        addr=${addr:-127.0.0.1:8443}
    fi
    if ! python3 -IB - "$addr" <<'PY'
from ipaddress import IPv4Address, IPv4Network
import sys
try:
    host, port = sys.argv[1].split(":")
    ip = IPv4Address(host)
    if (port.isascii() and port.isdecimal() and 1 <= int(port) <= 65535 and
            any(ip in IPv4Network(net) for net in ("127.0.0.0/8", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"))):
        sys.exit(0)
except ValueError:
    pass
sys.exit(1)
PY
    then
        log "set KAMIRU_ADDR to a private IPv4 address and port, then run the launcher again"
        return 1
    fi
    export KAMIRU_ADDR="$addr"
}

recovery_paths(){
    local root=$1 path
    for path in "$root" "$root"/{runtime,config,media,releases,data,secrets,certificates};do
        if [[ -L "$path" || ( -e "$path" && ! -d "$path" ) ]];then
            log "expected a real directory at $path. Recovery cancelled."
            return 1
        fi
    done
    for path in "$root/runtime/launcher.lock" "$root/config"/{address,service.env,"$unit"};do
        if [[ -L "$path" || ( -e "$path" && ! -f "$path" ) ]];then
            log "unexpected file at $path. Recovery cancelled."
            return 1
        fi
    done
}

choose_recovery(){
    local key repair_available=yes fresh_available=yes
    if ! managed || ! service_incomplete;then
        case "$*" in
            --repair-service|--fresh-service)
                log "no incomplete service registered to $workspace. Use $0 status or $0 start."
                exit 1;;
        esac
        return 0
    fi
    registration_id=$(sha256sum "$registration")
    log "existing $unit registration at $registration"
    log "installation file missing or empty $missing"
    recovery_paths "$workspace"
    if [[ "$host" != "$workspace" ]];then recovery_paths "$host";fi
    recovery_check inspect
    case "$*" in
        --uninstall-service) recovery=cleanup;;
        --repair-service) recovery=repair;;
        --fresh-service) recovery=fresh;;
        status|doctor|"doctor --fix")
            log "run $0 in a terminal for service recovery"
            exit 1;;
        *)
            if [[ ! -t 0 ]];then
                log "run $0 in a terminal for recovery. No service changes made."
                exit 1
            fi
            if ! repair_files;then repair_available=no;fi
            if ! fresh_workspace;then fresh_available=no;fi
            while :;do
                if [[ "$repair_available" == yes ]];then log "[R] Repair service using existing accounts and camera settings";fi
                log "[C] Clean up only the service registration"
                if [[ "$fresh_available" == yes ]];then log "[F] Fresh installation in an empty workspace and start at boot";fi
                log "[Q] Quit without changes"
                log "ACTION REQUIRED Choose an available action. Press Enter to quit."
                read -r key || exit 0
                case "$key" in
                    r|R) recovery=repair;break;;
                    c|C) recovery=cleanup;break;;
                    f|F) recovery=fresh;break;;
                    q|Q|"") exit 0;;
                    *) log "unknown option";;
                esac
            done;;
    esac
    if [[ "$recovery" != cleanup ]];then
        [[ "$KAMIRU_STATE" == "$workspace/data" && "$KAMIRU_CONFIG" == "$workspace/secrets" ]] ||
            { log "service recovery needs the default data and secrets paths in $workspace";return 1; }
        if [[ "$recovery" == fresh ]];then
            recovery_paths "$HOME/.local/share/kamirucho"
            fresh_workspace
        else
            repair_files
        fi
    fi
    confirm_recovery_stop
    if [[ "$recovery" != cleanup ]];then recovery_address "${1:-}";fi
}

# Keep the old unit identity for verification until removal. The fresh build
# and initial state belong to the same home as an ordinary new installation.
prepare_fresh_home(){
    local installed="$HOME/.local/share/kamirucho"
    if [[ "$workspace" == "$installed" ]];then return 0;fi
    recovery_root="$workspace"
    if [[ -d "$runtime" ]];then
        exec 8>>"$runtime/launcher.lock"
        flock -n 8 || { log "another launcher is busy";return 1; }
    fi
    log "prepare the replacement under $installed"
    workspace="$installed"
    host="$installed"
    runtime="$host/runtime"
    appdir="$host/releases"
    prepared="$runtime/prepared"
    unset KAMIRU_STATE KAMIRU_CONFIG
    configure_paths
}

remove_registration(){
    log "check sudo access to manage $registration"
    service_privileges
    service_incomplete || { log "installation changed. Run $0 status again."; return 1; }
    if [[ "$recovery" == fresh ]];then fresh_workspace;fi
    stop_for_recovery
    if [[ "$recovery" == fresh ]];then fresh_workspace;fi
    service_incomplete || { log "installation changed. Run $0 status again."; return 1; }
    log "disable $unit and remove $registration"
    # Do not use --now here. A different process may have started since the stop.
    recovery_check stopped
    sudo systemctl disable "$unit" || { log "cannot disable $unit. Check systemctl status $unit";return 1; }
    recovery_check stopped
    sudo unlink "$registration"
    sudo systemctl daemon-reload
    log "removed $registration. Workspace files preserved."
}

# Keep the existing unit and state. Only restore generated files. Never
# regenerate a key or an account to make a damaged installation start.
repair_service(){
    local current= rebuilt=no
    repair_files
    if [[ -L "$appdir/current" ]];then
        current=$(readlink "$appdir/current")
        [[ "$current" =~ ^[a-f0-9]{64}$ && ! -L "$appdir/$current" ]] ||
            { log "unexpected release link at $appdir/current";return 1; }
    elif [[ -e "$appdir/current" ]];then
        log "expected a release link at $appdir/current"
        return 1
    fi
    if [[ -n "$current" && -s "$appdir/$current/kamirucho" && -s "$appdir/$current/web/index.html" &&
          -s "$appdir/$current/SHA256SUMS" ]];then
        candidate="$appdir/$current"
    else
        prerequisites build fix
        prepare_service
        stage_release
        rebuilt=yes
    fi
    log "verify $candidate against $KAMIRU_STATE/core.sqlite"
    compatible_release "$candidate"
    log "check sudo access to manage $registration"
    service_privileges
    repair_files
    stop_for_recovery
    if [[ "$rebuilt" == yes ]];then
        log "link $appdir/current to $candidate"
        link_release "$candidate" current
        : > "$prepared"
    fi
    log "write the current service address to $address"
    printf '%s\n' "$KAMIRU_ADDR" > "$address"
    if [[ ! -s "$settings/service.env" ]];then
        log "restore $settings/service.env"
        printf 'KAMIRU_ADDR=%s\n' "$KAMIRU_ADDR" > "$settings/service.env"
    fi
    log "enable $unit and wait for HTTPS"
    sudo systemctl daemon-reload
    sudo systemctl enable --now "$unit"
    service_ready || { log "service did not become ready. Check systemctl status $unit";return 1; }
    service_status
}
