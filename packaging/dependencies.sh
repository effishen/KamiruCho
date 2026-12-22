# Host packages only. Builds, browser files, application data and caches stay in the workspace.
prerequisites(){
    local profile=$1 mode=${2:-check} name
    local -a missing=() packages=(ca-certificates curl python3 openssl gstreamer1.0-tools gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav gstreamer1.0-plugins-ugly)
    case "$profile" in
        build) packages+=(acl git gcc libc6-dev pkg-config libssl-dev cargo rustc nodejs node-corepack libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev);;
        motion|vision) packages+=(bubblewrap libseccomp2 python3-pil python3-numpy ffmpeg)
            if [[ "$profile" == vision ]];then packages+=(python3-onnxruntime); fi;;
        extensions) packages+=(bubblewrap libseccomp2);;
        ai) packages+=(acl bubblewrap libseccomp2);;
        recording) packages+=(bubblewrap ffmpeg python3-gi gir1.2-gstreamer-1.0 gir1.2-gst-plugins-base-1.0);;
        runtime) ;;
        *) return 2;;
    esac
    if [[ "$profile" == build || "$profile" == runtime ]];then packages+=(iproute2);fi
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

# Optional object model. The digest is also enforced by the installed worker.
vision_model(){
    local dest="$KAMIRU_MODELS/yolox_nano.onnx" stage
    local digest=c789161ed43c8269fcd4e67c67eeeb4e80c622da2eb296a20bc6007bd18a0b7d
    local source=https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_nano.onnx
    mkdir -p "$KAMIRU_MODELS"
    [[ ! -L "$KAMIRU_MODELS" && "$(realpath -e "$KAMIRU_MODELS")" == "$KAMIRU_MODELS" ]] || return 1
    if [[ -L "$dest" || -e "$dest" ]];then
        [[ ! -L "$dest" && -f "$dest" && "$(sha256sum "$dest" | cut -d' ' -f1)" == "$digest" ]] ||
            { log "existing model failed verification, preserving $dest"; return 1; }
    else
        log "downloading YOLOX Nano 0.1.1rc0 for local processing"
        stage=$(mktemp "$KAMIRU_MODELS/.model.XXXXXXXX")
        if ! curl -qfsL --proto '=https' --proto-redir '=https' --max-time 90 --max-filesize 4000000 "$source" -o "$stage" ||
            [[ "$(sha256sum "$stage" | cut -d' ' -f1)" != "$digest" ]] || ! ln "$stage" "$dest";then
            unlink "$stage"
            log "model download or verification failed"
            return 1
        fi
        unlink "$stage"
    fi
    if managed;then
        setfacl -m u:kamirucho:rx "$KAMIRU_MODELS"
        setfacl -m u:kamirucho:r "$dest"
        grep -q '^Environment=KAMIRU_MODELS=' "$registration" || log "reinstall the service through the launcher to expose the verified model"
    fi
    log "verified YOLOX Nano model $dest"
}
