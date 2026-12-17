import { api } from "../../lib/api";
import type { WebRtcTransport } from "../../types/nowPlaying";

export type WebRtcConnectionState =
  "connecting" | "connected" | "reconnecting" | "closed" | "error";

export type WebRtcRequest = <T>(
  path: string,
  method: "POST",
  body?: unknown,
  options?: { signal?: AbortSignal },
) => Promise<T>;

interface WebRtcViewerOptions {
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
  transport,
  video,
  onState,
  request = api,
  createPeerConnection = () => new RTCPeerConnection(),
}: WebRtcViewerOptions) {
  const abort = new AbortController();
  let peer: RTCPeerConnection | undefined;
  let closed = false;

  const close = () => {
    if (closed) return;
    closed = true;
    abort.abort();
    if (peer) {
      peer.onicecandidate = null;
      peer.ontrack = null;
      peer.onconnectionstatechange = null;
      peer.close();
    }

    const stream = video.srcObject;
    if (stream instanceof MediaStream) for (const track of stream.getTracks()) track.stop();
    video.srcObject = null;

    // O contrato fornecido não informa o método HTTP de disconnectUrlTemplate.
    // Nenhuma requisição é inventada; a liberação remota permanece pendente de contrato.
    onState("closed");
  };

  const fail = (error: unknown) => {
    if (closed || abort.signal.aborted) return;
    onState("error", error instanceof Error ? error.message : "Falha na conexão WebRTC.");
  };

  const start = async () => {
    try {
      onState("connecting");
      const offer = parseOffer(
        await request<unknown>(transport.offerUrl, "POST", undefined, {
          signal: abort.signal,
        }),
      );
      if (closed) return;

      peer = createPeerConnection();
      peer.ontrack = (event) => {
        if (closed) return;
        video.srcObject = event.streams[0] ?? new MediaStream([event.track]);
        void video.play().catch(fail);
      };
      peer.onicecandidate = (event) => {
        const candidate = event.candidate;
        if (!candidate || closed) return;

        void request(
          transport.iceUrl,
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
        transport.answerUrl,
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
