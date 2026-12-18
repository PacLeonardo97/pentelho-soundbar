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
  createPeerConnection?: (configuration?: RTCConfiguration) => RTCPeerConnection;
  iceGatherTimeoutMs?: number;
}

interface OfferResponse {
  sessionId: string;
  viewerId: string;
  sdp: string;
  iceServers: RTCIceServer[];
}

interface IceCandidatePayload {
  viewerId: string;
  candidate: string;
  sdpMid: string | null;
  sdpMlineIndex: number | null;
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

function parseIceServers(value: unknown): RTCIceServer[] {
  if (!Array.isArray(value)) return [];

  const servers: RTCIceServer[] = [];

  for (const item of value) {
    if (!item || typeof item !== "object") continue;

    const raw = item as { urls?: unknown; username?: unknown; credential?: unknown };
    const urls = Array.isArray(raw.urls)
      ? raw.urls.filter((u): u is string => typeof u === "string" && u.trim().length > 0)
      : typeof raw.urls === "string" && raw.urls.trim().length > 0
        ? [raw.urls.trim()]
        : [];
    if (urls.length === 0) continue;

    const server: RTCIceServer = { urls };
    if (typeof raw.username === "string" && raw.username.length > 0) server.username = raw.username;
    if (typeof raw.credential === "string" && raw.credential.length > 0)
      server.credential = raw.credential;
    servers.push(server);
  }

  return servers;
}

function parseOffer(value: unknown): OfferResponse {
  if (!value || typeof value !== "object") throw new Error("Oferta WebRTC inválida.");

  const sessionId =
    "sessionId" in value && typeof value.sessionId === "string" ? value.sessionId : "";
  const viewerId = "viewerId" in value && typeof value.viewerId === "string" ? value.viewerId : "";
  const sdp = "sdp" in value && typeof value.sdp === "string" ? value.sdp : "";
  if (!sessionId || !viewerId || !sdp) throw new Error("Oferta WebRTC incompleta.");

  const iceServers = "iceServers" in value ? parseIceServers(value.iceServers) : [];

  return { sessionId, viewerId, sdp, iceServers };
}

function waitForIceGathering(peer: RTCPeerConnection, timeoutMs: number): Promise<void> {
  if (peer.iceGatheringState === "complete" || timeoutMs <= 0) return Promise.resolve();

  return new Promise((resolve) => {
    const finish = () => {
      clearTimeout(timer);
      peer.removeEventListener?.("icegatheringstatechange", onChange);
      resolve();
    };

    const onChange = () => {
      if (peer.iceGatheringState === "complete") finish();
    };

    const timer = setTimeout(finish, timeoutMs);
    peer.addEventListener?.("icegatheringstatechange", onChange);
  });
}

function attachTrack(
  video: HTMLVideoElement,
  remoteStream: MediaStream | null,
  event: RTCTrackEvent,
) {
  if (remoteStream) {
    if (!remoteStream.getTracks().includes(event.track)) remoteStream.addTrack(event.track);
    if (video.srcObject !== remoteStream) video.srcObject = remoteStream;

    return;
  }

  const fallback = event.streams[0];
  if (fallback && video.srcObject !== fallback) video.srcObject = fallback;
}

export function createWebRtcViewer({
  sessionId,
  transport,
  video,
  onState,
  request = api,
  createPeerConnection = (configuration) => new RTCPeerConnection(configuration),
  iceGatherTimeoutMs = 400,
}: WebRtcViewerOptions) {
  const abort = new AbortController();
  const remoteStream = typeof MediaStream === "function" ? new MediaStream() : null;
  let peer: RTCPeerConnection | undefined;
  let activeViewerId: string | null = null;
  let answerSubmitted = false;
  let autoplayBlocked = false;
  const pendingIce: IceCandidatePayload[] = [];
  let disconnectSent = false;
  let closed = false;

  const onVideoPlaying = () => {
    if (closed) return;
    autoplayBlocked = false;
    onState("connected");
  };

  video.addEventListener?.("playing", onVideoPlaying);

  const sendRemoteDisconnect = (viewerId: string) => {
    if (disconnectSent) return;
    disconnectSent = true;

    const disconnectPath = buildDisconnectViewerPath(transport.disconnectUrlTemplate, viewerId);
    void request<unknown>(disconnectPath, "DELETE").catch(() => {
      // Best-effort remote cleanup; server also cleans up on stream stop/timeout.
    });
  };

  const sendIceCandidate = (payload: IceCandidatePayload) => {
    if (closed || abort.signal.aborted) return;
    void request(normalizeApiPath(transport.iceUrl), "POST", payload, {
      signal: abort.signal,
    }).catch(() => {
      // Non-fatal: browsers emit mDNS/IPv6 candidates alongside working host candidates.
    });
  };

  const close = () => {
    if (closed) return;
    closed = true;
    abort.abort();
    pendingIce.length = 0;
    video.removeEventListener?.("playing", onVideoPlaying);
    if (peer) {
      peer.onicecandidate = null;
      peer.ontrack = null;
      peer.onconnectionstatechange = null;
      peer.oniceconnectionstatechange = null;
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
      autoplayBlocked = true;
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
      peer = createPeerConnection(
        offer.iceServers.length > 0 ? { iceServers: offer.iceServers } : undefined,
      );
      peer.ontrack = (event) => {
        if (closed) return;
        attachTrack(video, remoteStream, event);
        if (video.paused || video.readyState === 0) void video.play().catch(fail);
      };

      peer.onicecandidate = (event) => {
        const candidate = event.candidate;
        if (!candidate || !candidate.candidate || closed) return;

        const payload: IceCandidatePayload = {
          viewerId: offer.viewerId,
          candidate: candidate.candidate,
          sdpMid: candidate.sdpMid,
          sdpMlineIndex: candidate.sdpMLineIndex,
        };
        if (answerSubmitted) sendIceCandidate(payload);
        else pendingIce.push(payload);
      };

      const handleState = () => {
        if (closed || !peer) return;

        const conn = peer.connectionState;
        const ice = peer.iceConnectionState;
        if (conn === "connected" || ice === "connected" || ice === "completed") {
          if (!autoplayBlocked) {
            if (video.srcObject && video.paused) void video.play().catch(fail);
            onState("connected");
          }
        } else if (conn === "disconnected" || ice === "disconnected") onState("reconnecting");
        else if (conn === "failed" || ice === "failed")
          onState("error", "A conexão WebRTC falhou.");
      };

      peer.onconnectionstatechange = handleState;
      peer.oniceconnectionstatechange = handleState;

      await peer.setRemoteDescription({ type: "offer", sdp: offer.sdp });
      if (closed) return;

      const answer = await peer.createAnswer();
      await peer.setLocalDescription(answer);
      if (closed) return;

      await waitForIceGathering(peer, iceGatherTimeoutMs);
      if (closed) return;

      const sdp = peer.localDescription?.sdp ?? answer.sdp;
      if (!sdp) throw new Error("O navegador não gerou uma resposta WebRTC válida.");

      await request(
        normalizeApiPath(transport.answerUrl),
        "POST",
        { viewerId: offer.viewerId, sdp },
        { signal: abort.signal },
      );
      if (closed) return;

      answerSubmitted = true;

      for (const queued of pendingIce.splice(0)) sendIceCandidate(queued);
    } catch (error) {
      fail(error);
    }
  };

  void start();

  return { close };
}
