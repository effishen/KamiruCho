# The source tree is replaceable. A registered service uses installed builds
# under the operator's home, even when the checkout is absent.
select_folders(){
    checkout="$workspace"
    local home="$HOME/.local/share/kamirucho" preferred="$HOME/KamiruChoData"
    host="$home"
    unset KAMIRU_SETUP KAMIRU_SETUP_LAUNCHER KAMIRU_PORTABLE
    if [[ -n "${KAMIRU_STATE:-}" || -n "${KAMIRU_CONFIG:-}" ]];then
        # Explicit low-level overrides retain their original meaning.
        host="$checkout"
    elif [[ -L "$preferred" || -f "$preferred/config/portable.json" ]];then
        workspace=$(realpath -e "$preferred") ||
            { log "data folder unavailable. Reconnect $preferred before starting.";return 1; }
        if [[ -s "$checkout/data/core.sqlite" || -s "$home/data/core.sqlite" ]];then
            log "multiple databases found. Preserve both and check $checkout/data, $home/data and $preferred."
            return 1
        fi
        [[ "$workspace" != "$checkout" && "$workspace" != "$checkout/"* &&
           "$workspace" != "$home" && "$workspace" != "$home/"* ]] ||
            { log "keep $preferred outside the application and runtime folders";return 1; }
        python3 -IB packaging/portable.py restore "$workspace"
        export KAMIRU_PORTABLE=1
    else
        if [[ -e "$home/runtime/portable" || -L "$home/runtime/portable" ]] ||
            { [[ -f "$registration" ]] && grep -Fqx "# KamiruCho workspace $preferred" "$registration"; };then
            log "reconnect $preferred before starting. This host already has a portable installation."
            return 1
        fi
        # An old PID file or empty recording folder can survive Fresh.
        if [[ -s "$home/data/core.sqlite" && -f "$registration" &&
              ! -s "$checkout/data/core.sqlite" && ! -e "$checkout/secrets/vault.key" ]] &&
           grep -Fqx "# KamiruCho workspace $home" "$registration";then
            workspace="$home"
        elif [[ -s "$checkout/data/core.sqlite" || -e "$checkout/secrets/vault.key" ||
              -e "$checkout/runtime/core.pid" || -e "$checkout/releases/current" ||
              -d "$checkout/media/recordings" || -d "$checkout/media/archive" || -d "$checkout/data/recordings" ]] || managed;then
            if [[ -s "$home/data/core.sqlite" ]];then
                log "multiple installations found. Check $home/data and $checkout before starting."
                return 1
            fi
            host="$checkout"
        else
            workspace="$home"
        fi
        if [[ -e "$preferred" && ! -d "$preferred" ]] ||
           [[ -d "$preferred" && -n "$(find "$preferred" -mindepth 1 -maxdepth 1 -print -quit)" ]];then
            log "incomplete data folder at $preferred. Check its files before starting."
            return 1
        fi
        export KAMIRU_SETUP=1
    fi
    runtime="$host/runtime"
    appdir="$host/releases"
    prepared="$runtime/prepared"
}

prepare_handover(){
    local release new probe
    registration_id=$(sha256sum "$registration")
    [[ ! -L "$registration" && "$destination" =~ ^/[a-zA-Z0-9._/-]+$ &&
        "$installed" =~ ^/[a-zA-Z0-9._/-]+$ &&
        "$(systemctl show -p FragmentPath --value "$unit")" == "$registration" ]] &&
        grep -Fqx 'User=kamirucho' "$registration" &&
        grep -Fqx "EnvironmentFile=$settings/service.env" "$registration" &&
        grep -Fqx 'ExecStart=/usr/bin/env /run/kamirucho/releases/current/kamirucho' "$registration" ||
        { log "cannot verify the service paths at $registration";return 1; }
    release=$(realpath -e "$appdir/current")
    [[ "$release" == "$appdir/"* ]] && verify_release "$release" ||
        { log "repair the installed build before moving the data";return 1; }
    candidate="$installed/releases/${release##*/}"
    if [[ "$candidate" != "$release" ]];then
        log "keep the verified release from $release at $candidate"
        mkdir -p "$installed/releases"
        if [[ ! -e "$candidate" && ! -L "$candidate" ]];then
            new=$(mktemp -d "$installed/releases/install.XXXXXXXX")
            cp -R "$release/." "$new/"
            mv -T "$new" "$candidate"
        fi
        [[ ! -L "$candidate" ]] && verify_release "$candidate" || return 1
    fi
    old_bin="$candidate/kamirucho"
    # Check the destination filesystem before taking the service offline.
    local parent="$destination"
    if [[ ! -d "$parent" ]];then parent=$(dirname "$destination");fi
    probe=$(mktemp -d "$parent/.kamirucho-acl.XXXXXXXX")
    if ! setfacl -m u:kamirucho:--- "$probe";then
        rmdir "$probe"
        log "the service needs Linux file ACLs at $destination"
        return 1
    fi
    rmdir "$probe"
    service_privileges
    managed && [[ "$(sha256sum "$registration")" == "$registration_id" ]] ||
        { log "registration changed. Check $registration.";return 1; }
}

apply_data(){
    local destination old_bin="$bin" service=no active=no installed="$HOME/.local/share/kamirucho"
    [[ -n "${KAMIRU_SETUP:-}" && "$KAMIRU_STATE" == "$workspace/data" &&
       "$KAMIRU_CONFIG" == "$workspace/secrets" ]] || { log "no pending data setup";return 1; }
    destination=$(python3 -IB packaging/portable.py plan "$workspace" "$checkout")
    if [[ -n "${KAMIRU_AUTO_MOVE:-}" ]];then
        if managed || ! running || [[ "$pid" != "$KAMIRU_AUTO_MOVE" ]];then
            log "the running instance changed. Run ./kamirucho.sh --apply-data on the server"
            return 1
        fi
    else
        log "ACTION REQUIRED Transfer settings, keys and local media to $destination. Core will restart."
        confirm "Continue?" || { log "transfer deferred";return 1; }
    fi
    if [[ "$host" != "$installed" ]];then
        mkdir -p "$installed/runtime"
        exec 8>>"$installed/runtime/launcher.lock"
        flock -n 8 || { log "installed launcher is busy";return 1; }
    fi
    if managed;then
        [[ -z "${KAMIRU_AUTO_MOVE:-}" ]] || return 1
        service=yes
        prepare_handover
        if systemctl is-active --quiet "$unit";then active=yes;fi
        log "stop $unit and finish local recordings"
        sudo systemctl stop "$unit"
        recovery_check
        if ! restore_operator_access;then
            if [[ "$active" == yes ]];then sudo systemctl start "$unit";fi
            return 1
        fi
    else
        if [[ "$host" == "$checkout" ]];then
            # Keep the working build available when the old checkout is removed.
            local stable="$HOME/.local/share/kamirucho/build"
            [[ -x "$bin" && -s "$KAMIRU_WEB/index.html" && ! -L "$stable" ]] ||
                { log "build and start the application before the transfer";return 1; }
            log "install $bin and $KAMIRU_WEB in $stable"
            mkdir -p "$stable/rust/debug" "$stable/web"
            install -m 0700 "$bin" "$stable/rust/debug/kamirucho"
            cp -R "$KAMIRU_WEB/." "$stable/web/"
        fi
        if running;then active=yes;stop;fi
    fi
    if ! python3 -IB packaging/portable.py move "$workspace" "$checkout" "$old_bin" "$destination";then
        if [[ "$active" == yes ]];then
            log "restore the previous instance"
            if [[ "$service" == yes ]];then sudo systemctl start "$unit";else start start;fi
        fi
        return 1
    fi
    if [[ "$service" == yes ]];then
        log "replace the old registration $registration"
        recovery_check
        # Reuse the exact working build. A data move needs no network or rebuild.
        workspace="$destination"
        host="$installed"
        runtime="$host/runtime"
        appdir="$host/releases"
        prepared="$runtime/prepared"
        export KAMIRU_PORTABLE=1
        unset KAMIRU_CONFIG KAMIRU_STATE KAMIRU_SETUP
        configure_paths
        if [[ -s "$settings/archive" ]];then export KAMIRU_ARCHIVE="$(<"$settings/archive")";fi
        printf '%s\n' "$workspace" > "$runtime/portable"
        grant_release "$candidate"
        register_service "$registration_id"
        return
    fi
    exec 9>&- 8>&-
    unset KAMIRU_CONFIG KAMIRU_STATE KAMIRU_SETUP KAMIRU_SETUP_LAUNCHER KAMIRU_AUTO_MOVE
    if [[ "$host" == "$checkout" ]];then
        unset CARGO_TARGET_DIR CARGO_HOME COREPACK_HOME npm_config_cache
    fi
    exec ./kamirucho.sh start
}
