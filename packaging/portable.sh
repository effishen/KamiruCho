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
    elif [[ -f "$preferred/config/data.pending" && ! -L "$preferred/config" &&
            ! -L "$preferred/config/data.pending" && -O "$preferred/config/data.pending" ]];then
        [[ ! -s "$checkout/data/core.sqlite" && ! -s "$home/data/core.sqlite" ]] ||
            { log "multiple databases found. Keep both and check $preferred.";return 1; }
        workspace="$preferred"
        export KAMIRU_SETUP=1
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
        elif [[ -s "$home/data/core.sqlite" || -e "$home/secrets/vault.key" ||
                -f "$home/runtime/core.pid" || -e "$home/releases/current" ||
                -d "$home/media/recordings" || -d "$home/media/archive" ||
                ( -f "$registration" && $(grep -Fxc "# KamiruCho workspace $home" "$registration") == 1 ) ]];then
            workspace="$home"
        else
            workspace="$preferred"
        fi
        if [[ -e "$preferred" && ! -d "$preferred" ]] ||
           [[ -d "$preferred" && -n "$(find "$preferred" -mindepth 1 -maxdepth 1 -print -quit)" ]];then
            log "incomplete data folder at $preferred. Check its files before starting."
            return 1
        fi
        export KAMIRU_SETUP=1
    fi
    runtime="$host/runtime"
    appdir="$workspace/releases"
    # Older portable installations still bind the program from the local cache.
    if [[ "$workspace" != "$host" && -n "${KAMIRU_PORTABLE:-}" ]] &&
       { { managed && grep -Fqx "BindReadOnlyPaths=$host/releases:/run/kamirucho/releases" "$registration"; } ||
         { ! managed && [[ ! -e "$appdir/current" && -e "$host/releases/current" ]]; }; };then
        appdir="$host/releases"
    fi
    [[ ! -L "$appdir" ]] || { log "check the releases folder at $appdir";return 1; }
    prepared="$runtime/prepared"
}

# Run before the launcher creates any paths. This is an explicit local
# alternative to the browser request, never an automatic first-run migration.
review_default_move(){
    [[ "$EUID" != 0 && -z "${KAMIRU_AUTO_MOVE:-}" && -t 0 ]] ||
        { log "Run ./kamirucho.sh --move-data as the regular operator in a terminal.";return 1; }
    [[ -n "${KAMIRU_SETUP:-}${KAMIRU_PORTABLE:-}" && -s "$workspace/data/core.sqlite" ]] ||
        { log "No movable installation at $workspace. Check the data path and any overrides.";return 1; }
    if [[ -n "${KAMIRU_PORTABLE:-}" ]];then
        [[ "$appdir" != "$workspace/releases" || ( ! -e "$appdir/current" && -x "$host/build/rust/debug/kamirucho" ) ]] ||
            { log "Data and program already use $workspace. No move needed.";return 1; }
        move_destination="$workspace"
        log "MOVE The installed program to $workspace/releases. Keep the existing data at $workspace."
    else
        move_destination=$(python3 -IB packaging/portable.py plan-default "$workspace" "$checkout")
        log "MOVE Settings, accounts, keys, plugins, models and local recordings from $workspace to $move_destination."
        log "MOVE Installed program from $appdir to $move_destination/releases."
    fi
    move_identity=$(stat -c '%d:%i' "$workspace/data/core.sqlite")
    log "KEEP External archives on their disks. Keep temporary build files and logs in $HOME/.local/share/kamirucho."
    log "VERIFY Check the database, keys and transferred files before removing the originals."
    if [[ -e "$registration" || -L "$registration" ]];then
        registration_id=$(sha256sum "$registration")
        recovery_check inspect
        confirmed_instance="$recovery_instance"
        [[ "$confirmed_instance" != retry ]] ||
            { log "Repair the restarting service before moving the data.";return 1; }
        log "UPDATE $registration using sudo. Keep the current start-at-boot setting."
        if legacy_service;then
            log "NOTICE The replacement service will run as $(id -un) and can update the KamiruCho checkout."
        fi
    fi
    log "NOTICE A running app will restart. Viewing and recording will pause. A stopped app will stay stopped."
    log "ACTION REQUIRED Move the data to $move_destination? Type y to continue or press Enter to cancel."
    local answer
    if ! read -r answer || [[ "$answer" != y && "$answer" != Y ]];then
        log "CANCEL Data and service unchanged."
        exit 0
    fi
}

prepare_handover(){
    local release probe
    if [[ -z "$registration_id" ]];then registration_id=$(sha256sum "$registration");fi
    [[ ! -L "$registration" && "$destination" =~ ^/[a-zA-Z0-9._/-]+$ &&
        "$installed" =~ ^/[a-zA-Z0-9._/-]+$ &&
        "$(systemctl show -p FragmentPath --value "$unit")" == "$registration" ]] &&
        service_identity &&
        grep -Fqx "EnvironmentFile=$settings/service.env" "$registration" &&
        grep -Fqx 'ExecStart=/usr/bin/env /run/kamirucho/releases/current/kamirucho' "$registration" ||
        { log "cannot verify the service paths at $registration";return 1; }
    release=$(realpath -e "$appdir/current")
    [[ "$release" == "$appdir/"* ]] && verify_release "$release" ||
        { log "repair the installed build before moving the data";return 1; }
    candidate="$release"
    old_bin="$candidate/kamirucho"
    # Check the destination filesystem before taking the service offline.
    local parent="$destination"
    if [[ ! -d "$parent" ]];then parent=$(dirname "$destination");fi
    probe=$(mktemp -d "$parent/.kamirucho-acl.XXXXXXXX")
    if ! user_service && ! setfacl -m u:kamirucho:--- "$probe";then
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
    local method=move
    [[ -n "${KAMIRU_SETUP:-}${KAMIRU_PORTABLE:-}" && "$KAMIRU_STATE" == "$workspace/data" &&
       "$KAMIRU_CONFIG" == "$workspace/secrets" ]] || { log "no pending data setup";return 1; }
    if [[ "${1:-}" == default ]];then
        method=move-default
        if [[ -n "${KAMIRU_PORTABLE:-}" ]];then
            destination="$workspace"
            method=move-program
        else
            destination=$(python3 -IB packaging/portable.py plan-default "$workspace" "$checkout")
        fi
        [[ "$destination" == "$move_destination" && "$(stat -c '%d:%i' "$workspace/data/core.sqlite")" == "$move_identity" ]] ||
            { log "Data changed during review. Run the launcher again.";return 1; }
        if [[ -n "$registration_id" ]];then
            recovery_check confirmed
        elif [[ -e "$registration" || -L "$registration" || ! -x "$bin" || ! -s "$KAMIRU_WEB/index.html" ]];then
            log "Check the service and installed build at $bin before moving data."
            return 1
        fi
    else
        [[ -n "${KAMIRU_SETUP:-}" ]] || { log "no pending data setup";return 1; }
        destination=$(python3 -IB packaging/portable.py plan "$workspace" "$checkout")
    fi
    if [[ -n "${KAMIRU_AUTO_MOVE:-}" ]];then
        if managed || ! running || [[ "$pid" != "$KAMIRU_AUTO_MOVE" ]];then
            log "the running instance changed. Run ./kamirucho.sh --apply-data on the server"
            return 1
        fi
    elif [[ "$method" == move ]];then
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
        if [[ "$method" != move ]];then recovery_check confirmed;fi
        if systemctl is-active --quiet "$unit";then active=yes;fi
        log "stop $unit and finish local recordings"
        sudo systemctl stop "$unit"
        recovery_check
        if ! restore_operator_access;then
            if [[ "$active" == yes ]];then sudo systemctl start "$unit";fi
            return 1
        fi
    else
        if [[ ! -e "$appdir/current" ]];then keep_manual_build;fi
        if running;then active=yes;stop;fi
    fi
    if ! python3 -IB packaging/portable.py "$method" "$workspace" "$checkout" "$old_bin" "$destination" "$appdir";then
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
        appdir="$workspace/releases"
        candidate="$appdir/${candidate##*/}"
        verify_release "$candidate" || { log "check the installed release at $candidate";return 1; }
        prepared="$runtime/prepared"
        export KAMIRU_PORTABLE=1
        unset KAMIRU_CONFIG KAMIRU_STATE KAMIRU_SETUP
        configure_paths
        if [[ -s "$settings/archive" ]];then export KAMIRU_ARCHIVE="$(<"$settings/archive")";fi
        printf '%s\n' "$workspace" > "$runtime/portable"
        grant_release "$candidate"
        if [[ "$method" == move ]];then active=yes;fi
        register_service "$registration_id" "$active"
        return
    fi
    if [[ "$method" != move && "$active" == no ]];then
        printf '%s\n' "$destination" > "$installed/runtime/portable"
        log "KEEP KamiruCho stopped. Start it from the launcher when ready."
        return
    fi
    exec 9>&- 8>&-
    unset KAMIRU_CONFIG KAMIRU_STATE KAMIRU_SETUP KAMIRU_SETUP_LAUNCHER KAMIRU_AUTO_MOVE
    if [[ "$host" == "$checkout" ]];then
        unset CARGO_TARGET_DIR CARGO_HOME COREPACK_HOME npm_config_cache
    fi
    exec ./kamirucho.sh start
}
