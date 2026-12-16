"""Kamiru API client for local applications. Requires Python 3.11+."""
from base64 import b64decode
from http.client import HTTPSConnection
from json import dumps, loads
import ssl
from urllib.parse import urlsplit


class KamiruError(Exception):
    """The HTTP status is safe to report. Never print a credential or body."""

    def __init__(self, status):
        self.status = status
        super().__init__(f"KamiruCho request failed ({status})")


class KamiruClient:
    """One independently revocable app. Pair once, then open granted camera views."""

    def __init__(self, origin, certificate=None):
        url = urlsplit(origin)
        if (url.scheme != "https" or not url.hostname or url.username is not None or url.port == 0
                or url.path not in ("", "/") or url.query or url.fragment):
            raise ValueError("Supply the HTTPS origin shown by KamiruCho")
        self._host = url.hostname
        self._port = url.port or 443
        self._context = ssl.create_default_context(cafile=certificate)
        self._context.minimum_version = ssl.TLSVersion.TLSv1_3
        self._token = None
        self._remembered = False

    def _request(self, key, op, **params):
        if not isinstance(key, str) or len(key) != 43 or not all(c.isascii() and (c.isalnum() or c in "_-") for c in key):
            raise KamiruError(401)
        conn = HTTPSConnection(self._host, self._port, timeout=45, context=self._context)
        try:
            conn.request("POST", "/api/kamiru/v1", dumps({"op": op, **params}),
                         {"Content-Type": "application/json", "Authorization": "Bearer " + key})
            response = conn.getresponse()
            if response.status != 200:
                raise KamiruError(response.status)
            video = op == "footage"
            kind = "video/mp4" if video else "application/json"
            if response.getheader("Content-Type", "").split(";")[0] != kind:
                raise KamiruError(502)
            limit = 16 * 1024 * 1024 if video else 3 * 1024 * 1024
            data = response.read(limit + 1)
            if len(data) > limit:
                raise KamiruError(502)
            return data if video else loads(data)
        finally:
            conn.close()

    def pair(self, code, *, save_token=None):
        """Pair once. Supply a secure storage callback to reuse access after close.

        Returns remaining seconds, or None for access until revoked. Without a
        callback this is a single-use client and close revokes the token.
        """
        if self._token is not None:
            raise KamiruError(409)
        info = self._request(code, "pair")
        self._token = info["token"]
        if save_token is not None:
            try:
                save_token(self._token)
            except BaseException:
                self.disconnect()
                raise
            self._remembered = True
        return info["remaining"]

    def resume(self, token):
        """Check a token read from the app's secure store. Open views separately."""
        if self._token is not None:
            raise KamiruError(409)
        info = self._request(token, "cameras")
        self._token = token
        self._remembered = True
        return info["remaining"]

    def request(self, op, **params):
        """Send an API 1 action. Returns JSON or MP4 bytes for footage."""
        if op == "pair":
            raise KamiruError(400)
        response = self._request(self._token, op, **params)
        if op == "disconnect":
            self._token = None
            self._remembered = False
        return response

    def cameras(self):
        return self.request("cameras")["cameras"]

    def capabilities(self, camera):
        return self.request("capabilities", camera=camera)

    def open(self, camera):
        """Start access to one authorised view."""
        return self.request("open", camera=camera)["active"]

    def release(self, camera):
        """Release a view without changing the administrator's grant."""
        return self.request("release", camera=camera)["active"]

    def snapshot(self, *cameras):
        frames = self.request("snapshot", cameras=cameras)["frames"]
        return [dict(frame, jpeg=b64decode(frame["jpeg"], validate=True)) for frame in frames]

    def watch(self, camera):
        """Yield fresh JPEG bytes, dimensions and capture time at the allowed rate."""
        while self._token is not None:
            frame = self.request("watch", camera=camera)["frames"][0]
            yield dict(frame, jpeg=b64decode(frame["jpeg"], validate=True))

    def disconnect(self):
        """Revoke this app's grant. Also erase any saved token in your app."""
        if self._token is not None:
            self.request("disconnect")

    def close(self):
        """End live views. Keep the grant only if the token can be reused."""
        if self._token is not None:
            try:
                self.request("suspend" if self._remembered else "disconnect")
            finally:
                self._token = None
                self._remembered = False

    def __enter__(self):
        return self

    def __exit__(self, kind, value, trace):
        if kind is None:
            self.close()
        else:
            try:
                self.close()
            except Exception:
                pass
