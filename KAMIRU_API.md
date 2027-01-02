# Kamiru API v1

A local app can use the same Kamiru as live viewing or recording. Core authenticates each app independently. One app can see a small area at two frames per second while another sees the entire picture. Neither app needs the camera login or a dashboard account.

## Pair an app

1. Open **Settings → Kamiru API → Enable API → Pair an app** in KamiruCho. Only an administrator can grant access. Select a time limit, cameras and visible areas. Check the crop with **Preview camera**. Review additional permissions separately.
2. Open **Connect an app** for the endpoint and the public certificate. Check the certificate on a trusted connection. Use HTTPS with TLS 1.3, certificate verification and hostname verification. Core offers X25519MLKEM768 to compatible clients.
3. Select **Create pairing code**. The access period starts now. The code works once within five minutes. A restart cancels any unused code. Pass it to the app through a private setup screen. Keep codes and tokens out of URLs, command lines, source, screenshots and logs.

## How long can an app connect?

**Until revoked** is selected by default. Use it only with an app you trust to protect its token. For a fixed end time, select **30 minutes**, **1 hour**, **24 hours**, **7 days** or **14 days**. If you create a 30-minute code at 14:00 and the app pairs at 14:04, access ends at 14:30. An idle app uses the same time as a busy one. Reconnecting, opening another view or restarting the server never adds time.

KamiruCho stores the API switch, the permissions you approved and a token digest in its encrypted local store. After a restart, an app with the token can list its cameras and reopen the permitted views. No view opens automatically. Closing a view or losing the connection leaves the grant in place. When a timed grant expires, only that app loses access. An administrator can pair it again with a new code. The API stays enabled for other apps. Disabling the API revokes every grant.

## Python example

The [client](kamiru_client.py) uses the standard library in Python 3.11 or later. Give it the server origin, without the API path. For a server using its own certificate, supply the verified public certificate file. The example returns one JPEG in memory. Only a name assigned to this app can be selected.

```python
from kamiru_client import KamiruClient

def picture(origin, certificate, code, name):
    with KamiruClient(origin, certificate) as app:
        app.pair(code)
        cameras = {c["name"]: c["camera"] for c in app.cameras()}
        camera = cameras[name]
        app.open(camera)
        return app.snapshot(camera)[0]["jpeg"]
```

For continuous viewing, iterate over `app.watch(camera)` inside the same context. Each result has decoded JPEG bytes and timestamps. Call `app.release(camera)` when finished with a view. This one-shot example does not store a token. Leaving its context revokes the grant. Use `app.request(op, **fields)` for other operations.

### Reconnect a trusted app

Supply a callback that writes the token to your app’s secure credential store. Load it for later connections to the same trusted server. The client does not write files. With a saved token, leaving the context stops all open views and keeps access. To revoke access from the app, call `app.disconnect()` and delete the stored credential. If a request fails with HTTP 401, discard the token and request a new code.

```python
def list_views(origin, certificate, load_token, save_token, ask_for_code):
    with KamiruClient(origin, certificate) as app:
        token = load_token()
        if token is None:
            app.pair(ask_for_code(), save_token=save_token)
        else:
            app.resume(token)
        return app.cameras()
```

## HTTPS protocol

Send a JSON object with an `op` field by POST to `/api/kamiru/v1`. Use `Content-Type: application/json`. The first request has body `{"op":"pair"}` and header `Authorization: Bearer <code>`. Replace the code with the returned token for subsequent requests. Never send cookies. Keep the token in memory or a secure credential store. Each app instance needs a separate pairing. JSON requests are limited to 4,096 bytes.

| Operation | Other fields | Result |
| --- | --- | --- |
| `pair` | None | One-time exchange for `token`, `version` and `remaining` seconds. |
| `cameras` | None | `cameras` with an opaque `camera` handle, `name`, `fps` and `active` flag per view. Includes `remaining` seconds. |
| `capabilities` | `camera` | Available `features`, dimensions, `fps`, permitted `presets` and flags for audio, archive and speaker. Check again when availability changes. |
| `open`, `release` | `camera` | Returns `active`. Release also stops this view's movement and invalidates its clip handles. Other clients and recording continue. |
| `suspend` | None | Closes all open views and stops movement. The token can be used again. |
| `disconnect` | None | Permanently revokes this token. |
| `snapshot` | `cameras` array of one to four distinct open handles | Ordered `frames`. Compare timestamps to measure skew. |
| `watch` | `camera` | One entry in `frames`. Waits for a fresh image and the frame limit. Request the next frame when ready. |
| `observe`, `change` | `camera`, optional `zone` | Dominant `colour`, percentages in `colours`, `changed`, changed `percent` and bounding `box`. The first sample, a changed zone or a pause over four seconds resets the comparison to null. |
| `count`, `find` | `camera`, optional `zone`, `label` required for find | Estimated `count`. Find also returns `matches` with `label`, `box`, `score` and `color`. Requires object permission and a camera included in [Intelligence](https://github.com/effishen/KamiruCho-Plugin-Intelligence) with its local object detector ready. |
| `ask` | `camera`, optional `zone`, `text` up to 600 UTF-8 bytes | Sends one approved crop and a question to the explicitly granted local image model. CLI accounts and dashboard activity defaults are unavailable to apps. Treat `reply` as untrusted text. Never use it as a device command. |
| `recent` | `camera` | Available `clips` with temporary `clip`, `startMs` and `endMs`. Missing times indicate unavailable coverage. |
| `footage` | `camera`, `clip` | A cropped H.264 fragmented MP4 at the permitted frame rate, up to 16 MiB. AAC audio requires a recorded track and explicit permission. |
| `move` | `camera`, `preset` from capabilities | Acknowledges the request for a permitted local preset. Verify the result in the picture. |
| `renew`, `stop` | `camera` | Renew an active move about every 250 ms until arrival or stop immediately. The lease expires after 650 ms without renewal. Renewals stop after six seconds. |

## Permissions and limits

- Only an opened view can deliver images, observations, clips or movement. Each app may have up to eight cameras. The server allows 16 apps including pending codes, 32 camera grants in total and 48 calls per second per session. In `pair` and `cameras`, `remaining` is null for **Until revoked**. Otherwise it is the number of seconds left in the original access period.
- JSON frames include the app's `camera` handle, `stamp` in Unix milliseconds, monotonic `elapsedMs` since opening, `width`, `height` and base64 `jpeg`. Core uses the lower profile when available and a 640 × 360 working picture. Live images are silent. All live operations on one view share its frame limit. Only one picture request per view can run at once. Slow clients skip intermediate frames.
- Rectangles use `[left, top, right, bottom]` from 0 to 1000, measured from the top left. A zone is relative to the allowed view. Result boxes are relative to the requested zone. Both dimensions must span at least 50 units and eight pixels after inward rounding. Change detection compares a 40 × 24 colour sample. The default threshold is five percent of the area.
- Recording must be active to share recent clips. Only completed segments from the last ten minutes after the view opened are eligible. Up to 128 clips of at most 60 seconds each are considered. Archive reads and clip audio require separate grants. Clip audio can include sounds outside the crop. Retention, integrity and availability checks still apply.
- Movement requires a full view and an approved preset. It affects everyone watching the camera. An app cannot move a camera shared with a cropped app view. A crop stays fixed relative to the picture as the camera moves. Speaker access is unavailable.
- Before each `move`, KamiruCho verifies the camera identity and compares the current pan and tilt limits with the saved preset. A firmware version change alone leaves the preset usable. If KamiruCho cannot verify the limits or they differ, it skips the move. Check the live picture before requesting another move.
- The order of `presets` follows the camera’s saved list, filtered to the app’s approved directions. Use the ID for recall. Renaming or reordering preserves the ID and permissions.
- If an administrator deletes a preset or overwrites its direction, the old preset ID stops working. Refresh `capabilities` and use only the listed IDs. A matching name does not grant access to a new direction. An administrator can approve it by pairing the app again.
- Administrators can revoke a view, revoke an app or disable all sharing. Changing a camera's connection or orientation revokes the affected views. Revocation cancels pending work. It cannot recall material already delivered.
- HTTP 401 ends access. On 403 or 409 refresh cameras and capabilities. On 429 back off. A 400 or 422 means the operation or fields were rejected. Treat 5xx as unavailable and discard stale images. Avoid repeating a move whose result is uncertain.
