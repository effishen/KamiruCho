# Host packages only. Builds, browser files, application data and caches stay in the workspace.
prerequisites(){
    local profile=$1 mode=${2:-check} name
    local -a missing=() packages=(ca-certificates curl python3 openssl gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad)
    case "$profile" in
        build) packages+=(acl git gcc libc6-dev pkg-config libssl-dev cargo rustc nodejs node-corepack libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev);;
        extensions) packages+=(bubblewrap libseccomp2);;
        recording) packages+=(bubblewrap ffmpeg python3-gi gir1.2-gstreamer-1.0 gir1.2-gst-plugins-base-1.0 gstreamer1.0-libav);;
        runtime) ;;
        *) return 2;;
    esac
    command -v dpkg-query >/dev/null || { log "Ubuntu package checks unavailable";return 1; }
    for name in "${packages[@]}";do
        if [[ "$(dpkg-query -W -f='${Status}' "$name" 2>/dev/null || true)" != "install ok installed" ]];then
            case "$name" in
              cargo|rustc|nodejs|node-corepack)
                local program=${name/node-corepack/corepack}
                if command -v "${program/nodejs/node}" >/dev/null;then continue;fi;;
            esac
            missing+=("$name")
        fi
    done
    if ((${#missing[@]}));then
        log "missing Ubuntu packages ${missing[*]}"
        [[ "$mode" == fix ]] || return 1
        confirm "Install these prerequisites with Ubuntu APT?" || { log "installation deferred";return 1; }
        service_privileges
        log "installing dependencies, waiting for APT"
        if ! sudo env DEBIAN_FRONTEND=noninteractive apt-get -y --no-remove --no-install-recommends install "${missing[@]}" >/dev/null 2>&1;then
            log "package installation failed, check APT sources and package indexes"
            return 1
        fi
        prerequisites "$profile" check
        return
    fi
    if [[ "$profile" == build ]];then
        local rust node
        rust=$(rustc --version 2>/dev/null | cut -d' ' -f2)
        node=$(node -p 'process.versions.node' 2>/dev/null)
        dpkg --compare-versions "$rust" ge 1.93 && dpkg --compare-versions "$node" ge 22.13 ||
            { log "use Rust 1.93 or later and Node.js 22.13 or later";return 1; }
    fi
    openssl list -signature-algorithms 2>/dev/null | grep -i 'ML-DSA-65' >/dev/null ||
        { log "OpenSSL must support ML-DSA-65";return 1; }
    log "prerequisites verified profile=$profile"
}
