# Loaded by kamirucho.sh. Run builds as the operator. Only installation and
# system management commands use sudo. Do not run a checkout build as root.
unit=kamirucho.service
registration=/etc/systemd/system/$unit
managed(){
    [[ -f "$registration" ]] && grep -Fqx "# KamiruCho workspace $workspace" "$registration"
}
user_service(){
    [[ -f "$registration" && ! -L "$registration" ]] &&
        grep -Fqx "# KamiruCho operator $(id -un)" "$registration" &&
        grep -Fqx "User=$(id -un)" "$registration"
}
service_identity(){
    user_service || grep -Fqx 'User=kamirucho' "$registration"
}
legacy_service(){
    managed && ! user_service && grep -Fqx 'User=kamirucho' "$registration"
}

# Only a web activation sets this form of the launcher's existing prepared
# marker. systemd calls these hooks as the installer account, never as root.
web_handover(){
    [[ "$EUID" != 0 && "${KAMIRU_SERVICE:-}" == operator ]] || return 1
    local appdir=${KAMIRU_UPDATE_RELEASES:?} prepared=${KAMIRU_UPDATE_HOST:?}/runtime/prepared
    local tag old new before extra expected current attempt url="https://${KAMIRU_ADDR:?}"
    [[ ! -L "$prepared" && -O "$prepared" && -s "$prepared" ]] || return 1
    read -r tag old new before extra < "$prepared"
    [[ "$tag" == web && "$old" =~ ^[0-9a-f]{64}$ && "$new" =~ ^[0-9a-f]{64}$ &&
       "$before" =~ ^([0-9]+|unknown)$ && -z "$extra" ]] || return 1
    current=$(readlink "$appdir/current")
    if [[ "$current" == "$old" ]];then
        printf '%s\n' "$new" > "$prepared"
        return
    fi
    [[ "$current" == "$new" ]] || return 1
    if [[ "$1" == --web-recover ]];then
        # A planned handover exits successfully with code 75. Only undo a
        # failed startup, never an operator stop or an unrelated release.
        if [[ "${SERVICE_RESULT:-}" == success || "${EXIT_STATUS:-}" == 75 ]];then return 0;fi
        log "ERROR Startup failed. Check the previous release at $appdir/$old."
        [[ ! -L "$appdir/$old" ]] || return 1
        compatible_release "$appdir/$old"
        link_release "$appdir/$old" current
        printf '%s\n' "$new" > "$prepared"
        log "RESTORE $appdir/$old for the next start."
        return
    fi
    [[ ! -L "$appdir/$new" ]] && verify_release "$appdir/$new" || return 1
    expected=$(<"$appdir/$new/VERSION")
    log "CHECK HTTPS for KamiruCho $expected."
    for attempt in {1..60};do
        if [[ "$(ready)" == "$expected" ]] && web_request "$url/" -o /dev/null;then
            : > "$prepared"
            log "VERIFY KamiruCho $expected is ready."
            python3 -IB packaging/runtime.py confirm "$before" ||
                log "NOTICE Check recent saves in Recordings. Keep the healthy server running."
            return 0
        fi
        sleep .25
    done
    log "ERROR KamiruCho $expected did not become ready."
    return 1
}

render_operator_unit(){
    local path account
    account=$(id -un)
    [[ "$EUID" -ne 0 && "$account" =~ ^[a-z_][a-z0-9_-]*$ && "$account" != kamirucho ]] || return 1
    for path in "$HOME" "$workspace" "$appdir" "$host" "$PWD";do
        [[ "$path" =~ ^/[a-zA-Z0-9._/-]+$ && "$path" != / && "$(realpath -e "$path")" == "$path" ]] ||
            { log "ERROR Check the service path at $path.";return 1; }
    done
    [[ -O "$PWD" && -O "$PWD/kamirucho.sh" && -O "$workspace" && ! -L "$settings/$unit" &&
       ! -L "$settings" && "$workspace" != "$HOME" && "$PWD" != "$HOME" ]] || return 1
    log "WRITE $settings/$unit for $account. Keep one service at $registration."
    sed "s|@RELEASES@|$appdir|g;s|@ROOT@|$workspace|g;s|@HOST@|$host|g;s|@HOME@|$HOME|g;s|@CODE@|$PWD|g;s|@USER@|$account|g" "packaging/$unit" > "$settings/$unit"
    if [[ -n "${KAMIRU_PORTABLE:-}" ]];then
        printf '\n[Service]\nEnvironment=KAMIRU_PORTABLE=1\n' >> "$settings/$unit"
    fi
    if [[ -n "${KAMIRU_ARCHIVE:-}" ]];then
        [[ "$KAMIRU_ARCHIVE" =~ ^/[a-zA-Z0-9._/-]+$ && -w "$KAMIRU_ARCHIVE" ]] ||
            { log "ERROR Check access to your external archive before switching accounts.";return 1; }
        printf '\n[Service]\nEnvironment=KAMIRU_ARCHIVE=/run/kamirucho/archive\nBindPaths=-%s:/run/kamirucho/archive\n' "$KAMIRU_ARCHIVE" >> "$settings/$unit"
    fi
    systemd-analyze verify "$settings/$unit"
}

switch_account(){
    local original active=no planned
    managed && service_identity && [[ ! -L "$registration" && ! -L "$settings/service.env" &&
      "$KAMIRU_STATE" == "$workspace/data" && "$KAMIRU_CONFIG" == "$workspace/secrets" ]] ||
      { log "ERROR No matching KamiruCho service. Check $registration.";return 1; }
    if user_service && grep -Fxq "Environment=KAMIRU_UPDATE_LAUNCHER=$PWD/kamirucho.sh" "$registration";then
        log "KEEP $unit already runs as $(id -un)."
        return 0
    fi
    registration_id=$(sha256sum "$registration")
    recovery_check inspect
    [[ "$recovery_instance" != retry && ! -L "$appdir" && -L "$appdir/current" ]] ||
        { log "ERROR Repair the installation before changing the account.";return 1; }
    confirmed_instance="$recovery_instance"
    if [[ -n "$confirmed_instance" ]];then active=yes;fi
    planned=$(realpath -e "$appdir/current")
    [[ "${planned%/*}" == "$appdir" ]] && verify_release "$planned" || return 1
    log "PLAN Run $unit as $(id -un) using $PWD/kamirucho.sh for web updates."
    log "KEEP Existing data at $workspace, the start-at-boot setting and the old Linux account."
    log "NOTICE Core will have access to the KamiruCho source and builds. Other home folders stay hidden."
    if [[ "$active" == yes ]];then log "NOTICE Viewing and recording will pause during the restart.";fi
    log "ACTION REQUIRED Type y to change $registration. Press Enter to cancel."
    confirm "Apply the account change?" || { log "CANCEL Service unchanged.";return 0; }
    service_privileges
    render_operator_unit
    original=$(<"$registration")
    recovery_check confirmed
    if [[ "$active" == yes ]];then sudo systemctl stop "$unit";fi
    if ! recovery_check stopped || ! restore_operator_access || ! compatible_release "$planned" ||
       [[ "$(realpath -e "$appdir/current")" != "$planned" ]];then
        log "ERROR Preflight failed. Keep the existing registration."
        if [[ "$active" == yes ]];then sudo systemctl start "$unit";fi
        return 1
    fi
    if sudo install -o root -g root -m 0644 "$settings/$unit" "$registration" &&
       sudo systemctl daemon-reload && user_service &&
       { [[ "$active" == no ]] || { sudo systemctl start "$unit" && service_ready; }; };then
        log "VERIFY $unit now runs as $(id -un). Previous running and boot settings preserved."
        if [[ "$active" == yes ]];then service_status;fi
        return 0
    fi
    log "ERROR Account change failed. Restore the previous registration at $registration."
    sudo systemctl stop "$unit"
    printf '%s\n' "$original" | sudo install -o root -g root -m 0644 /dev/stdin "$registration"
    sudo systemctl daemon-reload
    if [[ "$active" == yes ]];then sudo systemctl start "$unit";service_ready;fi
    return 1
}
service_privileges(){
    [[ "$EUID" != 0 ]] || { log "run the launcher as the regular operator"; return 1; }
    sudo -v
}
service_ready(){
    local attempt expected=""
    if [[ -f "$appdir/current/VERSION" ]];then expected=$(<"$appdir/current/VERSION");fi
    for attempt in {1..80}; do
        if systemctl is-active --quiet "$unit" && running_version=$(ready) && [[ -z "$expected" || "$running_version" == "$expected" ]] &&
           web_request "$url/" -o /dev/null; then
            return 0
        fi
        sleep .2
    done
    return 1
}
activity(){
    if [[ -S "$KAMIRU_STATE/launcher.sock" ]];then
        python3 -IB packaging/runtime.py activity || log "activity unavailable"
    fi
}
compatible_release(){
    local dir=$1
    verify_release "$dir" || { log "candidate failed integrity check";return 1; }
    if [[ -s "$dir/VERSION" ]];then
        [[ "$("$dir/kamirucho" --version)" == "$(<"$dir/VERSION")" ]] || return 1
        local extensions camera windows
        windows=$(python3 -IB packaging/runtime.py windows) || return 1
        if [[ "$windows" == required && "$("$dir/kamirucho" --window-layout-api)" != 1 ]];then
            log "candidate cannot restore saved window states, keep the current release"
            return 1
        fi
        camera=$(python3 -IB packaging/runtime.py camera) || return 1
        if [[ "$camera" == required && "$("$dir/kamirucho" --local-camera-api)" != 1 ]];then
            log "candidate cannot preserve local presets and orientation, keep the current release"
            return 1
        fi
        extensions=$(python3 -IB packaging/runtime.py extensions) || return 1
        if [[ "$extensions" == required ]] && ! "$dir/kamirucho" --extension-api >/dev/null;then
            log "candidate lacks the worker API, keep this release or remove the affected extensions first"
            return 1
        fi
        "$dir/kamirucho" --check-state || { log "defer this change until the reported compatibility issue is resolved"; return 1; }
    else
        python3 -IB packaging/runtime.py legacy || { log "rollback refused, earlier build cannot enforce current accounts, camera profiles or extensions";return 1; }
    fi
}
service_status(){
    local active boot version pid
    active=$(systemctl show -p ActiveState --value "$unit")
    boot=$(systemctl is-enabled "$unit" 2>/dev/null || true)
    pid=$(systemctl show -p MainPID --value "$unit")
    if [[ "$active" != active ]] || ! version=$(ready); then
        log "service state=$active boot=$boot readiness=unavailable"
        return 1
    fi
    log "core ready version=$version mode=systemd PID=$pid boot=$boot"
    activity
    if [[ -s "$prepared" ]]; then
        local pending
        pending=$(head -c 64 "$prepared")
        if [[ "$pending" =~ ^[a-f0-9]{64}$ && -f "$appdir/$pending/VERSION" ]];then
            log "prepared version=$(<"$appdir/$pending/VERSION") build=${pending:0:12}"
        fi
    fi
    web_urls
}
# Prepare a self-contained binary and matching static assets without touching
# the current release. Bind the candidate ID to all files, not a branch name.
build_service_bundle(){
    local stage=$1 source
    source=$(./kamirucho.sh kido-source-id)
    log "building optimised Core and web bundle in $stage"
    cargo build --release --locked --quiet -j 2
    web_step web
    (cd web; corepack npm@11.12.0 ci --ignore-scripts --no-audit --no-fund
      corepack npm@11.12.0 run build -- --outDir "$stage/web")
    install -m 0700 "$CARGO_TARGET_DIR/release/kamirucho" "$stage/kamirucho"
    [[ "$source" == "$(./kamirucho.sh kido-source-id)" ]] || { log "Source changed. Build again.";return 1; }
    printf '%s\n' "$source" > "$stage/SOURCE"
    finish_bundle "$stage"
}
finish_bundle(){
    local stage=$1
    web_step test
    "$stage/kamirucho" --version > "$stage/VERSION"
    "$stage/kamirucho" --check-state
    (cd "$stage"; sha256sum kamirucho VERSION SOURCE web/index.html web/assets/* > SHA256SUMS)
    log "build complete. Verify $stage/SHA256SUMS"
    (cd "$stage"; sha256sum --quiet -c SHA256SUMS)
}
prepare_service(){
    local stage=${1:-} sum
    if [[ -z "$stage" ]];then
        stage=$(mktemp -d "$runtime/stage.XXXXXXXX")
        build_service_bundle "$stage"
    fi
    mkdir -p "$appdir"
    sum=$(sha256sum "$stage/SHA256SUMS" | cut -d' ' -f1)
    if [[ -L "$appdir/$sum" ]];then log "unexpected release link at $appdir/$sum";return 1;fi
    if [[ ! -d "$appdir/$sum" ]];then
        mv -T "$stage" "$appdir/$sum"
    else
        if [[ "${recovery:-}" == repair ]];then
            recovery_check confirmed
            # A build can have exactly the same ID as the incomplete release.
            # Fill gaps only. The checks below still reject changed files.
            [[ -z "$(find "$appdir/$sum" -type l -print -quit)" ]] ||
                { log "unexpected links in $appdir/$sum";return 1; }
            log "copy missing files from $stage to $appdir/$sum"
            cp -Rn "$stage/." "$appdir/$sum/"
        fi
        (cd "$appdir/$sum"; sha256sum --quiet -c SHA256SUMS)
        # Remove only generated duplicate files from this build.
        unlink "$stage/SOURCE";unlink "$stage/VERSION";unlink "$stage/kamirucho"; unlink "$stage/SHA256SUMS"; unlink "$stage/web/index.html"
        for asset in "$stage/web/assets/"*;do unlink "$asset";done
        rmdir "$stage/web/assets" "$stage/web" "$stage"
    fi
    if [[ "${2:-}" != manual ]];then grant_release "$appdir/$sum";fi
    printf '%s\n' "$sum" > "$prepared.tmp"
    mv -T "$prepared.tmp" "$prepared"
    if git rev-parse --verify HEAD >/dev/null 2>&1 && [[ -z "$(git status --porcelain)" ]];then
        git rev-parse HEAD > "$runtime/built-revision"
    else
        : > "$runtime/built-revision"
    fi
    log "prepared build ${sum:0:12}"
}
verify_release(){
    local dir=$1 sum
    sum=${dir##*/}
    [[ "$sum" =~ ^[a-f0-9]{64}$ ]] &&
    [[ "$(sha256sum "$dir/SHA256SUMS" | cut -d' ' -f1)" == "$sum" ]] &&
    (cd "$dir" && sha256sum --quiet -c SHA256SUMS) &&
    [[ -x "$dir/kamirucho" && -s "$dir/web/index.html" ]]
}
grant_release(){
    legacy_service || return 0
    # Outside the service mount namespace, the parent directory stays private.
    setfacl -m u:kamirucho:rx "$appdir"
    setfacl -R -P -m u:kamirucho:rX "$1"
}
stage_release(){
    local sum
    sum=$(<"$prepared")
    [[ "$sum" =~ ^[a-f0-9]{64}$ ]] || return 1
    candidate="$appdir/$sum"
    verify_release "$candidate" || { log "prepared build failed integrity check";return 1; }
}
link_release(){
    [[ "$1" == "$appdir/"* ]] && verify_release "$1" || { log "release integrity failed"; return 1; }
    ln -sfnT "${1##*/}" "$appdir/.$2.next"
    mv -Tf "$appdir/.$2.next" "$appdir/$2"
}
activate(){
    local previous next
    previous=$(realpath -e "$appdir/current")
    if [[ "$1" == rollback ]];then
        if "$previous/kamirucho" --inspect-plugins "$workspace/plugins" "$KAMIRU_STATE/core.sqlite" 2>/dev/null | grep 'plugin.installed .*enabled=true' >/dev/null;then
            log "stop active recording in Plugins before rolling back Core"
            return 1
        fi
        next=$(realpath -e "$appdir/previous" 2>/dev/null) || { log "no earlier release available";return 1; }
    elif [[ -s "$prepared" ]];then
        stage_release
        next=$candidate
    else
        next=$previous
    fi
    compatible_release "$next"
    # A copied or migrated rollback build can lack this host's service ACL.
    grant_release "$next"
    activity
    log "restarting service, active viewers will disconnect"
    sudo systemctl stop "$unit"
    if ! compatible_release "$next" || ! web_certificate;then
        sudo systemctl start "$unit"
        service_ready
        return 1
    fi
    link_release "$next" current
    if sudo systemctl start "$unit" && service_ready; then
        if [[ "$next" != "$previous" ]];then link_release "$previous" previous;fi
        : > "$prepared"
        service_status
    else
        log "activation failed, restoring previous release"
        sudo systemctl stop "$unit"
        compatible_release "$previous" || { log "recovery blocked, previous build cannot read the saved state"; return 1; }
        link_release "$previous" current
        sudo systemctl start "$unit"
        service_ready && service_status
        return 1
    fi
}
service_install(){
    if managed; then service_status; return;fi
    [[ "$KAMIRU_STATE" == "$workspace/data" && "$KAMIRU_CONFIG" == "$workspace/secrets" && ! -e "$registration" ]] ||
        { log "service installation needs the default workspace with no other registration"; return 1; }
    [[ "$workspace" =~ ^/[a-zA-Z0-9._/-]+$ && "$host" =~ ^/[a-zA-Z0-9._/-]+$ ]] ||
        { log "service workspace path must use letters, digits, dot, dash and underscore";return 1; }
    for name in admin.hash vault.key tls.crt tls.key;do
        [[ -f "$KAMIRU_CONFIG/$name" ]] || { log "start manually once before transferring ownership";return 1; }
    done
    [[ -f "$KAMIRU_STATE/core.sqlite" ]] || return 1
    service_privileges
    prepare_service "${1:-}"
    stage_release
    if [[ -n "${1:-}" ]];then
        # The first manual process is running the same bundle we just moved.
        bin="$candidate/kamirucho"
        export KAMIRU_WEB="$candidate/web"
        printf '%s\n' "${candidate##*/}" > "$runtime/manual-release"
    fi
    compatible_release "$candidate"
    register_service
}

register_service(){
    mkdir -p "$host/cache/service" "$KAMIRU_MODELS"
    [[ ! -L "$KAMIRU_MODELS" && "$(realpath -e "$KAMIRU_MODELS")" == "$KAMIRU_MODELS" ]] || return 1
    web_certificate
    printf 'KAMIRU_ADDR=%s\n' "$KAMIRU_ADDR" > "$settings/service.env"
    render_operator_unit
    local manual=no old=
    if [[ -L "$appdir/current" ]];then old=$(realpath -e "$appdir/current"); verify_release "$old";fi
    if running; then manual=yes; log "transferring ownership, viewers will disconnect";stop;fi
    trap 'service_rescue "$manual"' ERR
    link_release "$candidate" current
    # Keep the stopped unit registered until the replacement is ready.
    if [[ -n "${1:-}" ]];then
        [[ ! -L "$registration" && "$(sha256sum "$registration")" == "$1" &&
           "$(systemctl show -p FragmentPath --value "$unit")" == "$registration" &&
           "$(systemctl show -p MainPID --value "$unit")" == 0 ]] ||
            { log "registration changed. Check $registration before continuing.";return 1; }
    fi
    sudo install -o root -g root -m 0644 "$settings/$unit" "$registration"
    sudo systemctl daemon-reload
    # A folder move replaces the same unit. Leave its boot links unchanged.
    case "${2:-}" in
        yes) sudo systemctl start "$unit";service_ready;;
        no) log "KEEP $unit stopped after the data move.";;
        *) sudo systemctl enable --now "$unit";service_ready;;
    esac
    if [[ -n "$old" && "$old" != "$candidate" ]];then link_release "$old" previous;fi
    trap - ERR
    : > "$prepared"
    if [[ "${2:-}" != no ]];then service_status;fi
}
service_rescue(){
    trap - ERR
    log "service handover failed, restoring manual operation"
    if managed && [[ ! -L "$registration" ]];then
        sudo systemctl disable --now "$unit" || true
        sudo unlink "$registration"
        sudo systemctl daemon-reload
    fi
    if [[ "$1" == yes ]]; then start start;fi
    exit 1
}
service_remove(){
    managed || { log "no service owned by this installation"; return 1; }
    service_privileges
    local active_dir
    active_dir=$(realpath -e "$appdir/current")
    verify_release "$active_dir"
    printf '%s\n' "${active_dir##*/}" > "$runtime/manual-release"
    sudo systemctl stop "$unit"
    restore_operator_access
    sudo systemctl disable "$unit"
    sudo unlink "$registration"
    sudo systemctl daemon-reload
    log "service removed, workspace and manual startup preserved"
}

restore_operator_access(){
    legacy_service || return 0
    # Only restore access to the old service account's files. Preserve ownership
    # and do not cross filesystem boundaries, follow links or touch other accounts.
    local dir
    for dir in "$KAMIRU_RECORDINGS" "$KAMIRU_ARCHIVE_ROOT" "$KAMIRU_STATE" "$host/cache/service";do
        [[ -d "$dir" && ! -L "$dir" && "$(realpath -e "$dir")" == "$dir" ]] || return 1
        log "RESTORE Access for $(id -un) to service files under $dir."
        sudo find -P "$dir" -xdev -type d -user kamirucho -exec setfacl -m "u:$(id -u):rwx" -- {} + || return 1
        sudo find -P "$dir" -xdev -type f -user kamirucho -links 1 -exec setfacl -m "u:$(id -u):rw" -- {} + || return 1
    done
}
