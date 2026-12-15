# Loaded by kamirucho.sh. Run builds as the operator. Only installation and
# system management commands use sudo. Do not run a checkout build as root.
unit=kamirucho.service
registration=/etc/systemd/system/$unit
appdir="$workspace/releases"
prepared="$runtime/prepared"
managed(){
    [[ -f "$registration" ]] && grep -Fqx "# KamiruCho workspace $workspace" "$registration"
}
service_privileges(){
    [[ "$EUID" != 0 ]] || { log "run the launcher as the regular operator"; return 1; }
    sudo -v
}
service_ready(){
    local attempt
    for attempt in {1..80}; do
        if systemctl is-active --quiet "$unit" && ready >/dev/null &&
           curl --noproxy '*' -fs --max-time 2 --cacert "$KAMIRU_CONFIG/tls.crt" "$url/" -o /dev/null; then
            return 0
        fi
        sleep .2
    done
    return 1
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
    if [[ -s "$prepared" ]]; then log "prepared build $(head -c 12 "$prepared")"; fi
    if [[ -t 1 ]]; then printf '%s\n' "$url"; fi
}
# Prepare a self-contained binary and matching static assets without touching
# the current release. Bind the candidate ID to all files, not a branch name.
prepare_service(){
    local stage sum
    log "building optimised Core and web bundle"
    cargo build --release --locked --quiet -j 2
    mkdir -p "$appdir"
    stage=$(mktemp -d "$runtime/stage.XXXXXXXX")
    (cd web; corepack npm@11.12.0 ci --ignore-scripts --no-audit --no-fund
      corepack npm@11.12.0 run build -- --outDir "$stage/web")
    install -m 0700 "$CARGO_TARGET_DIR/release/kamirucho" "$stage/kamirucho"
    (cd "$stage"; sha256sum kamirucho web/index.html web/assets/* > SHA256SUMS)
    sum=$(sha256sum "$stage/SHA256SUMS" | cut -d' ' -f1)
    if [[ ! -d "$appdir/$sum" ]];then
        mv -T "$stage" "$appdir/$sum"
    else
        (cd "$appdir/$sum"; sha256sum --quiet -c SHA256SUMS)
        # Remove only generated duplicate files from this build.
        unlink "$stage/kamirucho"; unlink "$stage/SHA256SUMS"; unlink "$stage/web/index.html"
        for asset in "$stage/web/assets/"*;do unlink "$asset";done
        rmdir "$stage/web/assets" "$stage/web" "$stage"
    fi
    grant_release "$appdir/$sum"
    printf '%s\n' "$sum" > "$prepared.tmp"
    mv -T "$prepared.tmp" "$prepared"
    git rev-parse HEAD > "$runtime/built-revision" 2>/dev/null || : > "$runtime/built-revision"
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
    verify_release "$next"
    log "restarting service, active viewers will disconnect"
    sudo systemctl stop "$unit"
    link_release "$next" current
    if sudo systemctl start "$unit" && service_ready; then
        if [[ "$next" != "$previous" ]];then link_release "$previous" previous;fi
        : > "$prepared"
        service_status
    else
        log "activation failed, restoring previous release"
        sudo systemctl stop "$unit"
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
    [[ "$workspace" =~ ^/[a-zA-Z0-9._/-]+$ ]] ||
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
    prepare_service
    stage_release
    mkdir -p "$workspace/cache/service"
    setfacl -m u:kamirucho:rx "$KAMIRU_CONFIG" "$certs"
    setfacl -m u:kamirucho:r "$KAMIRU_CONFIG"/{admin.hash,vault.key,tls.key} "$certs/tls.crt"
    setfacl -m u:kamirucho:rwx "$workspace/cache/service"
    setfacl -m "u:kamirucho:rwx,d:u:kamirucho:rwx,d:u:$(id -u):rwx,d:g::---,d:o::---" "$KAMIRU_RECORDINGS" "$KAMIRU_ARCHIVE_ROOT"
    setfacl -m "u:kamirucho:rx,d:u:kamirucho:rx,d:g::---,d:o::---" "$KAMIRU_UPDATES"
    for file in "$KAMIRU_ARCHIVE_ROOT"/* "$KAMIRU_ARCHIVE_ROOT"/.[!.]* "$KAMIRU_RECORDINGS"/* "$KAMIRU_RECORDINGS"/.[!.]*;do
        if [[ -f "$file" && ! -L "$file" && -O "$file" ]];then setfacl -m u:kamirucho:rw "$file";fi
    done
    for file in "$KAMIRU_UPDATES"/*.kcp;do
        if [[ -f "$file" && ! -L "$file" && -O "$file" ]];then setfacl -m u:kamirucho:r "$file";fi
    done
    printf 'KAMIRU_ADDR=%s\n' "$KAMIRU_ADDR" > "$settings/service.env"
    sed "s|@ROOT@|$workspace|g" "packaging/$unit" > "$settings/$unit"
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
    for file in "$KAMIRU_STATE"/{core.sqlite,core.sqlite-wal,core.sqlite-shm,instance.lock};do
        if [[ -f "$file" && -O "$file" ]];then setfacl -m u:kamirucho:rw "$file";fi
    done
    link_release "$candidate" current
    sudo install -o root -g root -m 0644 "$settings/$unit" "$registration"
    sudo systemctl daemon-reload
    sudo systemctl enable --now "$unit"
    service_ready
    if [[ -n "$old" && "$old" != "$candidate" ]];then link_release "$old" previous;fi
    trap - ERR
    : > "$prepared"
    service_status
}
service_rescue(){
    trap - ERR
    log "service handover failed, restoring manual operation"
    if [[ -f "$registration" ]];then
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
    # Private segment files use mode 0600. Restore the operator's named
    # ACL only on service-owned files when handing back to manual mode.
    if [[ -d "$KAMIRU_RECORDINGS" ]];then
        sudo find "$KAMIRU_RECORDINGS" "$KAMIRU_ARCHIVE_ROOT" -maxdepth 1 -type f -user kamirucho -exec setfacl -m "u:$(id -u):rw" -- {} +
    fi
    sudo systemctl disable "$unit"
    sudo unlink "$registration"
    sudo systemctl daemon-reload
    log "service removed, workspace and manual startup preserved"
}
