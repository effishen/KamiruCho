# Sourced by kamirucho.sh. Inspect the registration before creating any
# workspace files. A stopped service with an intact installation is healthy.
recovery=
missing=
registration_id=

service_incomplete(){
    local file
    missing=
    for file in "$settings/service.env" "$settings/address" "$appdir/current/kamirucho" \
        "$appdir/current/web/index.html" "$appdir/current/SHA256SUMS" \
        "$workspace/data/core.sqlite" "$workspace/secrets"/{admin.hash,vault.key,tls.key,tls.crt};do
        if [[ ! -f "$file" || ! -s "$file" ]];then missing=$file;return 0;fi
    done
    return 1
}

# Check the unit again under the launcher lock and before any privileged
# change. A working instance, a different checkout and an unknown state
# must never be treated as an abandoned registration.
recovery_check(){
    local fragment state pid substate
    if ! managed || [[ -L "$registration" ]] ||
        ! grep -Fqx 'User=kamirucho' "$registration" ||
        ! grep -Fqx "EnvironmentFile=$settings/service.env" "$registration" ||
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
    # Restart=on-failure can leave an incomplete unit waiting for another try.
    if [[ "$pid" == 0 && "$state" == activating && "$substate" == auto-restart ]];then return 0;fi
    if [[ "$pid" != 0 || ( "$state" != inactive && "$state" != failed ) ]];then
        log "$unit is $state. Check systemctl status $unit and stop it before recovery."
        return 1
    fi
}

fresh_workspace(){
    local dir entry
    if [[ -e "$settings/archive" || -L "$settings/archive" ]];then
        log "existing archive setting at $settings/archive. Use Repair or an empty workspace."
        return 1
    fi
    for dir in "$KAMIRU_STATE" "$KAMIRU_CONFIG" "$certs" "$appdir" "$KAMIRU_RECORDINGS" "$KAMIRU_ARCHIVE_ROOT";do
        if [[ -L "$dir" || ( -e "$dir" && ! -d "$dir" ) ]];then
            log "unexpected path $dir. Fresh installation cancelled."
            return 1
        fi
        [[ -d "$dir" ]] || continue
        # A failed first launch can leave just the link to a future certificate.
        if [[ "$dir" == "$KAMIRU_CONFIG" && -L "$dir/tls.crt" && ! -e "$dir/tls.crt" &&
            "$(readlink "$dir/tls.crt")" == ../certificates/tls.crt ]];then
            entry=$(find "$dir" -mindepth 1 -maxdepth 1 ! -name tls.crt -print -quit) || return 1
        else
            entry=$(find "$dir" -mindepth 1 -maxdepth 1 -print -quit) || return 1
        fi
        if [[ -n "$entry" ]];then
            log "existing files in $dir. Use Repair or an empty workspace. No files removed."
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

choose_recovery(){
    local key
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
            while :;do
                log "[R] Repair service using existing accounts and camera settings"
                log "[C] Clean up only the service registration"
                log "[F] Fresh installation in an empty workspace and start at boot"
                log "[Q] Quit without changes"
                log "ACTION REQUIRED Choose R, C, F or Q. Press Enter to quit."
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
    local path
    for path in "$runtime" "$settings" "$workspace/media" "$appdir" "$workspace/data" "$workspace/secrets" "$certs";do
        if [[ -L "$path" || ( -e "$path" && ! -d "$path" ) ]];then
            log "expected a real directory at $path. Recovery cancelled."
            return 1
        fi
    done
    for path in "$runtime/launcher.lock" "$settings/address" "$settings/service.env" "$settings/$unit";do
        if [[ -L "$path" || ( -e "$path" && ! -f "$path" ) ]];then
            log "unexpected file at $path. Recovery cancelled."
            return 1
        fi
    done
    recovery_check
    if [[ "$recovery" != cleanup ]];then
        [[ "$KAMIRU_STATE" == "$workspace/data" && "$KAMIRU_CONFIG" == "$workspace/secrets" ]] ||
            { log "service recovery needs the default data and secrets paths in $workspace";return 1; }
        if [[ "$recovery" == fresh ]];then
            fresh_workspace
        elif [[ ! -s "$KAMIRU_STATE/core.sqlite" ]];then
            log "cannot repair without $KAMIRU_STATE/core.sqlite. Choose F for an empty checkout."
            return 1
        fi
        recovery_address "${1:-}"
    fi
}

remove_registration(){
    log "check sudo access to manage $registration"
    service_privileges
    recovery_check
    service_incomplete || { log "installation changed. Run $0 status again."; return 1; }
    log "disable $unit and remove $registration"
    sudo systemctl disable --now "$unit" || { log "cannot disable $unit. Check systemctl status $unit";return 1; }
    [[ ! -L "$registration" && "$(sha256sum "$registration")" == "$registration_id" ]] ||
        { log "registration changed. Check $registration before continuing.";return 1; }
    sudo unlink "$registration"
    sudo systemctl daemon-reload
    log "removed $registration. Workspace files preserved."
}

# Keep the existing unit and state. Only restore generated files. Never
# regenerate a key or an account to make a damaged installation start.
repair_service(){
    local file current= rebuilt=no
    for file in "$KAMIRU_STATE/core.sqlite" "$KAMIRU_CONFIG"/{admin.hash,vault.key,tls.key,tls.crt};do
        if [[ ! -f "$file" || ! -s "$file" ]];then
            log "cannot repair without $file. Restore it from a backup."
            return 1
        fi
    done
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
    recovery_check
    log "stop pending restarts for $unit"
    sudo systemctl stop "$unit"
    recovery_check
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
