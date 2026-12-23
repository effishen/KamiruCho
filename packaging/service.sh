# Loaded by kamirucho.sh. Run builds as the operator. Only installation and
# system management commands use sudo. Do not run a checkout build as root.
unit=kamirucho.service
registration=/etc/systemd/system/$unit
managed(){
    [[ -f "$registration" ]] && grep -Fqx "# KamiruCho workspace $workspace" "$registration"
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
           curl --noproxy '*' -fs --max-time 2 --cacert "$KAMIRU_CONFIG/tls.crt" "$url/" -o /dev/null; then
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
    if [[ -t 1 ]]; then printf '%s\n' "$url"; fi
}
# Prepare a self-contained binary and matching static assets without touching
# the current release. Bind the candidate ID to all files, not a branch name.
build_service_bundle(){
    local stage=$1 source
    source=$(./kamirucho.sh kido-source-id)
    log "building optimised Core and web bundle in $stage"
    cargo build --release --locked --quiet -j 2
    (cd web; corepack npm@11.12.0 ci --ignore-scripts --no-audit --no-fund
      corepack npm@11.12.0 run build -- --outDir "$stage/web")
    install -m 0700 "$CARGO_TARGET_DIR/release/kamirucho" "$stage/kamirucho"
    [[ "$source" == "$(./kamirucho.sh kido-source-id)" ]] || { log "Source changed. Build again.";return 1; }
    printf '%s\n' "$source" > "$stage/SOURCE"
    finish_bundle "$stage"
}
finish_bundle(){
    local stage=$1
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
    if ! compatible_release "$next";then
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
    command -v setfacl >/dev/null || { log "install the acl package first";return 1; }
    for name in admin.hash vault.key tls.crt tls.key;do
        [[ -f "$KAMIRU_CONFIG/$name" ]] || { log "start manually once before transferring ownership";return 1; }
    done
    [[ -f "$KAMIRU_STATE/core.sqlite" ]] || return 1
    service_privileges
    if ! id kamirucho >/dev/null 2>&1;then
        sudo useradd --system --user-group --home-dir /nonexistent --no-create-home --shell /usr/sbin/nologin kamirucho
    elif [[ "$(getent passwd kamirucho | cut -d: -f7)" != /usr/sbin/nologin || "$(id -gn kamirucho)" != kamirucho ]];then
        log "existing account is not the service account";return 1
    fi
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

# Batch permissions for large recording sets, including nested archives.
grant_files(){
    local rights=$1
    local -a files
    while mapfile -d '' -t -n 256 files && ((${#files[@]}));do
        setfacl -m "u:kamirucho:$rights" -- "${files[@]}" || return 1
    done
}
register_service(){
    local dir
    mkdir -p "$host/cache/service" "$KAMIRU_MODELS"
    [[ ! -L "$KAMIRU_MODELS" && "$(realpath -e "$KAMIRU_MODELS")" == "$KAMIRU_MODELS" ]] || return 1
    setfacl -m u:kamirucho:rx "$KAMIRU_MODELS"
    for file in "$KAMIRU_MODELS"/yolox_nano.onnx;do
        if [[ -f "$file" && ! -L "$file" && -O "$file" ]];then setfacl -m u:kamirucho:r "$file";fi
    done
    setfacl -m u:kamirucho:rx "$KAMIRU_CONFIG" "$certs"
    setfacl -m u:kamirucho:r "$KAMIRU_CONFIG"/{admin.hash,vault.key,tls.key} "$certs/tls.crt"
    setfacl -m u:kamirucho:rwx "$host/cache/service"
    /usr/bin/python3 -IB packaging/ai.py permissions managed
    setfacl -m "u:kamirucho:rwx,d:u:kamirucho:rwx,d:u:$(id -u):rwx,d:g::---,d:o::---" "$KAMIRU_RECORDINGS" "$KAMIRU_ARCHIVE_ROOT"
    setfacl -m "u:kamirucho:rx,d:u:kamirucho:rx,d:g::---,d:o::---" "$KAMIRU_UPDATES"
    for dir in "$KAMIRU_ARCHIVE_ROOT" "$KAMIRU_RECORDINGS" "$KAMIRU_STATE/ai/codex" "$KAMIRU_STATE/ai/claude";do
        [[ -d "$dir" && ! -L "$dir" ]] || continue
        find -P "$dir" -xdev -mindepth 1 -user "$(id -u)" -type d -print0 | grant_files rwx
        find -P "$dir" -xdev -type f -user "$(id -u)" -links 1 -print0 | grant_files rw
    done
    for file in "$KAMIRU_UPDATES"/*.kcp;do
        if [[ -f "$file" && ! -L "$file" && -O "$file" ]];then setfacl -m u:kamirucho:r "$file";fi
    done
    printf 'KAMIRU_ADDR=%s\n' "$KAMIRU_ADDR" > "$settings/service.env"
    sed "s|@HOST@/releases|$appdir|g;s|@ROOT@|$workspace|g;s|@HOST@|$host|g" "packaging/$unit" > "$settings/$unit"
    if [[ -n "${KAMIRU_PORTABLE:-}" ]];then
        printf '\n[Service]\nEnvironment=KAMIRU_PORTABLE=1\n' >> "$settings/$unit"
    fi
    if [[ -n "${KAMIRU_ARCHIVE:-}" ]];then
        [[ "$KAMIRU_ARCHIVE" =~ ^/[a-zA-Z0-9._/-]+$ ]] || return 1
        printf '\n[Service]\nEnvironment=KAMIRU_ARCHIVE=/run/kamirucho/archive\nBindPaths=-%s:/run/kamirucho/archive\n' "$KAMIRU_ARCHIVE" >> "$settings/$unit"
    fi
    systemd-analyze verify "$settings/$unit"
    local manual=no old=
    if [[ -L "$appdir/current" ]];then old=$(realpath -e "$appdir/current"); verify_release "$old";fi
    if running; then manual=yes; log "transferring ownership, viewers will disconnect";stop;fi
    trap 'service_rescue "$manual"' ERR
    setfacl -m "u:kamirucho:rwx,d:u:kamirucho:rwx,d:u:$(id -u):rwx,d:g::---,d:o::---" "$KAMIRU_STATE"
    local dbdir="$KAMIRU_STATE/extensions"
    mkdir -p "$dbdir"
    [[ ! -L "$dbdir" && "$(realpath -e "$dbdir")" == "$dbdir" ]] || return 1
    if [[ -O "$dbdir" ]];then
        setfacl -m "u:kamirucho:rwx,d:u:kamirucho:rwx,d:u:$(id -u):rwx,d:g::---,d:o::---" "$dbdir"
    fi
    for file in "$dbdir"/observations.sqlite{,-wal,-shm};do
        if [[ -f "$file" && ! -L "$file" && -O "$file" ]];then setfacl -m u:kamirucho:rw "$file";fi
    done
    for file in "$KAMIRU_STATE"/{core.sqlite,core.sqlite-wal,core.sqlite-shm,instance.lock};do
        if [[ -f "$file" && -O "$file" ]];then setfacl -m u:kamirucho:rw "$file";fi
    done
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
    # Private segment files use mode 0600. Restore the operator's named
    # ACL only on service-owned files when handing back to manual mode.
    local dir
    for dir in "$KAMIRU_RECORDINGS" "$KAMIRU_STATE/recordings" "$KAMIRU_ARCHIVE_ROOT" "$KAMIRU_STATE/ai/codex" "$KAMIRU_STATE/ai/claude";do
        [[ -d "$dir" && ! -L "$dir" && "$(realpath -e "$dir")" == "$dir" ]] || continue
        sudo find -P "$dir" -xdev -type d -user kamirucho -exec setfacl -m "u:$(id -u):rwx" -- {} + || return 1
        sudo find -P "$dir" -xdev -type f -user kamirucho -links 1 -exec setfacl -m "u:$(id -u):rw" -- {} + || return 1
    done
    sudo find -P "$KAMIRU_STATE" -maxdepth 1 -type f -user kamirucho -links 1 \
        \( -name instance.lock -o -name core.sqlite -o -name core.sqlite-wal -o -name core.sqlite-shm \) \
        -exec setfacl -m "u:$(id -u):rw" -- {} + || return 1
    # SQLite can create its index with a read-only ACL mask. Restore the
    # operator's write access after the service releases its locks.
    local dbdir="$KAMIRU_STATE/extensions"
    if [[ -d "$dbdir" && ! -L "$dbdir" && "$(realpath -e "$dbdir")" == "$dbdir" ]];then
        sudo find -P "$dbdir" -maxdepth 1 -type f -user kamirucho -links 1 \
            \( -name observations.sqlite -o -name observations.sqlite-wal -o -name observations.sqlite-shm \) \
            -exec setfacl -m "u:$(id -u):rw" -- {} +
    fi
}
