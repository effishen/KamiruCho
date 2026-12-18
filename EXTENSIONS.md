# Extension API 1

Core runs isolated Python workers for enabled extensions. Core supplies the browser interface and validates requests. Keep all application logic in the worker. Use a separate source repository and version for each plugin or driver.

## Package

Place `kamirucho.json` and `worker.py` at the root. Use this shape with your own GitHub publisher, ID and repository.

```json
{
  "id": "example.counter",
  "publisher": "example",
  "packageType": "plugin",
  "version": "0.1.0",
  "apiMin": 1,
  "apiMax": 1,
  "platforms": ["linux-x86_64", "linux-aarch64"],
  "dependencies": ["Python 3"],
  "capabilities": ["events.publish"],
  "resources": {"memoryMiB": 96, "cpuPercent": 20},
  "entryPoint": "worker.py",
  "configuration": {
    "enabled": {"type": "boolean", "default": true, "label": "Show count"}
  },
  "gui": [
    {"view": "page", "label": "Counter"},
    {"view": "action", "label": "Count cameras", "command": "count"}
  ],
  "updateSource": "https://github.com/example/KamiruCho-Plugin-Counter"
}
```

Use lowercase identifiers prefixed by the publisher and a dot. Use semantic versions. Choose `plugin` or `driver` and declare only supported architectures. Core checks API and platform compatibility, does a worker handshake and displays declared dependencies. Package scripts cannot install dependencies.

Configuration fields support a boolean, a bounded integer with `minimum` and `maximum`, or a string with an `enum` of allowed options. Each requires a valid `default`. Use a page label, a per-camera `camera` command, an `action` command or an `overlay` badge. The badge marks an assignment to a started extension. Each command needs a unique name. Core renders text and form fields. There is no extension JavaScript, HTML or direct browser session.

## Worker

Read and write one JSON object per line on standard input and output. Reply to every message with the same `api` and `ticket` and a boolean `ok`. Keep output below 256 KiB per reply. A failure or missing response within five seconds closes the process. A supervised worker retries with a delay of up to 32 seconds. Queue capacity is four. Changing camera grants replaces the worker and invalidates outstanding replies.

```python
import json
import sys

manifest = json.load(open("kamirucho.json", encoding="utf-8"))
for line in sys.stdin:
    request = json.loads(line)
    reply = dict(api=1, ticket=request["ticket"], ok=True)
    if request["op"] == "describe":
        cameras = request["cameras"]
        config = request["config"]
        reply.update(id=manifest["id"], version=manifest["version"])
    elif request["op"] == "action" and request["command"] == "count":
        message = str(len(cameras)) if config["enabled"] else "Count hidden"
        reply.update(message=message, event=True)
    elif request["op"] != "ping":
        reply["ok"] = False
    print(json.dumps(reply), flush=True)
```

The initial `describe` also contains `grants`. A camera command supplies an assigned ID in `camera`. With `camera.status` Core includes `fresh` for recent media. With `events.publish` a command can set `event` to true and add its message to the last ten events for this instance. Use short, non-sensitive messages. Administrator controls accept up to 320 UTF-8 bytes. These grants provide no credentials, image bytes or movement. Recording has a separate restricted transport for media and storage.

The worker sees the system library tree and a disposable package directory. It has no network, process creation, persistent storage, GPU or raw device access. Core uses Bubblewrap, a system call allowlist and a Linux process CPU clock. Address space can be 48–1536 MiB. Request 5–100 percent of one CPU. CPU limiting is sampled and allows short bursts. Review the publisher and code before granting any permissions.

## Intelligence roles

Core 0.1.0-dev.22 verifies one Intelligence package and camera selection. It runs separate processes for live sampling, background recording analysis, local questions and rule evaluation. Each receives a subset of the approved modules, configuration and permissions. The role budgets add up to the package limits. Core checks the active grant before accepting a result. Only the Intelligence manifest ID and its exact update repository can request these roles. Review the source of any file that claims them.

Use Recording 0.1.0-dev.8 for the scoped clip inventory. Core pages through metadata for included cameras and tracks local and archive progress separately. Archive-only media requires explicit approval. Only Core opens the recording and checks its digest. The visual worker receives bounded samples. Query results, manual analysis and previews inside Intelligence use the same scope. Normal recording playback follows the separate history and listening grants.

## Visual observations

Core reserves `frames.sample`, `recordings.analyze`, `observations.write` and `models.local` for the visual roles of the approved Intelligence plugin. The worker can receive only assigned camera frames and administrator-selected references. Automatic mode can read a single model file and CPU topology. Core keeps no pixel data in the observation index.

Messages for `frame` or `replay` include a logical camera ID, a UTC timestamp in milliseconds and a base64 JPEG. Replay has a separate job ID. Returned observations include a model version, change score, scene features and objects. Image coordinates use 0–1000 on each axis. A box is an array of left, top, right and bottom. An object may carry a short track ID within one camera sequence. A new sequence can start after a gap or restart. A detection and a reviewer decision are stored separately.

## Local questions

The question worker requests `observations.read`, `rules.propose`, `model.prompt` and `frames.still`. Core restricts searches to the current selection of cameras and archive access. It validates the search fields and handles playback separately. The worker interprets questions and returns proposed fields. It cannot create active rules.

Core encrypts saved model profiles and activity preferences in the vault. Dashboard requests carry the profile and preference revisions. A still is bound to one session, camera and worker generation. It expires after 45 seconds, on discard or upon use. Core sends only approved content to the selected model. Workers receive no provider keys. A paired app requires separate permission for a specific image model revision and camera crop.

Core lists available models with a bounded GET to the configured private or loopback address. It follows no redirects. HTTPS uses TLS 1.3 and offers X25519MLKEM768 with classical fallback for compatible endpoints. Plain HTTP on a private LAN needs explicit approval for that address. Only a local profile can allow a still.

Claude Code and Codex are optional external programs. Core verifies the executable before use and runs it with a separate account directory, cleared environment and temporary work area. Status and model choices are checked without network access. Only an administrator can request account sign-in, sign-out or a text request. The CLI controls its own account and transport. No plugin or app receives an account session. An activity choice cannot grant an app access.

## Local rules

The rule worker requests `rules.run`, `observations.read`, `camera.status`, `events.notify` and `recordings.trigger`. Core supplies server-local schedule slots, filtered counts and monitored video availability. The worker evaluates the same conditions in a history test and a live batch. Core retains camera grants and enforces a separate administrator activation step. The worker cannot choose a destination, recording length or camera outside the approved plan.

A test result is bound to the signed-in session, rule conditions and active Intelligence grant. The result expires after 15 minutes. Changing the rule or reassigning its source requires another test. Core checks assignment and rule identity again before saving notifications and requesting event recording. History tests stream chronological batches with a per-test identifier and sequence counter. Live rules and history tests have independent evaluation state. A cancelled or revoked test cannot authorise a new rule.

## Build and release

Run the source check from the Core checkout. Add a separate `--module name.py` for each helper. Only explicitly listed sources enter the package.

```sh
python3 -IB packaging/extension.py "$SOURCE"
python3 -IB packaging/extension.py "$SOURCE" --output "$OUTPUT"
```

Use Python 3.11 or later. A package is JSON with exactly two fields. `payload` is the base64 encoding of a UTF-8 JSON map of plain filenames to source text. `sha256` is the lowercase hexadecimal SHA-256 digest of the decoded payload bytes. The file size limit is 512 KiB for extensions and 256 KiB for Recording. The builder prints the payload digest and the SHA-256 of the complete .kcp file. No signing keys or publisher fingerprints are required.

Release the package as `<repository-name>.kcp` under a tag of `v` followed by its version. Add the topic `kamirucho-plugin` or `kamirucho-driver`. Keep the same ID, publisher, type and update source for upgrades. GitHub lookups compare the repository, release tag, filename and asset digest with the downloaded package. Offline installs work from local files. Core checks the payload checksum, API, platform, permissions and manifest before running the worker. Checksums provide integrity checks only. Manifest fields are self-declared, so an administrator should review each source before installation or update.

Source inventory with `./kamirucho.sh plugins` reads local manifests. Use **Updates** to check and approve a release or restore the previous installation.

## Recording orientation

Recording API 1 workers that accept an optional third capture argument declare the ordered enum `normal`, `rotate180`, `mirror`, `vertical` under `configuration.orientation.enum`. Core omits the argument for normal video. Each writer uses one orientation for its lifetime. A change finalises only that camera's writer. Core refuses incompatible assignments or rollbacks. Decoded frame consumers receive pixels in the selected orientation.

## Recording codecs

The Recording worker can add `stream.h265` to its ordered permissions after `stream.h264`, `stream.pcma`, `recordings.write` and `archive.write`. Core 0.1.0-dev.16 and later require this grant to send HEVC. A worker receives one camera per pipe. Each frame starts with a one-byte type, unsigned 64-bit presentation time in nanoseconds and unsigned 32-bit payload length. Integers use network byte order. Type 0 carries an Annex B H.264 NAL, type 1 carries PCMA RTP and type 3 carries an Annex B HEVC access unit. Core starts a new pipe on a source discontinuity. It never sends browser conversions to the writer.

## Tapo device settings

The official `effishen.tapo` driver uses `camera.status`, `tapo.read` and `tapo.control`. Core supplies the model, firmware and selected stream counters. Reading proprietary device settings requires an assigned camera, an authenticated administrator and a trusted local certificate. A write also requires enabled changes, explicit confirmation, an unchanged supported value and an idle head. Core validates the worker's proposal against a fixed set of allowed operations.

Core connects directly to the registered camera on HTTPS port 443 with certificate pinning. The type 3 device protocol requires a SHA-256 challenge, a tagged encrypted request and TLS. Core offers hybrid key exchange where supported. A camera may negotiate conventional TLS and its own device protocol. The driver receives no session tokens or raw replies. Removing an assignment clears its saved trust.

From Core 0.1.0-dev.19, `compatibility` asks the pinned endpoint for its settings protocol on explicit request. It sends no Tapo user name or proof. Only an explicit type 3 offer permits a first read. A successful read and a current privacy-off value are required before writing. Core seals the result with the device trust record and checks the firmware before each exchange. Compatibility checks and refused sign-ins each have a 15-minute pause. Status requests use cached settings access information only.

### Camera Wi-Fi

Core 0.1.0-dev.32 accepts the `tapo.wifi` capability for the official driver. Its `allowWifi` option defaults to false. The driver must be running and assigned to the camera. Each `wifi` policy request includes the operation (`scan`, `switch` or `verify`), a privacy-off reading and standard profile metadata. Workers never receive the scanned networks, network credentials, device address, certificate or join request. Driver changes invalidate the approval.

Core requires a verified type 3 local settings session over pinned HTTPS. It reads the current connection before accepting a different network. Only entries from the device’s authenticated scan can be selected. The camera protocol uses a legacy RSA public-key wrapper inside the encrypted channel, including a fixed public wrapping key for older devices that omit one. This format follows the [python-kasa SmartCamDevice](https://github.com/python-kasa/python-kasa/blob/44bf98c8c2b5fc6f2b4681348f131aa7c3c816cf/kasa/smartcam/smartcamdevice.py) wire convention. It provides no independent server identity or post-quantum protection. TLS offers hybrid key exchange where supported. Core never sends the join outside the authenticated channel.

Standard ONVIF switching works independently of extensions. It requires a trusted HTTPS certificate for the operation, a positively identified active wireless profile and explicit review. Both routes bind the choice to an administrator session, camera registration and exact destination. Approval expires after 90 seconds and is consumed before sending. Neither route automatically retries a write, restarts a device or restores Wi-Fi credentials.

### Public firmware checks

Core 0.1.0-dev.29 recognises `tapo.releases` on the approved Tapo driver. A firmware check requires an assigned camera, the running worker, an administrator session and an explicit request. Core makes one local ONVIF identity read. It constructs the TP-Link release page from a restricted model set and numeric hardware revision. No website request is made with an opaque hardware identifier. The worker processes the public table without network access. Identical pages may be reused for a minute. Comparisons are sealed with the camera identity, registered version and driver digest.

A newer release can offer a download only with a matching regional marker and an official firmware ZIP link for that model, hardware and build. Core binds a one-hour download reference to the saved result. A separate administrator confirmation is required. Core checks authorisation and the reference before and after transfer. It rejects redirects, local destinations, unrecognised paths, files over 64 MiB and archives outside the supported single-binary format. No archive is unpacked or run. The browser checks the transfer digest. This cannot prove authenticity of the camera image. Removing an assignment clears the result.

## External app access

Core provides the [Kamiru API](KAMIRU_API.md) directly. Each client uses a separate time-limited grant. Its bearer token cannot sign in to the dashboard, install an extension or request an extension capability. An extension cannot pair an app.

Live views and colour or change summaries work without extensions. Core applies crop and rate limits before delivering a picture. Recent footage, object detection and model questions each require an explicit app grant and the corresponding enabled extension on that camera. Questions also require an approved model revision. Clients have no direct access to camera logins, model credentials or raw recording handles.
