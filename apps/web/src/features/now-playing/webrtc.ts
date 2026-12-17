import { api } from "../../lib/api";
import type { WebRtcTransport } from "../../types/nowPlaying";

export type WebRtcConnectionState =
  "connecting" | "connected" | "reconnecting" | "blocked" | "closed" | "error";

export type WebRtcRequest = <T>(
  path: string,
  method: "POST" | "DELETE",
  body?: unknown,
  options?: { signal?: AbortSignal },
) => Promise<T>;

interface WebRtcViewerOptions {
  sessionId: string;
  transport: WebRtcTransport;
  video: HTMLVideoElement;
  onState: (state: WebRtcConnectionState, message?: string) => void;
  request?: WebRtcRequest;
  createPeerConnection?: () => RTCPeerConnection;
}

interface OfferResponse {
  sessionId: string;
  viewerId: string;
  sdp: string;
}

/**
 * Normalizes backend-provided transport paths (e.g. `/api/now-playing/video/offer`)
 * before passing them to `api()`, which prepends `/api` automatically.
 */
export function normalizeApiPath(url: string): string {
  const trimmed = url.trim();
  if (trimmed === "/api") return "/";
  if (trimmed.startsWith("/api/")) return trimmed.slice(4);

  return trimmed.startsWith("/") ? trimmed : `/${trimmed}`;
}

export function buildDisconnectViewerPath(template: string, viewerId: string): string {
  return normalizeApiPath(template.replace("{viewerId}", encodeURIComponent(viewerId)));
}

function parseOffer(value: unknown): OfferResponse {
  if (!value || typeof value !== "object") throw new Error("Oferta WebRTC inválida.");

  const sessionId =
    "sessionId" in value && typeof value.sessionId === "string" ? value.sessionId : "";
  const viewerId = "viewerId" in value && typeof value.viewerId === "string" ? value.viewerId : "";
  const sdp = "sdp" in value && typeof value.sdp === "string" ? value.sdp : "";
  if (!sessionId || !viewerId || !sdp) throw new Error("Oferta WebRTC incompleta.");

  return { sessionId, viewerId, sdp };
}

export function createWebRtcViewer({
  sessionId,
  transport,
  video,
  onState,
  request = api,
  createPeerConnection = () => new RTCPeerConnection(),
}: WebRtcViewerOptions) {
  const abort = new AbortController();
  let peer: RTCPeerConnection | undefined;
  let activeViewerId: string | null = null;
  let disconnectSent = false;
  let closed = false;

  const sendRemoteDisconnect = (viewerId: string) => {
    if (disconnectSent) return;
    disconnectSent = true;

    const disconnectPath = buildDisconnectViewerPath(transport.disconnectUrlTemplate, viewerId);
    void request<unknown>(disconnectPath, "DELETE").catch(() => {
      // Best-effort remote cleanup; server also cleans up on stream stop/timeout.
    });
  };

  const close = () => {
    if (closed) return;
    closed = true;
    abort.abort();
    if (peer) {
      peer.onicecandidate = null;
      peer.ontrack = null;
      peer.onconnectionstatechange = null;
      peer.close();
      peer = undefined;
    }

    const stream = video.srcObject;
    if (stream && typeof (stream as MediaStream).getTracks === "function")
      for (const track of (stream as MediaStream).getTracks()) track.stop();
    video.srcObject = null;

    if (activeViewerId) sendRemoteDisconnect(activeViewerId);
    onState("closed");
  };

  const fail = (error: unknown) => {
    if (closed || abort.signal.aborted) return;
    if (error instanceof DOMException && error.name === "NotAllowedError") {
      onState(
        "blocked",
        "O navegador bloqueou a reprodução automática. Clique em continuar para ouvir.",
      );

      return;
    }

    onState("error", error instanceof Error ? error.message : "Falha na conexão WebRTC.");
  };

  const start = async () => {
    try {
      onState("connecting");

      const offer = parseOffer(
        await request<unknown>(normalizeApiPath(transport.offerUrl), "POST", undefined, {
          signal: abort.signal,
        }),
      );
      if (closed) {
        sendRemoteDisconnect(offer.viewerId);

        return;
      }

      if (offer.sessionId !== sessionId) {
        sendRemoteDisconnect(offer.viewerId);
        onState("closed");

        return;
      }

      activeViewerId = offer.viewerId;
      peer = createPeerConnection();
      peer.ontrack = (event) => {
        if (closed) return;
        video.srcObject = event.streams[0] ?? new MediaStream([event.track]);
        void video.play().catch(fail);
      };

      peer.onicecandidate = (event) => {
        const candidate = event.candidate;
        if (!candidate || !candidate.candidate || closed) return;

        void request(
          normalizeApiPath(transport.iceUrl),
          "POST",
          {
            viewerId: offer.viewerId,
            candidate: candidate.candidate,
            sdpMid: candidate.sdpMid,
            sdpMlineIndex: candidate.sdpMLineIndex,
          },
          { signal: abort.signal },
        ).catch(fail);
      };

      peer.onconnectionstatechange = () => {
        if (closed || !peer) return;
        if (peer.connectionState === "connected") onState("connected");
        if (peer.connectionState === "disconnected") onState("reconnecting");
        if (peer.connectionState === "failed") onState("error", "A conexão WebRTC falhou.");
      };

      await peer.setRemoteDescription({ type: "offer", sdp: offer.sdp });
      if (closed) return;

      const answer = await peer.createAnswer();
      await peer.setLocalDescription(answer);
      if (closed) return;

      const sdp = peer.localDescription?.sdp ?? answer.sdp;
      if (!sdp) throw new Error("O navegador não gerou uma resposta WebRTC válida.");
      await request(
        normalizeApiPath(transport.answerUrl),
        "POST",
        { viewerId: offer.viewerId, sdp },
        { signal: abort.signal },
      );
    } catch (error) {
      fail(error);
    }
  };

  void start();

  return { close };
}
