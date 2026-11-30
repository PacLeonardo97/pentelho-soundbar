export type SocketConnection = {
  readyState: number;
  send: (message: string) => void;
  close: (code?: number) => void;
};
export class NotificationHub {
  readonly clients = new Set<SocketConnection>();
  publish = (type: string, payload: unknown) => {
    const message = JSON.stringify({ type, payload, at: new Date().toISOString() });

    for (const client of this.clients) if (client.readyState === 1) client.send(message);
  };
  close() {
    for (const client of this.clients) client.close(1001);
    this.clients.clear();
  }
}
