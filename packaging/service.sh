# Loaded by kamirucho.sh. Run builds as the operator. Only installation and
# system management commands use sudo. Do not run a checkout build as root.
unit=kamirucho.service
registration=/etc/systemd/system/$unit
appdir=/opt/kamirucho
configdir=/etc/kamirucho
datadir=/var/lib/kamirucho
prepared="$KAMIRU_STATE/prepared"
managed(){
    [[ "$KAMIRU_STATE" == "$workspace/runtime" && "$KAMIRU_CONFIG" == "$HOME/.config/kamirucho" && -f "$registration" ]]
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
    stage=$(mktemp -d "$KAMIRU_STATE/stage.XXXXXXXX")
    (cd web; corepack npm@11.12.0 ci --ignore-scripts --no-audit --no-fund
      corepack npm@11.12.0 run build -- --outDir "$stage/web")
    install -m 0700 "$CARGO_TARGET_DIR/release/kamirucho" "$stage/kamirucho"
    (cd "$stage"; sha256sum kamirucho web/index.html web/assets/* > SHA256SUMS)
    sum=$(sha256sum "$stage/SHA256SUMS" | cut -d' ' -f1)
    if [[ ! -d "$KAMIRU_STATE/$sum" ]];then
        mv -T "$stage" "$KAMIRU_STATE/$sum"
    else
        (cd "$KAMIRU_STATE/$sum"; sha256sum --quiet -c SHA256SUMS)
        # Remove only generated duplicate files from this build.
        unlink "$stage/kamirucho"; unlink "$stage/SHA256SUMS"; unlink "$stage/web/index.html"
        for asset in "$stage/web/assets/"*;do unlink "$asset";done
        rmdir "$stage/web/assets" "$stage/web" "$stage"
    fi
    printf '%s\n' "$sum" > "$prepared.tmp"
    mv -T "$prepared.tmp" "$prepared"
    git rev-parse HEAD > "$KAMIRU_STATE/built-revision"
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
stage_release(){
    local sum src dest
    sum=$(<"$prepared")
    [[ "$sum" =~ ^[a-f0-9]{64}$ ]] || return 1
    src="$KAMIRU_STATE/$sum"
    dest="$appdir/releases/$sum"
    verify_release "$src" || { log "prepared build failed integrity check";return 1; }
    sudo install -d -o root -g root -m 0755 "$appdir" "$appdir/releases"
    if [[ ! -d "$dest" ]]; then
        local temp
        temp=$(sudo mktemp -d "$appdir/releases/.staging.XXXXXXXX")
        sudo install -d -m 0755 "$temp/web" "$temp/web/assets"
        sudo install -m 0755 "$src/kamirucho" "$temp/kamirucho"
        sudo install -m 0644 "$src/SHA256SUMS" "$temp/"
        sudo install -m 0644 "$src/web/index.html" "$temp/web/"
        sudo install -m 0644 "$src/web/assets/"* "$temp/web/assets/"
        sudo chmod 0755 "$temp"
        [[ "$(sha256sum "$temp/SHA256SUMS" | cut -d' ' -f1)" == "$sum" ]] || return 1
        (cd "$temp";sha256sum --quiet -c SHA256SUMS)
        sudo mv -T "$temp" "$dest"
    fi
    verify_release "$dest"
    candidate=$dest
}
link_release(){
    verify_release "$1" || { log "release integrity failed"; return 1; }
    sudo ln -sfnT "$1" "$appdir/.$2.next"
    sudo mv -Tf "$appdir/.$2.next" "$appdir/$2"
}
activate(){
    local previous next
    previous=$(readlink "$appdir/current")
    if [[ "$1" == rollback ]];then
        next=$(readlink "$appdir/previous") || { log "no earlier release available";return 1; }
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
    [[ "$KAMIRU_STATE" == "$workspace/runtime" && "$KAMIRU_CONFIG" == "$HOME/.config/kamirucho" && ! -e "$registration" ]] ||
        { log "service installation requires the default local workspace"; return 1; }
    for name in admin.hash vault.key tls.crt tls.key;do
        [[ -f "$KAMIRU_CONFIG/$name" ]] || { log "start Core in manual mode once before transferring ownership";return 1; }
    done
    [[ -f "$KAMIRU_STATE/core.sqlite" ]] || return 1
    prepare_service
    service_privileges
    if ! id kamirucho >/dev/null 2>&1;then
        sudo useradd --system --user-group --home-dir "$datadir" --no-create-home --shell /usr/sbin/nologin kamirucho
    elif [[ "$(getent passwd kamirucho | cut -d: -f6-7)" != "$datadir:/usr/sbin/nologin" ]];then
        log "existing account is not the service account";return 1
    fi
    stage_release
    sudo install -d -o root -g kamirucho -m 0750 "$configdir"
    sudo install -d -o kamirucho -g kamirucho -m 0700 "$datadir"
    if sudo test -e "$configdir/vault.key" && ! sudo cmp -s "$configdir/vault.key" "$KAMIRU_CONFIG/vault.key";then
        log "a different protected configuration exists, leaving it intact";return 1
    fi
    for name in admin.hash vault.key tls.crt tls.key;do
        sudo install -o root -g kamirucho -m 0640 "$KAMIRU_CONFIG/$name" "$configdir/$name"
    done
    printf 'KAMIRU_ADDR=%s\n' "$KAMIRU_ADDR" > "$KAMIRU_CONFIG/service.env"
    sudo install -o root -g kamirucho -m 0640 "$KAMIRU_CONFIG/service.env" "$configdir/service.env"
    link_release "$candidate" current
    systemd-analyze verify "$PWD/packaging/$unit"
    local manual=no
    if running; then manual=yes; log "transferring ownership, viewers will disconnect";stop;fi
    trap 'service_rescue "$manual"' ERR
    python3 -I - "$KAMIRU_STATE/core.sqlite" "$KAMIRU_STATE/transfer.sqlite" <<'PY'
import sqlite3,sys
with sqlite3.connect(sys.argv[1]) as src, sqlite3.connect(sys.argv[2]) as dst:
    src.backup(dst)
    assert dst.execute("PRAGMA quick_check").fetchone()==("ok",)
PY
    sudo -u kamirucho sh -ec '
        cd /var/lib/kamirucho
        umask 077
        test ! -s core.sqlite-wal
        cat > transfer.sqlite
        if test -e core.sqlite; then mv core.sqlite "before-install-$(date +%s).sqlite"; fi
        mv transfer.sqlite core.sqlite
    ' < "$KAMIRU_STATE/transfer.sqlite"
    unlink "$KAMIRU_STATE/transfer.sqlite"
    sudo install -o root -g root -m 0644 "packaging/$unit" "$registration"
    sudo systemctl daemon-reload
    sudo systemctl enable --now "$unit"
    service_ready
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
    sudo cmp -s "$configdir/vault.key" "$KAMIRU_CONFIG/vault.key" || { log "configuration mismatch";return 1; }
    local active_dir
    active_dir=$(readlink "$appdir/current")
    verify_release "$active_dir"
    # Retain the exact working release for offline manual startup.
    printf '%s\n' "$active_dir" > "$KAMIRU_STATE/manual-release"
    sudo systemctl stop "$unit"
    # A killed process can leave live WAL pages. Checkpoint before copying.
    sudo -u kamirucho python3 -I -c 'import sqlite3; db=sqlite3.connect("/var/lib/kamirucho/core.sqlite"); assert db.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()[0]==0; db.close()'
    sudo -u kamirucho cat "$datadir/core.sqlite" > "$KAMIRU_STATE/transfer.sqlite"
    python3 -I - "$KAMIRU_STATE/transfer.sqlite" "$KAMIRU_STATE/core.sqlite" <<'PY'
import sqlite3,sys
with sqlite3.connect(sys.argv[1]) as src, sqlite3.connect(sys.argv[2]) as dst:
    assert src.execute("PRAGMA quick_check").fetchone()==("ok",)
    src.backup(dst)
PY
    unlink "$KAMIRU_STATE/transfer.sqlite"
    sudo systemctl disable "$unit"
    sudo unlink "$registration"
    sudo systemctl daemon-reload
    log "service removed, latest settings retained for manual startup"
}
