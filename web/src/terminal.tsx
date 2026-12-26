import { useEffect, useRef, useState } from "react";
import { serverName } from "./brand";
import { LogIn, Maximize2, Minimize2, Server, SquareTerminal, Unplug } from "lucide-react";
import "@xterm/xterm/css/xterm.css";
import "./terminal.css";

type Phase = "idle" | "connecting" | "open";
const controls = [
  ["Esc", "\x1b"], ["Tab", "\t"], ["Ctrl+C", "\x03"], ["↑", "\x1b[A"],
  ["↓", "\x1b[B"], ["←", "\x1b[D"], ["→", "\x1b[C"], ["Enter", "\r"],
];

function problem(status: number) {
  if (status === 400) return "Use a regular local Linux account on this server.";
  if (status === 401 || status === 403) return "Sign in to KamiruCho as an administrator on this server.";
  if (status === 429) return "Too many terminal sessions or attempts. Wait a minute and try again.";
  if (status === 503) return "Check the OpenSSH client, server and Ed25519 host key on this machine.";
  return "Could not contact KamiruCho. Check the server connection.";
}

export function ServerTerminal() {
  const screen = useRef<HTMLDivElement>(null);
  const cancel = useRef<(() => void) | null>(null);
  const send = useRef<((data: string) => void) | null>(null);
  const [user, setUser] = useState("");
  const [phase, setPhase] = useState<Phase>("idle");
  const [notice, setNotice] = useState("");
  const [wide, expand] = useState(false);
  const active = phase !== "idle";

  useEffect(() => {
    const leave = () => cancel.current?.();
    window.addEventListener("pagehide", leave);
    return () => {
      window.removeEventListener("pagehide", leave);
      leave();
    };
  }, []);

  async function connect(e: React.FormEvent) {
    e.preventDefault();
    if (!screen.current || cancel.current || !user.trim()) return;
    const container = screen.current;
    const stop = new AbortController();
    let socket: WebSocket | undefined;
    let dispose: (() => void) | undefined;
    let timer = 0;
    const finish = (message: string) => {
      if (stop.signal.aborted) return;
      stop.abort();
      window.clearTimeout(timer);
      socket?.close();
      dispose?.();
      container.replaceChildren();
      cancel.current = null;
      send.current = null;
      setPhase("idle");
      expand(false);
      setNotice(message);
    };
    cancel.current = () => finish("Disconnected.");
    setNotice("");
    setPhase("connecting");
    timer = window.setTimeout(() => finish("Connection timed out. Try again."), 25000);
    try {
      const [{ Terminal }, { FitAddon }] = await Promise.all([
        import("@xterm/xterm"),
        import("@xterm/addon-fit"),
      ]);
      if (stop.signal.aborted) return;
      const response = await fetch("/api/terminal", {
        method: "POST",
        headers: { "X-Kamiru": "1", "Content-Type": "application/json" },
        body: JSON.stringify({ user: user.trim() }),
        signal: stop.signal,
      });
      if (!response.ok) return finish(problem(response.status));
      const { ticket } = await response.json();
      if (stop.signal.aborted) return;

      const term = new Terminal({
        cursorBlink: true,
        fontFamily: 'ui-monospace, "Cascadia Mono", "Liberation Mono", monospace',
        fontSize: matchMedia("(max-width: 600px)").matches ? 13 : 15,
        scrollback: 1500,
        theme: { background: "#0b1016", foreground: "#e5ebf0", cursor: "#65e6c3" },
        linkHandler: { activate: () => {} },
      });
      const fit = new FitAddon();
      term.loadAddon(fit);
      const observer = new ResizeObserver(() => {
        if (!stop.signal.aborted && container.clientWidth) fit.fit();
      });
      dispose = () => { observer.disconnect(); term.dispose(); };
      term.open(container);
      fit.fit();
      observer.observe(container);
      const ws = new WebSocket("wss://" + location.host + "/api/terminal");
      socket = ws;
      ws.binaryType = "arraybuffer";
      const dimensions = () => ({ cols: term.cols, rows: term.rows });
      let ready = false;
      function control(body: object) {
        if (ready && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(body));
      }
      const encoder = new TextEncoder();
      function input(value: string) {
        if (!ready || ws.readyState !== WebSocket.OPEN) return;
        const bytes = encoder.encode(value);
        if (bytes.length + ws.bufferedAmount > 256 * 1024) {
          setNotice("Input is too large. Paste a smaller block.");
          return;
        }
        for (let i = 0; i < bytes.length; i += 8192) ws.send(bytes.subarray(i, i + 8192));
      }
      send.current = (data) => { input(data); term.focus(); };
      term.onData(input);
      term.onResize(() => control({ type: "resize", ...dimensions() }));
      ws.onopen = () => ws.send(JSON.stringify({ ticket, ...dimensions() }));
      ws.onmessage = ({ data }) => {
        if (stop.signal.aborted) return;
        if (data instanceof ArrayBuffer) {
          const bytes = data.byteLength;
          term.write(new Uint8Array(data), () => control({ type: "ack", bytes }));
        } else if (data === "started") {
          ready = true;
          window.clearTimeout(timer);
          control({ type: "resize", ...dimensions() });
          setPhase("open");
          term.focus();
        } else if (data === "idle") {
          finish("Disconnected after 15 minutes without keyboard input.");
        } else if (data === "revoked") {
          finish("Your KamiruCho session ended.");
        } else if (data === "ssh_failed") {
          finish("SSH login failed. Check the account, SSH service on port 22 and server host key.");
        } else if (data === "closed") {
          finish("SSH session ended.");
        } else {
          finish("SSH could not stay connected. Check the Linux login and local SSH service.");
        }
      };
      ws.onclose = () => finish("Terminal connection closed. Check your session and reconnect.");
      ws.onerror = () => finish("Could not open the secure terminal connection.");
    } catch {
      finish("Could not start the terminal. Check your connection and reload this page.");
    }
  }

  return (
    <section className={"server-terminal" + (wide ? " terminal-wide" : "")} aria-label="Server terminal">
      <div className="terminal-heading">
        <div className="terminal-machine">
          <SquareTerminal aria-hidden />
          <div>
            <h2>Server terminal</h2>
            <span title={location.hostname}><Server aria-hidden />{serverName || location.hostname} · SSH</span>
          </div>
        </div>
        {active && (
          <div className="row">
            <button type="button" aria-label={wide ? "Restore size" : "Expand terminal"}
              onClick={() => expand(!wide)}>
              {wide ? <Minimize2 /> : <Maximize2 />}
            </button>
            <button className="terminal-stop" onClick={() => cancel.current?.()}>
              <Unplug />{phase === "open" ? "Disconnect" : "Cancel"}
            </button>
          </div>
        )}
      </div>
      {!active && (
        <form onSubmit={connect}>
          <p>Check the HTTPS certificate first. Then enter your Linux username and sign in at the SSH prompt.</p>
          <div className="terminal-login">
            <label>Linux username
              <input value={user} onChange={(e) => setUser(e.target.value)}
                maxLength={32} autoCapitalize="none" autoComplete="off" spellCheck={false} required />
            </label>
            <button className="primary" disabled={!user.trim()}><LogIn />Connect</button>
          </div>
        </form>
      )}
      <div className="terminal-session" hidden={!active}>
        <div className="terminal-display" ref={screen} />
        {phase === "open" && (
          <div className="terminal-keys" role="group" aria-label="Terminal keys">
            {controls.map(([name, data]) => (
              <button key={name} onClick={() => send.current?.(data)}>{name}</button>
            ))}
          </div>
        )}
      </div>
      <div role="status" className="terminal-note">
        {phase === "connecting" && "Opening SSH…"}
        {phase === "open" && "SSH terminal open. Passwords do not appear as you type."}
        {notice && <span>{notice}</span>}
      </div>
      <p className="terminal-help">
        Leaving this page or 15 minutes without input closes the terminal.
        {!active && " OpenSSH must accept password or interactive logins on this server’s port 22."}
      </p>
    </section>
  );
}
