// WebSocket connection with automatic reconnection.

import { PROTOCOL_VERSION, type ServerMessage } from "./content.ts";

export type ConnectionStatus = "connecting" | "open" | "reconnecting" | "closed";

export class Connection {
  private socket: WebSocket | null = null;
  private stopped = false;
  private attempt = 0;
  private retryTimer: number | undefined;
  private pingTimer: number | undefined;
  rtt: number | null = null;

  constructor(
    private readonly roomCode: string,
    private readonly contentVersion: string,
    private readonly onMessage: (message: ServerMessage) => void,
    private readonly onStatus: (status: ConnectionStatus) => void,
  ) {}

  open(): void {
    this.stopped = false;
    this.connect();
  }

  private connect(): void {
    const scheme = location.protocol === "https:" ? "wss" : "ws";
    const url = `${scheme}://${location.host}/api/v1/rooms/${encodeURIComponent(this.roomCode)}/ws`;
    this.onStatus(this.attempt === 0 ? "connecting" : "reconnecting");
    const socket = new WebSocket(url);
    this.socket = socket;
    socket.addEventListener("open", () => {
      this.attempt = 0;
      this.send("session.hello", { protocolVersion: PROTOCOL_VERSION, contentVersion: this.contentVersion });
      this.onStatus("open");
      window.clearInterval(this.pingTimer);
      this.pingTimer = window.setInterval(() => this.send("session.ping", { t: performance.now() }), 2000);
    });
    socket.addEventListener("message", (event) => {
      let message: ServerMessage;
      try {
        message = JSON.parse(String(event.data)) as ServerMessage;
      } catch {
        return;
      }
      if (message.type === "session.pong") {
        this.rtt = performance.now() - message.payload.t;
      }
      if (message.type === "command.error" && message.payload.code === "VERSION_MISMATCH") {
        this.stopped = true;
      }
      this.onMessage(message);
    });
    socket.addEventListener("close", () => {
      window.clearInterval(this.pingTimer);
      if (this.socket !== socket) return;
      this.socket = null;
      if (this.stopped) {
        this.onStatus("closed");
        return;
      }
      this.attempt += 1;
      this.onStatus("reconnecting");
      const delay = Math.min(500 * 2 ** Math.min(this.attempt - 1, 4), 5000);
      this.retryTimer = window.setTimeout(() => this.connect(), delay);
    });
  }

  send(type: string, payload: unknown): void {
    if (this.socket?.readyState === WebSocket.OPEN) {
      this.socket.send(JSON.stringify({ type, payload }));
    }
  }

  get isOpen(): boolean {
    return this.socket?.readyState === WebSocket.OPEN;
  }

  close(): void {
    this.stopped = true;
    window.clearTimeout(this.retryTimer);
    window.clearInterval(this.pingTimer);
    this.socket?.close();
    this.socket = null;
  }
}
