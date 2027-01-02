# KamiruCho

KamiruCho is a self-hosted Linux camera manager. A physical camera is a Kamiru. Core serves a local web interface, shares H.264 and H.265 (HEVC) streams between viewers and controls supported heads over ONVIF. Live view runs without plugins, a cloud account or Frigate.

**Development preview** · Local administrator and per-camera viewer access. Use only on a trusted private network. Continuous, scheduled and event recording are available through an optional plugin.

## Launcher menu

Run the script without arguments to open [Kido](https://github.com/effishen/Kido). It reads local status without starting the app, installing packages or checking GitHub. Choose an action and review the changes before you confirm.

| Key | Action |
| --- | --- |
| 1 / 2 / 3 | Install / uninstall / update |
| 4 / 5 / 6 | Start / stop / restart |
| 7 | Service management |
| 8 | Backup, restore or move an existing installation |
| 9 | Diagnostics and repair |
| L / R | View logs / refresh status |
| B / Q | Back / quit without stopping the app |

Use **2** to see exactly what will be removed. Keep your data unless you are sure you no longer need it. The launcher requires a typed confirmation to delete a verified default data directory. It treats linked or custom storage separately. Stop the app before a backup or restore. Backups contain private data and are unencrypted. Restore requires an unused destination and no service registration.

The script includes Kido. You need Bash and Python 3.10 or later for the menu. Use `kido-version` for the launcher version and `kido-status` for the local installation summary. The repository tests and includes Kido updates. Maintainers can use `launcher-check` and `launcher-update` to manage the launcher separately. The latter edits a tracked file.

On a fresh installation choose **1**. Use **4** to start an installed program. Run `./kamirucho.sh` as the same Ubuntu account after you replace the checkout. The installed program and your settings stay in `~/KamiruChoData`. Keep the checkout for web updates. The installed app can start without it. Keep the data folder.

### Move an existing installation

If the menu shows data in the checkout or `~/.local/share/kamirucho`, use **8** then **3**. The same action is available under **1** then **4** or as `./kamirucho.sh --move-data`. You can do this while the service is running.

1. Check the paths. The terminal action uses `~/KamiruChoData`. Use the administrator screen for a different destination.
2. Enter **y** to move the installed program, settings, accounts, keys and local media. Press Enter to cancel. A service change needs sudo. Viewing and recording pause while the program restarts. The boot setting stays the same. External archives stay on their disks.
3. Check the new **Executable** and **Data** paths. Sign in and play an old clip. Keep the old installation until you verify the move. If the data already uses a portable folder, the launcher can move just the program.

The menu compares **Source version** with **Installed version**. The short ID beside each version identifies the Rust and web files used for that build. Two builds can have the same version number and different IDs. A new clone of the same files keeps the same ID. Older installations can have no ID.

### Update the application

#### From the web

Click or tap **ⓘ** beside an action or version to see what it means. This opens help without starting the action. Select the icon again or press **Escape** to close it.

1. Sign in as an administrator. Open **Settings → Updates**. The page shows the running version and the last check in this server session. Opening it does not contact GitHub.
2. Select **Check for updates**. Follow the version link for release notes. Only published releases with a source archive and digest are eligible.
3. Choose when to restart. Recording continues while KamiruCho prepares the update. You can leave the page.
   - **Prepare update** waits for you. Return to **Updates** and select **Restart now** when you are ready.
   - **Update and restart** restarts KamiruCho automatically as soon as the update is ready.
4. A restart briefly pauses live view and recording. Sign in again if prompted. An unexpired trusted browser stays signed in. Check **Running** and confirm that each continuous camera has saved a new clip.

The web controls use the installed launcher. They need an official Git checkout on `main` tracking `origin/main`, with no local changes. Use the HTTPS origin for a service. The checkout and executable launcher must belong to the installer and must not allow group or public writes. Keep the Ubuntu build tools available. The web update cannot install system packages. Run `./kamirucho.sh doctor --fix` from a server terminal if a dependency is missing.

If you see **Enable web updates**, follow the instructions for the failed check. For example, if other accounts can write to your private copy, the page shows how to remove that access from the affected folder or file. Then select **Check for updates** again.

The launcher checks the selected version, Git history, release digest, archive contents and saved settings before the switch. If the release changes, check again. Checks expire after 30 minutes. A build failure leaves the current app running. A failed startup triggers a check of the previous build before recovery. Keep a separate terminal available for recovery. The browser terminal closes when the app stops. Update plugins separately under **Settings → Plugins → Updates**.

#### From the launcher

The menu shows only available actions. The numbers stay the same. Choose **3** for updates.

Each time you open the launcher, **3** shows only **Update**. Opening the menu or refreshing the status stays offline. After you confirm a source or application update and it succeeds, **Update** shows the result and check time until you quit. A failed update clears the previous result. Choose **3 → 1** to check and pull the source without starting or restarting the app.

| Key | Action |
| --- | --- |
| 1 | Update source code, including the launcher. Skip the build and leave the app alone. |
| 2 | Update the source. Build only if needed. Leave the app running or stopped as it was. |
| 3 | Update the source. Build only if needed. Restart the running app only if it needs to load a different build. |
| 4 | Rebuild from local source. A running app restarts after a successful build. A stopped app stays stopped. |
| 5 | Roll back and restart when a previous service build is available. |

If the app is current, **3** then **3** shows `Already up to date. No restart required.` Viewing and recording continue. If **3** then **2** already prepared the matching build, **3** then **3** reuses it. To restart even when the app is current, choose **6** on the main menu.

On a fresh clone, **3** then **1** updates the source only. Choose **1** on the main menu to install. If the source and installed versions differ after a pull, use **3** then **4**. A local build skips the Git pull. It can still need tools and dependencies. Source updates from the official repository require a matching release archive. While GitHub publishes a new archive, the launcher can report that it found no match. It keeps the current checkout and program. Wait for publication and choose **3 → 3** again if the app is running.

## Build on Ubuntu

Use an ordinary Ubuntu account. Keep the source in `~/KamiruCho` or another folder that you can replace. After you sign in, [choose the data folder](#choose-the-data-folder). If you already have a backup, [restore it before the first start](#restore-on-another-ubuntu-server).

On Ubuntu, run `./kamirucho.sh doctor --fix` to check build dependencies and offer to install missing packages. It needs a terminal and sudo for package installation. For a manual setup install Git, curl, Python 3.11 or later, Rust 1.93 or later with Cargo, Node.js 22.13 or later with Corepack, a C toolchain, pkg-config, OpenSSL 3.5 with headers, and GStreamer. On Ubuntu 26.04 the media dependencies are available as follows.

```sh
sudo apt install acl libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
  gstreamer1.0-libav gstreamer1.0-plugins-ugly
./kamirucho.sh build
./kamirucho.sh start
```

Run as an ordinary user. Manual mode is the default. When you start or restart manually in a terminal, the launcher shows how to enable startup at boot and waits three seconds. It continues automatically. Press Ctrl+C during the notice to cancel. After the first manual start, run `./kamirucho.sh --install-service` to [enable the Ubuntu service](#optional-ubuntu-service). Installed services, non-interactive commands and status checks skip the pause.

The first build fetches dependencies. The built application starts locally without downloading web assets or checking for updates.

### LAN and Tailscale access

Check the hostname beside **KamiruCho** on the sign-in screen and in the app header. The browser tab also shows the hostname and current section. KamiruCho reads the name from Linux when you load the page, so both LAN and Tailscale show the same name. Anyone who can reach the sign-in screen can see it. Refresh the page after you rename the server.

The first start uses `127.0.0.1:8443`. This keeps access on the server. For a new LAN installation, set `KAMIRU_ADDR` to the server's private LAN IPv4 address and port before the first start. For example, use `KAMIRU_ADDR=192.168.1.20:8443 ./kamirucho.sh start` if that is your address.

**Check your firewall before you enable LAN access or update a LAN installation.** In LAN mode KamiruCho listens on all IPv4 interfaces. This includes VPNs, public interfaces and interfaces that come online later. Allow HTTPS and WebRTC only from trusted devices. Keep the camera network private. The launcher does not change your firewall or Tailscale policy.

If you already use a LAN address, keep it. Connect the server and the viewing device to Tailscale. Run `./kamirucho.sh` and select **3 → 3** to update a running installation. Open either URL under **Access**. On the remote device, use the server's Tailscale IPv4 address with the same port. You can check the address with `tailscale ip -4` on the server. You do not need to share the camera subnet. If the page opens but video does not play, check that your firewall and Tailscale policy allow direct WebRTC media over UDP between the viewer and server.

The launcher checks the local HTTPS certificate when you start or restart through the script. It keeps the same key and adds missing local addresses. If Tailscale gets an address after startup, choose **Restart** in the launcher to add it to the certificate. A restart pauses recording and disconnects viewers. A new certificate has a new fingerprint. Verify it on the server before trusting it or replacing a saved copy in a connected app. If you provide your own certificate, include both addresses.

```sh
./kamirucho.sh status
# Default data folder
openssl x509 -in ~/KamiruChoData/certificates/tls.crt -noout -fingerprint -sha256
```

Open the URL from the status command. For a new installation, use a trusted editor to read the initial administrator password from `~/KamiruChoData/secrets/admin.initial`. Save it in a password manager and remove the plaintext copy. The server uses the Argon2id hash. Earlier installations keep their files in the original workspace until you complete the move.

## Choose the data folder

1. Sign in as an administrator. Accept **~/KamiruChoData** or enter a new or empty folder on the server. Use `~/folder` or an absolute path. The parent must exist. Use letters, numbers, dots, dashes and underscores. Keep the folder outside the source and installed software. For a custom location, the launcher links `~/KamiruChoData` to it.
2. Check the number and total size of existing local files. Select **Move data and recordings** to include them. The check covers the recording buffer, the built-in archive and the older `data/recordings` folder. External archives stay on their disks. If there are no local files, select **Set up data folder**. **Later** defers the entire move. Keep the old workspace until the move is complete.
3. Manual background mode can complete a move under your home folder automatically. For a service, a foreground process or an absolute path, follow the prompt. Stop a foreground process first. Run `./kamirucho.sh --apply-data` in the checkout as the usual operator. Check the destination and confirm. A service move needs sudo.
4. Recording pauses during the transfer. The launcher checks the database, keys and transferred files before it removes originals. It refuses to overwrite a library. Sign in again after the restart. Check your cameras and play an old clip before you remove the old checkout.

Back up the old installation with Core stopped before moving the data. New installations use the default folder from the first start. Confirm that location at sign-in or choose another. Reinstalling alone keeps an older installation in place.

| Location after setup | Contents |
|---|---|
| `~/KamiruChoData/config`, `certificates`, `secrets` | Server settings, certificate, keys and administrator credentials |
| `~/KamiruChoData/data` | Accounts, camera records, saved views, themes, policies, installed extensions, search index and optional AI accounts |
| `~/KamiruChoData/media` | Local recordings and built-in archive |
| `~/KamiruChoData/cache/models`, `updates`, `drivers`, `plugins` | Models, update packages and local extension files |
| `~/KamiruChoData/releases` | Installed executable, web files, current version and rollback builds |
| `~/.local/share/kamirucho/` | Runtime files, logs, tools and temporary build files |

After setup you can replace the source checkout. The service starts from the installed build. Use the same Ubuntu account to run the launcher from a new checkout. Explicit low-level `KAMIRU_STATE` or `KAMIRU_CONFIG` overrides keep their existing paths and bypass the folder prompt.

## Restore on another Ubuntu server

1. Stop the original with `./kamirucho.sh stop`. Keep it stopped while you copy. Use an account that can read all service-owned files. Keep the original until you verify the copy.
2. Copy the **whole data directory** to `~/KamiruChoData` on the new server before the first start. For a custom location, copy the directory that `readlink -f ~/KamiruChoData` identifies. A copy of the outer link alone has no data. Preserve internal links, permissions and executable bits. Make the receiving operator the owner. Protect the folder and backups. Anyone with the database and vault key can read camera credentials.
3. Install the Ubuntu dependencies and remount external archives at the same paths. Run `./kamirucho.sh` from a fresh checkout. Check the program path. If the CPU or system libraries differ, use **3** then **4** to rebuild. Choose **1** if the program is missing. The launcher checks the saved key and updates the built-in archive path. If the saved address is unavailable, it uses a single suitable LAN address or falls back to loopback. To select a specific private address, set `KAMIRU_ADDR` on the first launch. Verify any new certificate with `openssl x509 -in ~/KamiruChoData/certificates/tls.crt -noout -fingerprint -sha256`.
4. Use the existing login. Verify live view and playback. Install optional host dependencies for enabled extensions. Use **7** then **5** to restore a saved service preference, or **7** then **1** for a new service. Systemd registration belongs to each host.

## Find your way around

- **Live** shows your cameras. Right-click a picture or touch and hold it to manage that camera, recall a preset, review recordings, investigate activity or start a rule.
- **Recordings** has clips, a synchronised timeline, incidents and recording settings. **Investigate** opens the selected camera and time in Intelligence.
- **Intelligence** brings together search, visual search, rules, alerts, camera coverage and optional AI models. The bell opens Alerts.
- **Settings** manages cameras, plugins, drivers, users, Kamiru API access, system health and the server terminal. The available pages depend on your role.

Switching pages keeps your layout, filters and draft rule in the same browser tab. Camera references, clip IDs and search text stay out of the page URL.

## Live view

1. Choose **Add Kamiru**. Enter the camera's private IPv4 address and ONVIF port, or use **Discover cameras**. Check the address, then enter a name and the camera's local account.
2. Select **Test connection**. Verify the moving preview, then select **Save Kamiru**. A message confirms the save. The remaining results stay open above a blank form. Select the next camera or close **Add Kamiru** to return to live view.
3. Open **Layouts and saved views → All cameras** to put each live camera in the smallest grid that fits. Live supports up to 36 tiles. You can also choose a layout with a featured tile. Save arrangements by name for your account. Larger grids require more browser capacity. Drag a tile by its handle to swap it or select another Kamiru from the tile menu. Select **Save view** to restore it on reload.
4. Double-click a tile to maximise it. Use the audio, snapshot and digital zoom controls per tile. Drag a zoomed image to pan.
5. On supported heads, open **Pan and tilt** and hold an arrow. Release to stop. A focused tile also accepts arrow keys. Open the centre button for speed, a joystick, local presets and supported home controls. To aim, choose **Move towards a point** and tap the picture. This is a short approximate step. Check the image after each move. Preset movement is time limited. **Override** lets an administrator stop an active controller. **Group movement** sends a small step to each selected camera. An acknowledgement confirms receipt only.

### Presets and orientation

- Right-click or touch and hold the picture for camera actions. With the tile focused you can also press Shift+F10. **Manage camera** opens its settings for administrators. **Presets** lists the positions you may use directly from KamiruCho. Opening the list requires no camera position query. Select a position to move. Tap outside to stop.
- **Save a new preset.** Aim the camera and let it stop. As an administrator, choose **Save/Manage Presets** from the joystick’s centre settings button or the picture’s **Presets** menu. Select **Add New Preset** below the list, enter a name and choose **Save**. A message confirms the saved name.
- **Reuse a name.** You can save a preset called “Entrance” on several cameras. Each camera keeps its own angle and can save while another camera is saving. On the same camera, “Entrance” and “entrance” count as the same name. Check the camera name before confirming an overwrite. Choose **ⓘ** beside **Preset name** for help.
- **Update a preset.** Adjust the camera, let it stop, then open **Presets** and choose **Overwrite** beside the name. Check the camera and preset in the confirmation and choose **Overwrite preset**. The name and list order stay the same. Clicking the preset’s name instead moves the camera back to that saved position.
- **Manage saved presets.** Right-click or touch and hold the picture and choose **Presets → Save/Manage Presets**. As an administrator you can use the up and down arrows to change the order, choose **Rename → Save**, or choose **Delete → Delete preset**. The names in this panel are labels. Editing the list leaves the camera still and keeps recorded clips. Changes save immediately in KamiruCho. Use the back arrow to return to the preset list or movement controls. After saving from the joystick, the new preset is selected without moving the camera.
- Rename, reorder and delete work while the camera is offline if Core is reachable. **Add New Preset** and **Overwrite** need a live view and verified position support. If someone else changes the list while you edit it, use **Refresh presets** to review the current names before trying again.
- **Adjust with the controls open.** Under **Pan and tilt → Movement options**, select a preset. Use the arrows to adjust the angle and choose **Overwrite preset**. Selecting a name here keeps the camera still until you choose **Go**. Use **Save/Manage Presets** to save a different angle under a new name. Tap outside or press Escape to dismiss movement controls and stop an active move. When aiming, the next tap on the picture requests a step.
- Presets use the camera's ONVIF position feedback and absolute movement. KamiruCho stores physical directions locally with the encrypted camera record. Digital zoom is separate. The preset list starts empty. Camera vendor presets stay on the device. Check the picture after a move because positioning accuracy varies.
- If saving is unavailable, open **Presets → Check preset support**. KamiruCho checks the camera identity, position ranges and current position without moving the camera. The check lasts until Core restarts. Saving a preset keeps the verified ranges with the encrypted record. Presets work independently of firmware version.
- Before recalling a preset, KamiruCho checks the camera’s current pan and tilt limits against the saved range. If KamiruCho cannot verify the limits, it skips the move. If the limits changed, choose **Manage camera → Refresh capabilities**, aim the camera and save the angle again. A calibration change can shift the view even when the limits stay the same.
- Keep movement options open after a preset move to see how the reported position compares with the saved direction. This requires unrestricted movement access and position feedback. Core never sends an automatic correction.
- Under **Manage camera**, select **Check local connection** to verify the registered device and sample live video and audio. The result includes clock offset and position feedback when available. Use **Refresh capabilities** after a firmware change. Check internet restrictions separately at your router.
- Under **Settings → Cameras → Edit → Orientation**, select **Rotate 180°** for an upside-down installation, **Mirror left and right**, **Flip top and bottom** or **Normal**. Choose **Apply orientation**. This affects live view, snapshots, movement directions, analysis and future recordings. Existing recordings stay unchanged. Review zones and re-enable paused visual rules after a change.
- Install Recording 0.1.0-dev.5 or later for oriented capture. Changing orientation closes just that camera's current segment. There can be a short gap until the next usable video key frame. Use a player that supports MP4 display matrices.
- Under **Image settings**, read the camera's supported controls. Applying an adjustment here changes the physical camera. Check the confirmation before leaving.

### Find a camera

As an administrator, open **Add Kamiru → Discover cameras**. The server sends the requests. Discovery sends no login details and does not add a camera.

- **Local network** sends one ONVIF multicast request on the server's network. The server interface shown in the results is the sending address. Multicast usually stops at the router.
- **Other subnet** sends a separate ONVIF discovery request to each address in one private IPv4 block. Enter a network address with a prefix from `/24` to `/30`. For example, `192.168.50.0/24` covers `.1` through `.254`. Check the range and confirm. Only search networks you manage. The server needs a route to the cameras and the firewall must allow UDP port 3702 and the replies.
- **Known IPs** checks up to eight private addresses. The optional Tapo check also asks for device information on TCP port 2020. This can work when a camera ignores discovery. A login request alone cannot identify a camera. If you know the address, you can enter it and use **Test connection**.

After a search, **Other subnet** lists recent subnets with the most recent first. Select one to fill the field. Select **Search subnet** and confirm to search again. The bin button lets you forget one subnet. This keeps your cameras and recordings in place. KamiruCho stores the list in the encrypted database in your data folder.

**Add Kamiru** hides results that match a saved IP and ONVIF port. A different port on the same IP can still appear. Some cameras also report a name, hardware, location, device type and profiles. The Tapo check can add the manufacturer, model and firmware if the camera allows it. When a reply advertises another private IP, check your router's device list. KamiruCho ignores that advertised address.

Choose **Use address** to fill in the IP and port. Verify both before entering credentials. The ONVIF port defaults to 2020. Core checks device identity and reads same-device H.264 and HEVC RTSP profile addresses. Use **Settings → Cameras → Edit → Refresh capabilities** for cameras registered with an earlier version. The edit screen also supports renaming, testing new credentials and removal. Removing a camera disconnects it and retains history under the existing retention policy.

Audio monitoring currently supports PCMA. Camera-side RTSP and ONVIF traffic is unencrypted. Keep cameras isolated and never forward camera ports to the internet.

### Where camera settings live

Open **Settings → Cameras → Edit** or right-click a picture and select **Manage camera**.

| Setting | Where it lives | What happens when you reconnect |
| --- | --- | --- |
| Name, orientation and PTZ presets | KamiruCho | The same identified camera keeps its name, display adjustment and saved positions. |
| Recording schedules, quotas, retention and camera exclusions | KamiruCho | Previously saved policies remain attached to the camera. Check recording assignments after removal. |
| Supported image controls and writable driver settings | KamiruCho keeps the desired value. The camera applies it to its picture or hardware. | After you save a recognised camera again, Core checks supported values and restores differences when authorised. |
| Device model, installed firmware, available stream profiles and read-only states | Reported by the camera | Refresh capabilities after a change. |
| Wi-Fi | The camera stores the connection. KamiruCho keeps the name and time of the last verified switch encrypted locally. | The Wi-Fi passphrase is never saved by KamiruCho. Every switch requires confirmation, including after a reset. |
| Account details, driver permissions and certificate approval | Encrypted login and local access settings in KamiruCho | Removing a camera clears login credentials and device trust. Authorise access again after adding it back. |

A reset may require setting up the camera's local account again. Use **Add Kamiru**, or change the connection of the existing camera. Check the moving preview and the recognition message before saving. Core checks the device identity and model. Reusing an address alone cannot restore another camera's settings.

**Applied on the camera** compares each saved choice with the last camera reading. Reading factory defaults leaves your settings intact. Select **Restore now** after checking access, a replacement certificate or a changed range. **Stop restoring** forgets that desired value and leaves the device unchanged. Physical tracking may move a camera. Privacy mode is read-only. Review positions and areas if the camera has moved.

### Switch one camera to another Wi-Fi network

1. Sign in as an administrator. Right-click the picture, choose **Manage camera** and select **Switch Wi-Fi**. This checks the registered camera’s identity, firmware and local capabilities. Opening the settings page alone does not request Wi-Fi information.
2. For [ONVIF wireless management](https://www.onvif.org/specs/2106/ONVIF-Core-Spec-v2106.pdf#page=47), check the HTTPS certificate fingerprint on a trusted network. Choose **Trust once**. Core requires one active wireless interface with a single infrastructure profile. It leaves IP addressing and other interfaces alone. Video or pan and tilt support alone cannot establish Wi-Fi access.
3. Use **Scan from camera** when offered or enter the exact network name. Choose a reachable WPA2-Personal network with AES. Enter its passphrase in the local interface. Core accepts a UTF-8 network name of up to 32 bytes and an 8–63 character printable ASCII passphrase. No network is preselected.
4. Choose **Review change** and check the camera and both network names. Confirm **Switch Wi-Fi** once. Live video and recording may pause on this camera. Keep the old network available. A bad passphrase or an unreachable network can require physical access to the camera.
5. Let the camera rejoin, then choose **Verify connection**. An acknowledgement alone cannot prove that the camera joined. If the device requires a restart, arrange that separately. If DHCP assigned a different address, choose **Reconnect at a new address**, enter the local camera account and check the preview. Keep the existing camera entry to preserve its history and assignments.

No command runs again on a page reload. If you lose the page, check the camera’s current network before attempting any further change. The control does not change the server’s Wi-Fi, access point, router rules or internet access. The Kamiru API cannot manage Wi-Fi.

The [Tapo driver](#optional-tapo-driver) offers another route on some firmware. A camera that lacks a compatible local management interface must be configured separately. KamiruCho cannot join a new, unregistered camera to its first network.

## Windows layout

Select **Windows** beside the grid buttons. Drag an unzoomed picture or its top grip to move it. Drag a border or corner to resize. Release at an edge for half the workspace or in a corner for a quarter. The highlight previews the result. Press Escape to cancel a drag.

- Use the title buttons to minimise, maximise, restore or close a window. Select a minimised camera in the dock to restore it. Closing a window clears that window only. Recording and camera registration continue.
- Select a camera name below the workspace to bring it forward and choose a snap position.
- Focus a window and use Shift + arrow keys to snap. Unmodified arrows still control physical movement.
- Double-click to maximise or restore. When digitally zoomed, drag the picture to pan and use the header to reposition the window.
- Use **+** below the workspace for another window, up to 36. **Arrange windows** resets their positions. **Save view** stores the grid or windows layout, relative sizes, minimised windows and stacking order.

## Users and access

### How long to stay signed in

On your own device, select **Keep me signed in** before you open live view. The sign-in page shows the number of days. Use the same browser profile and server address when you return. Anyone with access to that browser can use your account. Leave the box unchecked on a shared device.

As an administrator, open **Settings → My account → Sign-in duration**. Choose the durations and select **Save durations**. These settings apply to all accounts on this server from their next sign-in.

| Choice | Duration | When KamiruCho restarts |
| --- | --- | --- |
| Standard sign-in | 1, 4, 8, 12, 24, 48 or 72 hours. The default is 8 hours. | Sign in again. |
| Trusted browsers | 7, 30 or 90 days. The default is 30 days. | You stay signed in until the expiry time. |

The clock starts at sign-in. Watching live video does not extend it. Select **ⓘ** beside a choice for details. To remove all saved sign-ins, set **Trusted browsers** to **Off**, save and confirm. This signs out every trusted browser immediately, including yours if you selected **Keep me signed in**.

Open **My account → Signed-in sessions** to check the sign-in and expiry times. To remove access from a lost device, select **Sign out session** on its row. To end access on this browser, use **Sign out**. Changing your passphrase signs you out everywhere. The server terminal still disconnects after 15 minutes without keyboard input.

### Viewer access

Sign in as `admin`, open **Settings → Users**, and choose **Add viewer**. Assign View, Listen, Move, Speak, History, Export and Delete separately. Speak requires a compatible driver. Expand the movement row to set an expiry or restrict access to named KamiruCho presets. Deleting a preset or overwriting it with a different direction revokes movement grants for that target, even if the name stays the same. To approve the new direction for a restricted viewer, edit the viewer, expand **Move**, select the preset and choose **Save access**. For a paired app, grant the new direction when pairing again. Free movement permissions stay in effect. Avoid movement grants where a view must stay fixed. Viewers can save their own layouts and take snapshots from permitted feeds. Editing an account ends its sessions. Deleting it removes its layouts. Use **My account** to rotate a password or end another session. A change signs the account out on all devices. The database stores the new hash, which supersedes the bootstrap credential.

## Server terminal

1. Sign in to KamiruCho as **admin** over trusted HTTPS. Verify the server certificate before you enter a Linux password.
2. Open **Settings → Terminal**. Enter your regular Linux username and select **Connect**.
3. Enter your Linux password at the SSH prompt. The password stays hidden while you type. The session has the same permissions as that Linux account.
4. Use **Disconnect** or type `exit` when you finish. Leaving the page, signing out, revoking the session or 15 minutes without keyboard input also disconnects the terminal.

The terminal connects only to OpenSSH on `127.0.0.1:22` on the KamiruCho server. The browser uses the existing HTTPS port and a secure WebSocket. You do not need to expose port 22 to the LAN or Tailscale. Keep your firewall and SSH access rules in place. A reverse proxy must pass the original host and allow WebSocket upgrades.

The server needs the OpenSSH client, a running SSH service with its standard Ed25519 public host key at `/etc/ssh/ssh_host_ed25519_key.pub`, and a local interactive account with UID 1000 or above. Direct root and service logins are blocked. The SSH service must allow password or keyboard-interactive login for this account from loopback. If the server requires SSH keys, keep that policy and use your usual SSH client. KamiruCho does not install or reconfigure the SSH server.

Linux credentials and terminal data pass through the running KamiruCho server. KamiruCho records session events only. The Linux account's normal shell history, SSH logs and audit policy still apply. Commands can change the server or stop recording. Restarting KamiruCho also closes the terminal.

## System health

Open **Settings → System health** as an administrator to check uptime, memory, free disk space, signed-in users and stream activity. A camera with no current consumer is idle. **Input gaps** counts breaks in each incoming stream's packet sequence. **Preview drops** counts data lost while producing or sending browser video. If video timestamps advance by more than 500 ms between pictures, the panel shows the count and longest interval at the input and after parsing. A long interval can occur with consecutive packet numbers. A very low frame rate can also produce long intervals. An A/V offset compares the latest audio and video timestamps. It can change as packets arrive. The diagnostics download includes aggregate counters and stream indices. It excludes camera names, addresses, footage and raw logs. The audit list keeps recent activity with logical camera identifiers. Select **KamiruCho updates** to open the administrator update page.

## Optional Ubuntu service

Start in manual mode once to initialise the configuration. Run the launcher as the same ordinary operator. It requests sudo for privileged steps. The status command reports activity and counters. The subscription count includes tile and plugin consumers. Both the data and installed software folders must be available at boot. A move from the old service account uses Linux file ACLs.

```sh
./kamirucho.sh --install-service
./kamirucho.sh doctor
./kamirucho.sh status
```

The launcher builds an optimised release. One system service at `/etc/systemd/system/kamirucho.service` runs under the ordinary Linux account that installed it. It can start at boot before you sign in. No separate update service is installed. Manual and service modes share the database and keys.

The service can write to the KamiruCho checkout, build cache, installed releases and application data. Use dedicated folders. The service keeps its home directory restrictions, read-only key and certificate mounts, and the block on gaining new privileges. It can read the Rust tools under `~/.rustup` and `~/.cargo/bin` if present. The web process now has the same Linux identity as the installer. Limit administrator access to people you trust with updates.

### Switch an existing service to your account

Existing installations that use the separate `kamirucho` Linux account keep working. To enable web updates, open a separate server terminal as the original installer. Do this when a short recording gap is acceptable.

1. Run `./kamirucho.sh` in your checkout. Choose **3 → 3** to install this version on a running server. Quit the menu.
2. Run `./kamirucho.sh --use-my-account`. Check the account and checkout. Press Enter to cancel or enter **y** to continue. The launcher uses sudo for this change. It restores access to files owned by the old service and replaces the same registration. It keeps the old Linux account, data, keys and boot preference. A running service restarts. A stopped service stays stopped.
3. Run `./kamirucho.sh status`. Sign in again and open **Settings → Updates**. If the service did not start, check the registration and previous build from the launcher.

If you move the source checkout to a different path, run `./kamirucho.sh --use-my-account` from the new checkout to update the service path. For a manual installation, restart once from the new launcher. A foreground or custom low-level launch does not support web updates.

### Recover an incomplete service

A legacy installation can leave a registration tied to a deleted checkout. Clone the source again at the same path to recover it. Run `./kamirucho.sh` as the usual operator. Select **9** to review the available actions. The explicit `start` command also keeps the original service recovery prompts.

| Key | Action | Direct command |
|---|---|---|
| 9 then 3 | Repair the generated service settings or rebuild the missing release. Keep the existing database, accounts and keys. | `./kamirucho.sh --repair-service` |
| 9 then 4 | Disable and remove the service registration. Keep the workspace files. | `./kamirucho.sh --uninstall-service` |
| 9 then 5 | Start a new installation in an empty workspace. Initialise Core, then install the service and enable it at boot. | `./kamirucho.sh --fresh-service` |
| Q or Enter | Quit without changes. | |

If the service is running, the launcher shows its process ID. After you choose an action, enter **y** to let the launcher stop that instance. Press Enter to cancel. Stopping interrupts recording and disconnects viewers. If you still need files from a deleted installation, cancel before stopping the process.

For **9** then **5**, enter the server’s private IPv4 address and port to listen on all IPv4 interfaces. Enter alone accepts the displayed address. The default is `127.0.0.1:8443` for access from the server. Fresh checks for saved data, keys, releases and recordings. It builds and verifies the replacement before it stops the old service. It installs under `~/KamiruChoData` and starts at boot. Sign in to [choose the data folder](#choose-the-data-folder).

For the direct Fresh command, set `KAMIRU_ADDR` first to use a LAN address. Unattended recovery cannot stop a running instance. If the service or registration changes during setup, run the launcher again to review its current state.

Use `./kamirucho.sh --uninstall-service` to stop Core and remove service registration. Installed releases, protected configuration and data remain on disk. Run `./kamirucho.sh start` to resume manually.

## Operation

```sh
./kamirucho.sh status
./kamirucho.sh logs -f
./kamirucho.sh stop
./kamirucho.sh start
./kamirucho.sh restart
```

In `./kamirucho.sh`, press **3** for updates or **6** to restart. Press **R** to refresh or **Q** to leave the app as it is.

Restarting briefly interrupts viewing and recording. After Core is ready, the launcher waits up to one minute for a new completed clip from each camera set to continuous recording. Scheduled and event recordings can be idle. If this check fails, the launcher returns exit code 2 and leaves Core running. Inspect **Recordings → Settings** before restarting again.

- In `./kamirucho.sh status`, **continuous** counts continuous assignments. **confirmed** counts those whose current writer has saved a clip within the last minute. **overdue** counts all active recording jobs without a completed clip for at least a minute.
- `./kamirucho.sh --update` checks the tracked main branch, asks before fast-forwarding and prepares the build. For the project repository, the launcher checks that the release archive matches the fetched Git commit, including every tracked file and executable bit. Local development mirrors rely on the operator’s trust. Use a clean checkout. Non-interactive runs defer new commits.
- `./kamirucho.sh --update --force-restart` restarts a running app only if the update requires it. The fast-forward still requires confirmation. Use `./kamirucho.sh restart` for an unconditional restart.
- `./kamirucho.sh --no-update` starts or reports status without a remote check.

To check a downloaded archive, run `./kamirucho.sh --verify PATH_TO_ARCHIVE` in a trusted checkout that contains the release commit in its current history. It prints the matched revision and archive SHA-256. Core releases use no signing keys. The checks catch file damage or a mismatch between the release and Git. Anyone able to replace both on GitHub could supply a matching pair. Review the source before you approve an update.

**Switching from a launcher up to dev.29** requires one manual fast-forward because those launchers expect signature files. From a clean Core checkout on `main`, fetch `v0.1.0-dev.30` and inspect the changes before merging.

```sh
git fetch origin tag v0.1.0-dev.30
git diff HEAD v0.1.0-dev.30
```

After review, run `git merge --ff-only v0.1.0-dev.30`, then `./kamirucho.sh build` and `./kamirucho.sh --force-restart`. Confirm fresh saves before updating extensions. Later releases use the standard launcher update. Install Recording dev.11, Intelligence dev.6 and Tapo dev.4 or newer with Core dev.30 or later.

**Publishing Core** is automatic for pushes to `main`, including Kido updates. The source workflow builds the archive from Git, checks its contents, publishes a GitHub prerelease and downloads the file again to verify it. If the development version already belongs to another commit, the workflow advances the development number in `Cargo.toml` and `Cargo.lock` with a fast-forward commit. It leaves old tags in place. To retry, run **Publish source release** on `main` in GitHub Actions.

For a manual release, build the archive from the exact release commit with the version from `Cargo.toml`. Omit the leading `v`.

```sh
version=0.1.0-dev.40
git archive --format=tar.gz --prefix="KamiruCho-$version/" -o "KamiruCho-$version.tar.gz" HEAD
```

Attach that file to the GitHub release tagged `v$version` at the same commit. Upload only this archive. [Extension packaging](EXTENSIONS.md#build-and-release) works separately.

These commands operate on the source checkout. Service builds are prepared separately and verified against their local checksums before activation. If startup checks fail the launcher attempts to restore the previous build. Use `./kamirucho.sh --rollback` for a compatible previous service build. This switches the binary and web bundle only. Incompatible state, including account changes that a previous build cannot enforce, prevents activation. Back up data before migrations. Core updates from source require a trusted checkout.

Rebuild after changing source. Restart to load the new binary and web bundle. A restart interrupts live view and ends standard sign-ins. The manual instance does not automatically start after a reboot.

## Plugins and drivers

**Settings → Plugins → Installed** lists Recording and Intelligence together when both are installed. Each entry shows its status, version and camera count. Select **Recording settings** for recording schedules and storage, or **Camera coverage and settings** for Intelligence. **Settings → Drivers** lists camera drivers separately.

When updating from the standalone search plugin (Intelligence 0.1.0-dev.1), remove that version in the old interface before updating Core. Recreate any optional model connections after installing the consolidated package. The standalone analysis and rule workers are retired in this release. Review the camera selection and archive choice before enabling the new package.

Choose **Settings → Plugins → Discover** or **Settings → Drivers → Discover** to list local packages or search GitHub by topic. **Add** accepts a .kcp file or a GitHub repository URL. For a private repository, supply a read-only token for that repository. Core uses it for one lookup.

Review the package source, dependencies, resource limits and permissions. The file SHA-256 can be compared with a checksum obtained separately. Core also checks the embedded payload checksum and compares GitHub downloads with the release asset digest. The manifest declares the publisher and update repository. Those labels and checksums cannot prove who made a package. Install only from sources you trust, especially when granting access to cameras or stored video.

Run `./kamirucho.sh --prepare extensions` for the optional worker dependencies. An installation checks the worker without camera access. Use **Assignments** to select cameras and **Installed** to configure and enable the extension. **Stop** lasts until Core starts again. **Disable** survives a restart. **Updates** checks each repository on request. Review and approve changes before activation. Restoring a previous version keeps compatible settings. Removing an extension clears assignments. You can retain its settings for a future installation.

See [Extension API 1](EXTENSIONS.md) for worker development, package limits and source validation. [Web licences](THIRD_PARTY.md) list the bundled client libraries.

### Optional Tapo driver

With Core 0.1.0-dev.31 or later and Tapo driver 0.1.0-dev.4 or later, administrators can check camera firmware under **Settings → Drivers → Tapo**. Select **Check firmware** for one assigned camera or **Check all firmware**. Expand a result to see the running build, date and TP-Link release notes. The driver supports firmware checks on C210, C225, C260 and TC70.

Cameras need local ONVIF access. Only the server needs internet access. It looks up public pages by model and hardware revision. Opening the list reads the last comparison from KamiruCho. After an upgrade, **Previous driver** identifies a saved comparison for the same camera and registered firmware. Updating or rolling back the driver cancels old download links. Use **Check firmware** to refresh the comparison. A published release may belong to another region or still be rolling out. If TP-Link links a matching newer ZIP for a confirmed region, the administrator can download it. The server never installs camera firmware. See the [driver guide](https://github.com/effishen/KamiruCho-Driver-Tapo#check-camera-firmware).

Install the [Tapo driver](https://github.com/effishen/KamiruCho-Driver-Tapo) through **Settings → Drivers**. Choose **Assign cameras**, select the cameras, then **Back to Installed → Enable**. Each assigned camera shows its stream check availability and the last known settings access. Viewing this list makes no camera sign-in attempt.

Choose **Manage** next to a camera, then **Check streams** for video format, bitrate, PCMA audio, viewing recommendations and storage estimates. The driver samples existing profiles without recording. Live video, pan and tilt, presets and rotation work independently of this driver.

Local device settings are optional. Review the certificate on a trusted network and choose **Check compatibility**. This requests the settings protocol without a Tapo sign-in. Use **Read camera settings** if offered. Some local Camera Accounts support standard streaming only. KamiruCho does not request TP-Link cloud credentials or vendor presets. A failed account check pauses attempts for 15 minutes.

Compatible devices can report the status light, infrared mode, tracking and privacy status. Changes require privacy mode to be off, permission to edit and confirmation. Tapo driver 0.1.0-dev.2 adds weekly estimates to **Check streams**.

With driver 0.1.0-dev.5 and Core 0.1.0-dev.32 or later, enable **Allow individually confirmed Wi-Fi switches** in the driver and save. The option starts off and is independent of general camera edits. Use **Manage camera → Switch Wi-Fi → Open Tapo controls** to verify the certificate, check compatibility and read settings. TC70 exposes a privacy check for this workflow. The driver cannot use TPAP or a rejected settings login.

If **Scan using Tapo** is available, confirm a local scan and choose a listed network. Treat this route as experimental. A camera can permit a scan and refuse the join after initial setup. [TP-Link’s rollout](https://community.tp-link.com/en/smart-home/forum/topic/874208) varies by hardware and firmware. The driver cannot add support to the camera firmware.

## Video quality

**Auto** selects the smaller stream for small tiles when available. Enlarged views normally use the main stream. If it stalls and a smaller stream is already arriving, Auto can use it while the main stream recovers. Auto also follows a recorder using the smaller stream. Choose a specific stream under **Quality** to override this behaviour for the live tile. This can increase network traffic. The listed resolution describes the camera source. Check **System health** for the codec detected on the stream.

**Waiting for camera** means the browser is connected while Core waits for fresh video. A camera that stops sending frames can still leave a gap in playback. No image is repeated to fill it.

Core forwards H.264 video directly. For HEVC, it shares one local H.264 conversion per active browser profile at up to 1080p and 20 fps. Conversion uses CPU. Choose the low profile if several large streams strain the host. No browser conversion runs for recording alone.

## Recording and playback

Use Recording 0.1.0-dev.11 or later for automatic indexing and the full range of retention settings. Update Core first. New recordings and archive copies keep the source video resolution. Standard playback uses a local H.264 preview of HEVC video at up to 1080p. These previews include a keyframe at least every four frames so you can change speed or direction without a long decode from the previous keyframe. Larger clips can take a few seconds to prepare. Use the original export for full resolution with a compatible player.

The Recording adapter requires Bubblewrap with user namespaces, Python with SQLite and GStreamer bindings, GStreamer libav and FFprobe. On Ubuntu install the additional packages with `sudo apt install bubblewrap python3-gi gir1.2-gstreamer-1.0 gstreamer1.0-libav ffmpeg`. Existing services from older releases need one launcher uninstall and install to register the new storage grants.

1. Use `./kamirucho.sh --prepare recording` to check the optional host dependencies. Sign in as administrator and open **Settings → Plugins**. Use **Discover** to inspect packages in `updates/` or search the public GitHub topic. Use **Add** to select a .kcp file from the [Recording releases](https://github.com/effishen/KamiruCho-Plugin-Recording/releases). GitHub checks are optional.
2. Review the requested permissions. Core checks the package checksum, capabilities and API compatibility. Source checkouts in `plugins/` and `drivers/` are never run directly.
3. Select cameras in **Recordings → Settings**. Expand each assigned camera to set a schedule, event duration, quota or individual retention. Times follow the server clock. Choose audio and the default retention. **Expire locally** removes unprotected recordings after the chosen window, initially 7 days. **Keep locally** prevents automatic deletion. Choose **Start recording**. The service can record when the browser is closed.
4. Open **Recordings** for camera and date filters, protected clips, playback and MP4 export. Under **Settings → Users**, grant History, Listen, Export and Delete separately. A history-only user can review a camera without live access. Without Listen, Core strips audio before playback and download. Clips normally close after about 20 seconds.
5. Review the update under **Settings → Plugins → Updates**. Updating while recording restarts the writers briefly. Confirm a fresh save for each camera afterwards. Rollback keeps the existing catalogue. Removing the plugin preserves recordings and stops automatic retention.

For cameras with two profiles, **Recordings → Settings → Recording quality** controls future clips per camera. The setting stays in KamiruCho. Changing it restarts only the affected writer when other recording settings stay the same.

| Choice | When to use it |
| --- | --- |
| **Main stream** (default) | Keep full detail. A congested connection can leave gaps. |
| **Adaptive** | Start on the main stream. If video stops or takes too long to start, record the smaller stream. Core checks one camera at a time and waits for stable video before returning to the main stream. If the smaller stream stalls during a check, Core stops the check and waits longer before trying again. |
| **Low bandwidth** | Stay on the smaller stream. Auto live tiles and Intelligence can share that connection. This saves bandwidth at the cost of fine detail. |

Adaptive normally waits at least 90 seconds before checking the main stream. The smaller stream must have delivered video consistently for the last 30 seconds. If it stops delivering video entirely for 45 seconds, Core can check the main stream sooner. In both cases, Core requires at least 12 seconds of advancing video on the main stream before switching back.

The source and resolution appear under each assigned camera. Changes between profiles start a new clip and can leave a short gap. A clip finalised during a disconnect contributes to the last save time. After reconnection the new writer must save its own clip for confirmation.

With audio selected, **Recordings → Settings** warns when a camera starts recording video without sound or switches to video only after a sustained audio interruption. Recording 0.1.0-dev.9 continues saving video while it waits. When compatible audio arrives, it starts a clip with sound at a usable key frame. Earlier video-only clips stay silent. The warning tracks whether the recorder has an audio track. It cannot tell whether a microphone is muted or whether sound is audible.

For automatic expiry, choose **Expire locally**. Select 1, 3, 7 or 14 days and choose **Apply changes** if already recording. Check individual camera limits and quotas. Pinned clips and incident holds can extend storage use. **Keep locally** disables automatic deletion even if a number is saved.

Under **Camera recording**, each active camera shows when the recorder last saved a clip. A reconnect needs a new save to confirm recovery. If you see **Check clips**, review the camera connection, storage space and recent playback. The save check uses the recorder’s acknowledgement. It does not decode the file or check an archive copy.

The daily and weekly estimates use the size and duration of completed clips from the selected cameras. They assume continuous recording. Free days assume no expiry and exclude reserved space. Allow extra space for changes in scene activity, light and audio.

Run `./kamirucho.sh plugins` for the local source inventory and verified installed version. The running service uses the installed copy. It grants the worker access to the recording buffer in `media/recordings/` and passes assigned streams through a local pipe. Workers have no network access or camera credentials.

### Optional archive

1. Open **Recordings → Settings → Storage → Add archive location**. Use the suggested local folder in `media/archive`, or enter an existing dedicated folder on a mounted disk. Files on the same disk as `media/recordings` still consume space there.
2. For a NAS, mount the share on Ubuntu under `/mnt` or `/media` and give the service account read and write access to a dedicated directory. Select SMB / Samba, NFS or another supported mount such as SSHFS. Use the Linux path. Ubuntu manages the mount and credentials. Use secure transport and volume encryption as needed.
3. Click **Test location**, then **Save location**. The check creates, verifies and removes a small random file. Saving does not copy recordings.
4. Select **Copy to archive**, set the local retention window and start recording or apply the settings. This also queues existing clips. Core pairs the directory with the catalogue. An expired local copy is removed only after the archive file and its metadata pass verification. A missing volume pauses archiving. Unverified local clips stay on disk. Local-only expiry is blocked after pairing.

Use an empty directory with durable sync and atomic hard links or no-replace rename. Files are plaintext. Back up the catalogue and keep the hidden volume marker. To move a paired archive, pause copying and transfer the entire folder with its hidden files. Use **Manage** to test and save the new path. For a directory outside the permitted locations the operator can use `./kamirucho.sh --grant-archive DIR`. Apply a launcher grant by restarting manual mode or reinstalling the service through the launcher.

### Investigations

Open **Recordings → Timeline** to see the last 15 minutes. The playhead starts one minute back, so the recorder has time to close the clip. Opening the timeline from a clip or a search takes you to that point instead.

- Select **All cameras** to review every camera you have History access to. The timeline starts with up to four. Select individual cameras to change the group. On a phone, tap **Cameras** to open the list and tap a picture’s name for its controls.
- To go back, drag the recording tracks to the **right**. Release to load the new time. **Earlier** and **Later** move by the selected interval. You can also enter a date and time in your browser’s local time zone or choose **Latest clip**.
- Click a track or drag the white playhead to scrub all views together. Use the mouse wheel over the tracks or the **−** and **+** buttons to change the time range. This keeps the selected time. Green marks recordings, gold marks protected clips and red marks faults.
- On a small screen, scroll the pictures to see more cameras. Use the arrows above the camera names to see more tracks. With the playhead selected, use the left and right arrow keys to step frames. **Page Up** goes to the previous interval. **Page Down** goes to the next one.

Select **Reverse play** beside **Play timeline** to go backward at the selected speed. Press the active button to pause or the other button to change direction. Reverse plays silently. At 4× and above, silent views use a series of seeks timed to the shared playhead. The selected audio view can play forward with sound from 0.25× to 8× where supported. The browser and decoder determine how many frames you see.

The timeline prepares adjacent clips as you play. At up to 8× the shared clock can wait for another camera to catch up. A buffering label identifies the last frame held during a slow handoff. Gaps have a **No footage at this time** message. **Retry** reloads a clip that failed. Use **Open clip** for a closer look. Playback leaves original recordings and exports untouched.

At 4× or faster with multiple cameras, the timeline can play HEVC directly if your browser reports efficient decoding. Otherwise the server prepares H.264 previews at up to 960 × 540 pixels. The selected speed applies while the timeline is moving. If you see frequent buffering, try fewer simultaneous views or a lower speed.

To speed up reversing over recent footage, Core can keep up to 24 of these converted previews in memory for up to one minute. The shared limit is 48 MiB. Each preview belongs to one sign-in session. Core checks your current access and verifies the original on every request. A missing or damaged original remains unavailable.

In **Recordings → Clips**, start playback to continue through nearby recordings from the same camera on the current page. Contiguous clips load ahead while you watch. A short buffering notice can appear between them. Switching cameras clears the old picture and leaving the page pauses playback.

Select clips and open **Incidents** to protect them with a title and notes. Releasing an incident restores normal retention and leaves independent pins intact. **Evidence & redaction** can mute audio or black out a fixed area throughout the selected clips. Check each view before exporting. The original files stay unchanged. Keep downloads private.

Evidence ZIP files contain a JSON manifest, SHA-256 hashes, Ed25519 and ML-DSA-65 signatures and DER public keys. Verify both signatures over the exact manifest bytes and compare every exported file with its hash. Compare the signing keys with a trusted reference obtained separately from the installation. Keys bundled with an export alone cannot establish its origin. An export records what the installation produced, without proving that a scene is authentic.

```sh
for alg in ed25519 mldsa65
do
    openssl pkeyutl -verify -pubin -keyform DER -inkey "$alg.der" -rawin \
        -in manifest.json -sigfile "manifest.$alg.sig"
done
```

## Intelligence

Use [Intelligence](https://github.com/effishen/KamiruCho-Plugin-Intelligence) 0.1.0-dev.6 or later for local visual search, questions, rules and alerts. One installation covers all of them. A language model is optional.

1. Run `./kamirucho.sh --prepare motion` for change detection or `./kamirucho.sh --prepare vision` to include the optional object model. Install the package under **Settings → Plugins** and select **Set up Intelligence**.
2. Choose **Local recordings only** or **Include archives**, then enable Intelligence. Existing and new cameras are included by default. To opt a camera out, clear its checkbox in **Intelligence → Coverage**. Its active rules pause.
3. With Recording installed, eligible local clips enter a background queue. Coverage shows separate local and archive percentages, pause, resume and retry controls. Each percentage counts completed clips in the latest inventory. A full queue can take time to process. Restarting resumes from completed clips.
4. Open **Search** to ask about events in English. Try “Which camera first saw a dog today?” or “When was a bicycle last seen?” Select **Open recording** to play the match. Use **Visual search** to draw a region, compare appearances or reanalyse clips in more detail. Select a match to open the recording at that moment. Sampling can miss short events. Check the original footage.
5. Under **Rules**, create a schedule, camera outage, movement or object rule. Test it on history before activation. Recording actions need Event mode on that camera. **Alerts** shows the shared administrator inbox.

Use **Intelligence → Coverage → Manage plugin** or **Settings → Plugins → Intelligence** for plugin controls. To turn Intelligence off across restarts, select **Disable**, then confirm **Disable Intelligence**. Detection, indexing, search and rule processing stop. Settings, existing results and recordings stay in place. **Stop** is temporary until you restart the plugin or Core. **Remove extension** is separate. Check what will be kept or deleted in the confirmation dialog. Choose **Cancel** or press Escape to leave the current state unchanged.

“First” and “last” search completed, indexed recordings in the selected period across included cameras. Archive results require permission in Coverage. The answer shows the first or last matching sample in browser time. **Later samples** moves forward from the earliest results. **Earlier samples** moves back from the latest. An ordinary activity search also includes live observations that may have no recording. Choose **Edit question** to refine the search.

For **When did you first see a person?**, the built-in search favours strong detections and those with movement in the same place. Choose **Include uncertain detections** to review weaker matches, including stationary objects that may resemble people. With object detection enabled, a background pass checks short passages in recordings with localised movement after routine indexing. **Coverage** shows its progress separately. An earlier match can appear as more clips are checked.

Ask **When did the lights turn on?** or **When did the lights go off yesterday?** to find sustained changes across each camera’s image. Select a group to compare close results. Use **Review 10 seconds earlier** to see the lead-in on the timeline. The time is a sample estimate. Daylight, exposure and night mode can look like a light switch. A small lamp, a short flash or a gap in the recording can be missed.

Search and history windows default to 7 days, with choices of 1, 3, 7 or 14 days. Date filters can reach older indexed recordings. Live observation history expires independently of the clips. Turning archive indexing off removes archive-only matches from search and leaves archive files intact. The recording policy controls which clips are stored and for how long.

### AI Models

As an administrator, enable Intelligence in **Intelligence → Coverage**, then open the last tab, **AI Models**. The built-in engine is selected for every activity on a new installation. Detection, indexing, search and rule checks run locally. Extra models are optional. Choosing one never starts a background upload.

| Activity | Built-in engine | Optional model |
|---|---|---|
| Search results | Summarises matches and coverage | Explains the text you review under **Explain result** |
| Alert explanations | Shows the trigger and evidence | Interprets the text you review under **Explain alert** |
| Camera stills | Shows the latest local sample and detections | Answers a question about a single previewed image on a trusted local server |

1. Select **Add model** and choose a source. For **Local server**, use the private IPv4 address and port or the API base URL of an OpenAI-compatible server such as oMLX. Include `/v1` if you like. Enter an API key only if required. KamiruCho requests the list of model names automatically. If listing is unavailable, enter the model ID manually.
2. Choose the model, optionally change its display name and press **Save model**. For an image-capable local model, also check **Allow selected still images**. Add a separate entry for each model you want to use. You can keep four entries.
3. Set **Model by activity**. Each choice is saved separately. Use **Send test greeting** for a short test without camera data. Removing a model returns affected activities to the built-in engine.
4. In Search or Alerts, open an explanation, check the destination and edit the details before selecting **Send text only**. For a still, use **Review a still → Preview still**. Check the picture and destination before selecting **Send this still**. Previews expire within 45 seconds. No clips or audio are submitted through AI Models.

A bare address uses HTTPS. The default HTTPS port is 443. Other ports must be 1024–65535. Use TLS 1.3 and a trusted certificate, or verify the optional public key pin independently. For plain HTTP specify the scheme and a high port. A private LAN connection requires explicit approval before any lookup or request. Anyone able to observe or alter the traffic could read or change your key, questions, stills and replies. Changing the address clears approval. Loopback HTTP is available on high ports.

**Kamiru API** app permissions are separate. Only a local model approved for stills is eligible for a cropped question from an app. A permitted app can submit that crop without a dashboard preview. Review each grant and the destination's retention policy.

#### Optional account sign-in

Use `./kamirucho.sh --prepare ai` to install both official CLIs. Use `--prepare claude` or `--prepare codex` to install only one. The launcher downloads the vendor executables separately for x86-64 or ARM64 Linux and checks the SHA-256 digests pinned in this release. Use a version of bubblewrap with `--bind-fd`, `--ro-bind-fd` and `--as-pid-1`. Rerun the prepare command to verify or replace a mismatched version.

- Select **Claude Code** and **Sign in with Claude**. Open the official page in a new tab. Return its authorization code to the same KamiruCho sign-in panel. Choose the account default or a Claude model family. See the [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference).
- Select **ChatGPT via Codex** and **Sign in with ChatGPT**. Enter the displayed device code only on the official OpenAI page. Some accounts require [enabling device code sign-in](https://developers.openai.com/codex/auth/). The choices come from the installed Codex catalog. Availability depends on your account.

The official programs manage their own sign-ins. No API key is needed for either account. Usage limits and charges depend on the provider and plan. These accounts are available to administrators of this installation for reviewed text requests. Do not share the account directories. Provider software and terms apply separately to these optional downloads.

Use **AI Models → Cloud sign-ins** to check an account or sign out. Signing out removes its saved models. Removing a single model or removing Intelligence keeps the CLI sign-in. Sign out before removing the plugin if you also want to disconnect the account.

## Kamiru API for external apps

Use Core on its own to share selected camera views with trusted apps over HTTPS.

1. Open **Settings → Kamiru API** and select **Enable API**. The API starts disabled on a new installation. KamiruCho remembers the switch across restarts.
2. Select **Pair an app**. Set the app name. Leave **Until revoked** selected for a trusted app or select **30 minutes**, **1 hour**, **24 hours**, **7 days** or **14 days**. Select cameras and give each view a name. New views share the centre quarter of the picture at two frames per second, without sound.
3. Use **Preview camera** to check the visible area. Drag to crop or enter the edges. Review **Additional permissions** before granting recordings, clip audio, archive access, object detection, model questions or movement.
4. Select **Create pairing code**. Enter it in the app once within five minutes. Timed access starts at code creation. Calls and reconnects do not extend it. Use **Connect an app** for the server address and public certificate. Verify the server on a trusted connection before sharing a code.
5. Use **Revoke this camera** to withdraw one view from a multi-camera app, **Revoke** for the whole app or **Disable and revoke all** to stop sharing. A restart cancels unused codes and closes open views. Paired apps can reopen permitted views with their saved tokens until access expires or you revoke it. Camera registration, live layouts and recording continue independently.

A crop follows the picture if the physical camera moves. Clip audio can include sounds from outside the picture. Changing a camera's connection or orientation revokes access to that view. See the [Kamiru API guide](KAMIRU_API.md) and [Python client](kamiru_client.py).

## License

GNU GPL version 3. See [LICENSE](LICENSE) and [third-party notices](THIRD_PARTY.md). Dependencies retain their respective licenses.
