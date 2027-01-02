# Changelog

## 0.1.0-dev.49 · Development preview

- Save, overwrite and recall camera presets even if the camera reports a different firmware version. **Check preset support** also works without a matching version.
- Saving a preset leaves the camera still. Before moving to a preset, KamiruCho checks the camera identity and its current pan and tilt limits. If the limits changed or KamiruCho cannot verify them, it skips the move.
- Each recall sends one target. Check the picture afterwards. If the angle is off, adjust it and choose **Overwrite** to save the new view.

## 0.1.0-dev.48 · Development preview

- Save the same preset name on different cameras, even when one camera is still saving. Each camera keeps its own angle. Replacing a preset on the same camera still needs confirmation.
- If a save fails, KamiruCho tells you what to check. Only a matching name on that camera triggers a duplicate warning. Click or tap **ⓘ** beside **Preset name** for details.
- On touchscreens, hold the picture to open the camera menu. Lift your finger, then tap **Presets** to choose it.

## 0.1.0-dev.47 · Development preview

- On a private device, select **Keep me signed in for 30 days** when you sign in. This browser can reopen KamiruCho after a restart or update. Leave it unchecked on shared devices.
- As an administrator, open **Settings → My account → Sign-in duration**. Choose how long standard sign-ins and trusted browsers stay signed in. The defaults are 8 hours and 30 days. Viewing cameras does not extend the time.
- In **My account**, check when each sign-in expires or sign out another browser. Changing your password ends all your sign-ins. Turning off trusted browsers signs them out for every account.

## 0.1.0-dev.46 · Development preview

- In **Settings → Updates**, click or tap **ⓘ** beside an action or version to see what it means. Opening help does not start an update.
- **Prepare update** keeps recording and waits for you to select **Restart now**. **Update and restart** restarts KamiruCho automatically when the new version is ready. A restart briefly pauses live view and recording and signs everyone out.
- If web updates are disabled, the page now shows which launcher check failed and what to do next.

## 0.1.0-dev.45 · Development preview

- The sign-in screen and app header now show the Linux hostname beside **KamiruCho**. The host stays the same when you use a LAN or Tailscale address. Anyone who can open the sign-in screen can see the hostname.
- Check the browser tab to identify the server and current section. The server terminal also shows the hostname. If you rename the server, refresh the page.
- On narrow screens, the hostname can move below the app name. Unread alerts no longer hide the name.

## 0.1.0-dev.44 · Development preview

- As an administrator, open **Settings → Updates**. Check GitHub, read the release notes and select **Prepare update** to keep cameras running during the build. Choose **Restart now** when ready, or use **Update and restart** in one step.
- A restart briefly interrupts viewing and recording and ends all web sessions. Sign in again to check the running version. Keep the official checkout on a clean `main` branch with the build tools available.
- New service installs use your regular Linux account. Existing system services keep their account until you change it. To switch, update from an external terminal with `./kamirucho.sh` → **3 → 3**. Quit the menu and run `./kamirucho.sh --use-my-account` once as the installer. Review the account and paths before you confirm.
- KamiruCho uses the same service and boot setting. The service can now write to the source checkout and installed builds. Keep the application and build tools in dedicated locations. There is no second updater service.

## 0.1.0-dev.43 · Development preview

- In **Recordings → Timeline**, drag the tracks to the right to find earlier footage. Release to load it. Use **Earlier**, **Later**, the date and time field or **Latest clip** beside the tracks.
- Drag the white playhead to scrub. Scroll over the tracks or use **−** and **+** to zoom in time. Each track now shows its camera name.
- Select **All cameras** to review every camera you have History access to. The timeline still starts with up to four cameras. On smaller screens, scroll the pictures while the controls stay in view. More cameras can increase buffering.
- In **Live → Layouts and saved views**, choose **All cameras** to fill a grid with up to 36 cameras. Select **Save view** if you want that layout on startup.

## 0.1.0-dev.42 · Development preview

- Administrators can open **Settings → Terminal** to use a full terminal on this server. Select **Connect** and sign in separately with your regular Linux account.
- The terminal uses the local OpenSSH service on port 22 with password or keyboard-interactive login. It supports resizing, an expanded view and touch controls. Leaving the page, signing out or 15 minutes without input closes the session.
- KamiruCho keeps your SSH settings unchanged. Check the HTTPS certificate before you sign in. Key-only SSH accounts still need an external SSH client.

## 0.1.0-dev.41 · Development preview

- Open the same KamiruCho installation from your LAN or Tailscale. Use either address from the launcher with your usual HTTPS port. Loopback installations stay local.
- **Before updating a LAN installation**, check the firewall. KamiruCho now listens on all IPv4 interfaces, including any public interface. Limit access to trusted devices. Live video also needs WebRTC traffic between the viewer and the server.
- The launcher adds local LAN and Tailscale IPv4 addresses to its own HTTPS certificate. If the fingerprint changes, verify it on the server and update saved certificates in connected apps. If Tailscale came online later, use **Restart** in the launcher to refresh the certificate.

## 0.1.0-dev.40 · Development preview

- Each time you open `./kamirucho.sh`, option **3** starts as **Update**. A successful source or application update shows the result and time for that session. Quit to clear it.
- Opening the menu, going back and refreshing the status leave the network alone. You can still see local version differences before you check for updates.

## 0.1.0-dev.39 · Development preview

- **Add Kamiru** hides cameras you already added. It checks both the IP address and the ONVIF port.
- **Other subnet** remembers completed searches from this version onward. Select a recent subnet to use it again or use the bin button to forget it.
- **Save Kamiru** confirms the save and keeps the remaining results open. The form clears so you can add the next camera without a new search.

## 0.1.0-dev.38 · Development preview

- Open **Add Kamiru → Discover cameras** to search a separate private subnet or check known IPs. Results show device details when available and warn about conflicting addresses.
- Run `./kamirucho.sh` and select **3 → 3** to update a running installation. The launcher checks the matching archive, reuses a prepared build and keeps an up-to-date recorder running.
- The launcher can repair a stale service and move the installed program, settings and local recordings to your data folder. Review the paths before you confirm a move. External archives stay in place.
- This release includes the changes since dev.37. Discovery across networks requires a route to the cameras. Some models ignore directed discovery.

## 0.1.0-dev.37 · Development preview

- Open **Save/Manage Presets** from the joystick’s centre settings button or from **Presets** on the camera’s right-click menu.
- Choose **Add New Preset** below the list, name the current view and select **Save**. KamiruCho confirms the saved name. An existing name requires confirmation before replacing its direction.
- Return to movement controls with the saved preset selected. The camera stays still until you choose **Go**.

## 0.1.0-dev.36 · Development preview

- Right-click a camera or touch and hold its picture, then open **Presets → Manage presets**. Rename, reorder, overwrite and delete saved directions in one panel. Overwrite and Delete ask for confirmation.
- Organize saved presets even when the live stream is offline. Reordering and renaming preserve the saved angles and existing permissions. Overwrite requires a live view.
- KamiruCho checks for conflicting edits from other tabs. Choose **Refresh presets** to review the latest list if a change is blocked.

## 0.1.0-dev.35 · Development preview

- Adjust a camera and choose **Presets → Overwrite** beside a saved name. Confirm to replace the direction without moving the camera or creating a duplicate.
- In **Movement options**, a selected preset stays selected while you use the arrows. Choose **Overwrite preset** to update it or **Save as new preset** to keep both views.
- Changing a direction requires fresh approval for viewers and apps limited to that preset. **Settings → Users** flags unavailable presets so you can review a viewer’s access.

## 0.1.0-dev.34 · Development preview

- Adaptive recording now checks one camera at a time after a shared outage, even when several smaller streams fail together. Each camera must deliver stable video before recording returns to HD.
- Postpone HD checks when the smaller stream is intermittent. If it stops entirely, Core can still recover through a healthy main stream.

## 0.1.0-dev.33 · Development preview

- Choose **Main stream**, **Adaptive** or **Low bandwidth** per camera in **Recordings → Settings**. Existing cameras keep their main stream. Adaptive recording switches at clip boundaries and waits for a stable main stream before returning.
- Give slow camera connections time to start, stagger retries and keep connected viewers during source recovery. An enlarged **Auto** tile can switch to a healthy smaller stream when HD stalls.
- Report clips saved during disconnection and require a fresh save after reconnecting. Existing recordings, retention and archive settings stay in place.

## 0.1.0-dev.32 · Development preview

- Right-click a picture and choose **Manage camera → Switch Wi-Fi**. Check local support, choose a network, review the camera and destination, then verify the connection. A dropped connection never triggers a second switch.
- Standard switching requires an ONVIF wireless interface, trusted HTTPS and a supported personal network. The camera stores the network credentials. KamiruCho keeps only the verified network name and time in the encrypted camera record.
- Tapo driver 0.1.0-dev.5 adds an experimental local option with separate Wi-Fi permission. A successful local settings login and camera scan are required. Some firmware accepts Wi-Fi changes only during setup. No cloud sign-in, automatic reset or router change.

## 0.1.0-dev.31 · Development preview

- Preserve saved firmware comparisons when installing the new Tapo package. The **Previous driver** label identifies historical results. Changing drivers cancels old firmware download links, even after a rollback. Opening the page makes no new camera or manufacturer requests.
- For a launcher from dev.29 or earlier, follow the [one-time upgrade steps](https://github.com/effishen/KamiruCho/blob/v0.1.0-dev.31/README.md#operation). Releases continue to use source and checksum checks without signing keys.

## 0.1.0-dev.30 · Development preview

- Build and publish Core, plugins and drivers without signing keys. The launcher compares each source release with its complete Git tree. See the [one-time upgrade steps](https://github.com/effishen/KamiruCho/blob/v0.1.0-dev.30/README.md#operation) if you have an older launcher.
- Review the source and file SHA-256 before installing a package. Core checks GitHub asset digests, package checksums, permissions and compatibility. These checks cannot establish publisher identity.
- Use Recording 0.1.0-dev.11, Intelligence 0.1.0-dev.6 and Tapo 0.1.0-dev.4 or newer for new installs. Optional evidence ZIP signatures remain separate.
- Use the standard KamiruCho and Kamiru icons in the browser, workspace and camera controls.

## 0.1.0-dev.29 · Development preview

- Pair this release with Tapo driver 0.1.0-dev.3 for **Check firmware** and **Check all firmware** under **Settings → Drivers**. Cameras can stay blocked from the internet.
- See the installed version, hardware revision, published version, listing region, date and source. Save each comparison in KamiruCho and clear it when unassigned.
- Retrieve a matching ZIP when TP-Link explicitly links one for a newer build and the camera reports a matching region. A separate confirmation saves the file to the browser. This feature cannot install firmware.

## 0.1.0-dev.28 · Development preview

- See Recording, Intelligence and other installed plugins together in Settings. Each entry shows its status and assigned camera count. A delay loading one package no longer hides the other entries.
- Review Tapo stream checks, optional camera controls and limitations before enabling the driver. See the last known settings access beside each assigned camera and choose Manage to open its controls.
- Return directly to a plugin or driver after assigning cameras. Opening the driver list does not start a camera sign-in or stream check.

## 0.1.0-dev.27 · Development preview

- Keep playback visible across clip transitions and improve support for larger videos in WebKit browsers.
- Open Intelligence matches at the requested time even if the browser starts decoding before the whole clip is ready.
- Play HEVC directly on a fast multi-camera timeline where the browser reports efficient decoding. Switch to a local H.264 preview if the decoder fails.
- Queue simultaneous playback requests. When you change direction, reuse recent converted previews for up to one minute within your session. Every request still checks access, audio permissions and the original recording.

## 0.1.0-dev.26 · Development preview

- Select **Reverse play** beside Play to change direction at the selected timeline speed. Select the active button again to pause.
- Preload adjoining clips and keep the last decoded picture visible during a short handoff. Show buffering, gaps and errors separately. At 4× or faster, new multi-camera HEVC previews use up to 960 × 540 pixels. Originals and exports retain their resolution.
- Keep playing consecutive same-camera recordings in **Clips** at the chosen speed. Clear the old picture when switching cameras or when a clip cannot be opened.
- With Intelligence 0.1.0-dev.5, search for sustained brightening or dimming, compare nearby camera results and start review ten seconds before a match.
- Separate likely person sightings from uncertain detections. Check recorded movement for brief appearances after routine indexing and show its progress in Coverage.

## 0.1.0-dev.25 · Development preview

- Check the version numbers of available Recording releases even when GitHub returns an older release first. Recording and Plugins now share the same release selection and signature checks.
- Recording 0.1.0-dev.10 corrects overlapping audio and video timestamps in new clips. Install it separately from **Settings → Plugins**. Existing clips stay unchanged.

## 0.1.0-dev.24 · Development preview

- With Intelligence 0.1.0-dev.3, ask for the first or last recorded sighting across included cameras. The answer shows the camera and local time. Open the selected recording at the matching sample.
- Search indexed recordings in either direction. Keep the camera and archive permissions in effect on every page. Match known object classes exactly in questions.
- Edit a question from the answer. On narrow screens, review the selected video before the list of other matches.
- Support local direction presets on compatible ONVIF cameras with different pan and tilt scales. Use **Presets → Check preset support** to verify a registered camera without moving it or changing its settings.
- Check camera identity, firmware and position limits before using saved directions. Leave the device’s own presets untouched.

## 0.1.0-dev.23 · Development preview

- Show a three-second notice on manual terminal starts with instructions to enable startup at boot using `./kamirucho.sh --install-service`. Installed services and scripts skip the wait.
- Right-click a live picture and open **Presets**. Save the current direction by name in KamiruCho or recall a saved position. Restricted viewers see only their assigned positions.
- Manage Intelligence from **Settings → Plugins → Intelligence**. Coverage links directly there. Disabling or removing a plugin now requires confirmation. Cancelling leaves the current settings in place.
- Review the consequences before stopping recording, changing expiry to delete clips, removing saved items, deleting rules or revoking access.
- Show which cameras are recording without audio under **Recordings → Settings**. With Recording 0.1.0-dev.9, the next suitable key frame can bring sound back without restarting recording. Spread clock adjustments over multiple frames.
- Finish an H.264 recording at a complete picture boundary when stopped between slices.
- Open **Intelligence → AI Models** to choose the built-in engine or optional models separately for search results, alerts and individual stills. Detection, indexing and rules stay local.
- Enter a private server address to list compatible models automatically. HTTPS is preferred. A private HTTP address needs explicit approval before lookup.
- Prepare the optional Claude Code and Codex programs through the launcher. Sign in separately under AI Models and review text before sending it. CLI accounts cannot receive stills, recordings or audio.
- Recover an initial playback freeze in WebKit by reattaching the same media tracks when the browser decodes video but stops displaying frames.
- Check **Settings → System health** for video intervals over 500 ms, even when packet numbers remain consecutive.

## 0.1.0-dev.22 · Development preview

- Open Live, Recordings and Intelligence as full pages. Jump from a camera to its recordings, investigate a clip and return at the selected time. Manage plugins and hardware drivers separately under Settings.
- Use one signed Intelligence 0.1.0-dev.2 package for search, visual analysis, rules and alerts. Remove 0.1.0-dev.1 in the old interface before upgrading Core. New and existing cameras are included by default. Exclude individual cameras in Coverage.
- Index local recordings with Recording 0.1.0-dev.8. Ask separately for archive access. Track completed clips, pause a queue, resume and retry failures. Keep historical analysis separate from active rules.
- Choose 1, 3, 7 or 14 days for recording retention, live history, search and rule tests. New installations default to 7 days with recording off. Updating an active recorder briefly restarts capture.
- Keep Kamiru API app permissions through restarts. Choose Until revoked by default or grant 30 minutes, 1 hour, 24 hours, 7 days or 14 days. Codes work once within five minutes. The Python client supports reconnecting with a securely stored token.
- Store desired camera settings locally and compare with the last confirmed values. Restore supported choices after verified re-registration, keeping login, certificate and camera permissions separate.

## 0.1.0-dev.21 · Development preview

- Open **Users → Kamiru API** to pair external apps directly with Core. Limit each app by camera, crop, frame rate, duration and optional permissions. Revoke a single camera or an entire app.
- Use the [versioned HTTPS endpoint](KAMIRU_API.md) and [Python client](kamiru_client.py). Access is off at startup. Pair each app again after a restart.
- Retire the KuroKoro plugin and its routes. Prior grants do not transfer. The first launch removes its saved extension state. Other extensions, camera settings and recordings keep their existing configuration.

## 0.1.0-dev.20 · Development preview

- After a launcher restart, confirm a newly completed clip from each camera set to continuous recording. A missing confirmation leaves Core and the other writers running.
- See how long ago each active recorder saved a clip in **Plugins → Installed → Recording**. Check the camera and storage if no clip finishes for a minute.

## 0.1.0-dev.19 · Development preview

- Use **Manage camera → Check local connection** to verify identity, video, audio, position feedback and clock offset on the local network. Report firmware changes without interrupting a recording.
- Compare two camera position readings after a local preset move. Check the picture even if the camera reports a match.
- Keep the unused axis still during straight joystick moves and click-to-aim steps. Ignore subpixel rounding at the centre of each axis.
- Check the Tapo settings protocol before trying the saved local Camera Account. Remember refused attempts across restarts and require a confirmed privacy-off reading before edits.
- See continuous recording estimates per day and week from completed clips. Show missing samples, available space after the reserve and when local expiry is off.

## 0.1.0-dev.18 · Development preview

- Preserve camera timing when packets arrive in bursts. Show incoming packet sequence gaps separately from preview drops in System health.
- Release each browser stream when a tile closes or changes quality. Other viewers and recordings stay connected.
- Pair local games through the optional KuroKoro plugin. Give each game an independent expiry, camera aliases, crops and frame limits.
- Manage game access in **Eyes**. Allow recent clips, audio, archive access, local model questions and movement to selected presets separately.
- Keep game sessions in memory, cancel work after revocation and preserve other eyes during camera removal. Report active games in System health and launcher status.

## 0.1.0-dev.17 · Development preview

- Add support for the optional Tapo family driver. Check profile codecs and estimate storage without saving video.
- Verify local device certificates, confirm supported setting changes and check the result. Keep camera credentials in Core.
- Respect reported tracking and privacy conflicts during manual movement. Standard camera controls remain independent of driver installation.

## 0.1.0-dev.16 · Development preview

- Detect H.265 (HEVC) from the negotiated RTSP stream, even when the profile advertises H.264. Show the source codec in System health.
- Share a local HD conversion with browser viewers of HEVC. Keep original-resolution video available for Recording and support HEVC in the shared image decoder.
- Review H.265 access before installing Recording 0.1.0-dev.6. Convert HEVC clips for browser playback locally and retain the original for export.

## 0.1.0-dev.15 · Development preview

- Manage cameras and recall permitted local presets from a menu on the picture. Use a right click, long press or Shift+F10.
- Minimise, maximise, restore and close a camera or an empty window. Save and restore minimised windows from the dock.
- Keep controls usable when a window is narrow. Dragging a slider or editing a preset leaves the window in place.

## 0.1.0-dev.14 · Development preview

- Set rotation and reflection per camera for live view, snapshots, analysis and new recordings. Update Recording to 0.1.0-dev.5 for oriented capture.
- Save, rename, delete and recall local pan and tilt positions without vendor presets. Existing permissions for vendor presets grant no access to local positions. Review viewer access after upgrading.
- Dismiss movement controls with a tap outside or Escape. Select registered cameras directly in empty tiles.
- Read and adjust supported ONVIF image settings with confirmation from the camera.

## 0.1.0-dev.13 · Development preview

- Add Automation rules, history tests, local notifications and optional recording requests.
- Open Intelligence drafts in the same rule editor and sample saved areas for appearance matches.
- Verify installed workers in launcher inventory and improve playback at the start of event clips.

## 0.1.0-dev.12 · Development preview

- Add the Intelligence panel with local questions, linked playback, reference search and editable rule proposals.
- Check camera permissions across plugins and distinguish a lost track from a positive detection.
- Offer private model connections with encrypted profiles, optional key pinning and explicit single-still approval.

## 0.1.0-dev.11 · Development preview

- Share a bounded frame decoder across authorised consumers of each camera profile.
- Add Vision setup through the launcher, local sample previews, observation search, tracks, named areas and optional recording reanalysis.
- Add reference-image comparison, a floor plan and human review of cross-camera matches.
- Reinstall the service through the launcher once to give it read access to the optional model directory.

## 0.1.0-dev.10 · Development preview

- Add a shared assignment table and administrator controls for signed plugins and drivers.
- Add a versioned worker protocol, source validation tool, resource limits, isolated processes and recovery after a failure.
- Verify local packages and GitHub release assets. Require explicit trust for new publishers. Preview permission changes and preserve the working version if startup checks fail.
- Refuse incompatible service rollbacks. Isolate damaged worker state at startup.
- Keep Recording 0.1.0-dev.3 and its existing library and storage grants.

## 0.1.0-dev.9 · Development preview

- Add named per-account views, featured grids and up to 36 tiles or movable windows.
- Add scoped ONVIF discovery, stream profile lookup, identity checks, capability refresh, camera removal and retained history.
- Add speed, joystick, directional steps, group controls, administrator override and supported device positions. Allow preset-only or temporary movement.
- Add session revocation, credential rotation, local audit history, stream timing and service activity reporting.
- Preserve frame timing when a device puts the timestamp on a delimiter. Distinguish authentication failures and device changes from connection faults.
- Check prerequisites, signed source releases and state compatibility. Notify connected clients on shutdown.

## 0.1.0-dev.8 · Development preview

- Add archive management for local folders and mounted network shares. Validate the mount and exercise a verified write before saving.
- Add scheduled and triggered recording, per-camera limits, storage estimates, incident holds, index repair and synchronized review with Recording 0.1.0-dev.3.
- Separate history, listening, export and deletion. Add audio removal, area redaction and dual-signed evidence downloads.
- Reinstall an older system service through the launcher to apply the archive grants.

## 0.1.0-dev.7

- Install and supervise the optional Recording plugin with dual signatures and an isolated worker.
- Assign cameras and manage retention, verified archive copies and plugin versions from the administrator interface.
- Search, play, protect and export closed clips. Keep camera authentication inside Core.

## 0.1.0-dev.6

- Inspect local plugin metadata and report compatibility without executing plugin code.

## 0.1.0-dev.5

- Keep manual and systemd installations in one workspace with shared state and protected keys.
- Isolate the service from home directories and expose only required workspace paths.

## 0.1.0-dev.4

- Add administrator health monitoring, per-profile counters and a sanitised JSON download.

## 0.1.0-dev.3

- Install or remove an optional systemd service through the launcher, prepare builds and check readiness.
- Add local viewers, per-camera access, individual layouts and session revocation.

## 0.1.0-dev.2

- Move, resize and snap live camera windows and save their stacking order.
- Offer interactive source updates and separate restarts in the manual launcher.

## 0.1.0-dev.1

- Add the manual Linux launcher and local HTTPS administration.
- Register cameras by IP, confirm the preview and save encrypted connection details.
- Share H.264 video and PCMA audio with WebRTC clients.
- Save a live grid and switch quality, listen, zoom or capture a snapshot per tile.
- Coordinate ONVIF pan and tilt with temporary control ownership and automatic stop.
