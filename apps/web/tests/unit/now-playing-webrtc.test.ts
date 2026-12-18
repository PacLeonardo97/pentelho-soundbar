import { describe, expect, it, vi } from "vitest";

import {
  DEFAULT_FLOATING_PREFERENCES,
  FLOATING_PLAYER_STORAGE_KEY,
  readFloatingPreferences,
  snapToCorner,
} from "../../src/features/now-playing/preferences";
import {
  buildDisconnectViewerPath,
  createWebRtcViewer,
  normalizeApiPath,
  type WebRtcConnectionState,
  type WebRtcRequest,
} from "../../src/features/now-playing/webrtc";
import { useFloatingPlayerStore } from "../../src/state/floating-player";
import type { WebRtcTransport } from "../../src/types/nowPlaying";

const transport: WebRtcTransport = {
  kind: "web_rtc",
  audioCodec: "opus",
  videoCodec: "vp8",
  offerUrl: "/api/now-playing/video/offer",
  answerUrl: "/api/now-playing/video/answer",
  iceUrl: "/api/now-playing/video/ice",
  disconnectUrlTemplate: "/api/now-playing/video/viewers/{viewerId}",
};

interface FakePeer {
  connectionState: RTCPeerConnectionState;
  iceConnectionState: RTCIceConnectionState;
  iceGatheringState: RTCIceGatheringState;
  localDescription: RTCSessionDescriptionInit | null;
  onicecandidate: ((event: { candidate: RTCIceCandidate | null }) => void) | null;
  ontrack: ((event: { streams: MediaStream[]; track: MediaStreamTrack }) => void) | null;
  onconnectionstatechange: (() => void) | null;
  oniceconnectionstatechange: (() => void) | null;
  setRemoteDescription: ReturnType<typeof vi.fn>;
  createAnswer: ReturnType<typeof vi.fn>;
  setLocalDescription: ReturnType<typeof vi.fn>;
  close: ReturnType<typeof vi.fn>;
}

function makeFakePeer(): FakePeer {
  const peer: FakePeer = {
    connectionState: "new",
    iceConnectionState: "new",
    iceGatheringState: "complete",
    localDescription: null,
    onicecandidate: null,
    ontrack: null,
    onconnectionstatechange: null,
    oniceconnectionstatechange: null,
    setRemoteDescription: vi.fn().mockResolvedValue(undefined),
    createAnswer: vi.fn().mockResolvedValue({ type: "answer", sdp: "v=0\r\nanswer-sdp" }),
    setLocalDescription: vi.fn().mockImplementation(async (desc: RTCSessionDescriptionInit) => {
      peer.localDescription = desc;
    }),
    close: vi.fn(),
  };

  return peer;
}

function makeFakeVideo(playImpl?: () => Promise<void>) {
  return {
    srcObject: null as MediaProvider | null,
    paused: true,
    readyState: 0,
    play: vi.fn().mockImplementation(playImpl ?? (() => Promise.resolve())),
  } as unknown as HTMLVideoElement;
}

describe("WebRTC path normalization and remote viewer lifecycle", () => {
  it("strips duplicate /api prefixes from backend transport URLs", () => {
    expect(normalizeApiPath("/api/now-playing/video/offer")).toBe("/now-playing/video/offer");
    expect(normalizeApiPath("/now-playing/video/answer")).toBe("/now-playing/video/answer");
    expect(normalizeApiPath("now-playing/video/ice")).toBe("/now-playing/video/ice");
    expect(
      buildDisconnectViewerPath("/api/now-playing/video/viewers/{viewerId}", "4611686018427387905"),
    ).toBe("/now-playing/video/viewers/4611686018427387905");
  });

  it("completes offer, answer, trickle ICE and sends DELETE on close without /api duplication", async () => {
    const calls: { path: string; method: string; body?: unknown }[] = [];
    const request: WebRtcRequest = vi.fn(async (path, method, body) => {
      calls.push({ path, method, body });
      if (path === "/now-playing/video/offer") {
        return {
          sessionId: "sess-video-1",
          viewerId: "4611686018427387905",
          sdp: "v=0\r\noffer-sdp",
        } as never;
      }

      return { ok: true } as never;
    });

    const peer = makeFakePeer();
    const video = makeFakeVideo();
    const states: WebRtcConnectionState[] = [];

    const viewer = createWebRtcViewer({
      sessionId: "sess-video-1",
      transport,
      video,
      request,
      createPeerConnection: () => peer as unknown as RTCPeerConnection,
      onState: (state) => states.push(state),
      iceGatherTimeoutMs: 0,
    });

    await vi.waitFor(() => {
      expect(calls.some((call) => call.path === "/now-playing/video/answer")).toBe(true);
    });

    peer.onicecandidate?.({
      candidate: {
        candidate: "candidate:1 1 UDP 2122260223 192.168.1.10 54321 typ host",
        sdpMid: "0",
        sdpMLineIndex: 0,
      } as RTCIceCandidate,
    });

    await vi.waitFor(() => {
      expect(calls.some((call) => call.path === "/now-playing/video/ice")).toBe(true);
    });

    peer.connectionState = "connected";
    peer.onconnectionstatechange?.();
    expect(states).toContain("connected");

    // Calling close twice must send DELETE exactly once.
    viewer.close();
    viewer.close();

    expect(peer.close).toHaveBeenCalledTimes(1);

    const deleteCalls = calls.filter((call) => call.method === "DELETE");
    expect(deleteCalls).toEqual([
      {
        path: "/now-playing/video/viewers/4611686018427387905",
        method: "DELETE",
        body: undefined,
      },
    ]);

    for (const call of calls) {
      expect(call.path.startsWith("/api/")).toBe(false);
    }
  });

  it("discards stale offers when sessionId mismatches and disconnects remote viewer", async () => {
    const calls: { path: string; method: string }[] = [];
    const request: WebRtcRequest = vi.fn(async (path, method) => {
      calls.push({ path, method });
      if (path === "/now-playing/video/offer") {
        return {
          sessionId: "old-session",
          viewerId: "4611686018427387999",
          sdp: "v=0\r\nstale-offer",
        } as never;
      }

      return { ok: true } as never;
    });

    const peer = makeFakePeer();
    const video = makeFakeVideo();
    const states: WebRtcConnectionState[] = [];

    createWebRtcViewer({
      sessionId: "current-session",
      transport,
      video,
      request,
      createPeerConnection: () => peer as unknown as RTCPeerConnection,
      onState: (state) => states.push(state),
      iceGatherTimeoutMs: 0,
    });

    await vi.waitFor(() => {
      expect(calls).toContainEqual({
        path: "/now-playing/video/viewers/4611686018427387999",
        method: "DELETE",
      });
    });
    expect(peer.setRemoteDescription).not.toHaveBeenCalled();
    expect(states).toContain("closed");
  });

  it("reports blocked state when video autoplay is rejected with NotAllowedError", async () => {
    const request: WebRtcRequest = vi.fn(async (path) => {
      if (path === "/now-playing/video/offer") {
        return {
          sessionId: "sess-autoplay",
          viewerId: "4611686018427387907",
          sdp: "v=0\r\noffer",
        } as never;
      }

      return { ok: true } as never;
    });

    const peer = makeFakePeer();
    const video = makeFakeVideo(() =>
      Promise.reject(new DOMException("Autoplay blocked", "NotAllowedError")),
    );
    const states: WebRtcConnectionState[] = [];

    const viewer = createWebRtcViewer({
      sessionId: "sess-autoplay",
      transport,
      video,
      request,
      createPeerConnection: () => peer as unknown as RTCPeerConnection,
      onState: (state) => states.push(state),
      iceGatherTimeoutMs: 0,
    });

    await vi.waitFor(() => {
      expect(peer.ontrack).not.toBeNull();
    });

    peer.ontrack?.({
      streams: [{} as MediaStream],
      track: {} as MediaStreamTrack,
    });

    await vi.waitFor(() => {
      expect(states).toContain("blocked");
    });

    viewer.close();
  });

  it("buffers ICE candidates until answer succeeds and ignores non-fatal ICE rejections", async () => {
    const order: string[] = [];
    let resolveAnswer!: () => void;
    const answerGate = new Promise<void>((resolve) => {
      resolveAnswer = resolve;
    });

    const request: WebRtcRequest = vi.fn(async (path) => {
      order.push(path);
      if (path === "/now-playing/video/offer") {
        return {
          sessionId: "sess-ice-order",
          viewerId: "4611686018427387910",
          sdp: "v=0\r\noffer",
        } as never;
      }

      if (path === "/now-playing/video/answer") {
        await answerGate;

        return { ok: true } as never;
      }

      if (path === "/now-playing/video/ice") {
        throw new Error("mDNS candidate ignored");
      }

      return { ok: true } as never;
    });

    const peer = makeFakePeer();
    const video = makeFakeVideo();
    const states: WebRtcConnectionState[] = [];

    const viewer = createWebRtcViewer({
      sessionId: "sess-ice-order",
      transport,
      video,
      request,
      createPeerConnection: () => peer as unknown as RTCPeerConnection,
      onState: (state) => states.push(state),
      iceGatherTimeoutMs: 0,
    });

    await vi.waitFor(() => {
      expect(order).toContain("/now-playing/video/answer");
    });

    // Candidate arrives before POST /answer finishes — must be buffered, not sent early.
    peer.onicecandidate?.({
      candidate: {
        candidate: "candidate:1 1 UDP 2122260223 local.mdns 54321 typ host",
        sdpMid: "0",
        sdpMLineIndex: 0,
      } as RTCIceCandidate,
    });
    expect(order).not.toContain("/now-playing/video/ice");

    resolveAnswer();

    await vi.waitFor(() => {
      expect(order).toContain("/now-playing/video/ice");
    });
    expect(order.indexOf("/now-playing/video/answer")).toBeLessThan(
      order.indexOf("/now-playing/video/ice"),
    );
    expect(states).not.toContain("error");

    viewer.close();
  });

  it("passes server-provided iceServers to RTCPeerConnection and keeps blocked autoplay state across ICE connected", async () => {
    let capturedConfig: RTCConfiguration | undefined;
    const peer = makeFakePeer();
    const listeners = new Map<string, Set<() => void>>();
    const video = {
      srcObject: null,
      paused: true,
      readyState: 0,
      play: vi
        .fn()
        .mockRejectedValueOnce(new DOMException("Autoplay blocked", "NotAllowedError"))
        .mockResolvedValue(undefined),
      pause: vi.fn(),
      addEventListener: (event: string, fn: () => void) => {
        if (!listeners.has(event)) listeners.set(event, new Set());
        listeners.get(event)!.add(fn);
      },
      removeEventListener: (event: string, fn: () => void) => {
        listeners.get(event)?.delete(fn);
      },
    } as unknown as HTMLVideoElement;

    const request: WebRtcRequest = vi.fn(async (path) => {
      if (path === "/now-playing/video/offer") {
        return {
          sessionId: "sess-ice-config",
          viewerId: "4611686018427387910",
          sdp: "v=0\r\noffer",
          iceServers: [{ urls: ["stun:stun.l.google.com:19302"] }],
        } as never;
      }

      return { ok: true } as never;
    });

    const states: WebRtcConnectionState[] = [];
    const viewer = createWebRtcViewer({
      sessionId: "sess-ice-config",
      transport,
      video,
      request,
      createPeerConnection: (config) => {
        capturedConfig = config;

        return peer as unknown as RTCPeerConnection;
      },
      onState: (state) => states.push(state),
      iceGatherTimeoutMs: 0,
    });

    await vi.waitFor(() => {
      expect(capturedConfig?.iceServers).toEqual([{ urls: ["stun:stun.l.google.com:19302"] }]);
    });

    // Track arrives and autoplay is rejected -> blocked state must persist even when ICE connects.
    peer.ontrack?.({
      track: { kind: "video", stop: vi.fn() } as unknown as MediaStreamTrack,
      streams: [],
    });
    await vi.waitFor(() => {
      expect(states).toContain("blocked");
    });

    peer.connectionState = "connected";
    peer.iceConnectionState = "connected";
    peer.onconnectionstatechange?.();
    expect(states[states.length - 1]).toBe("blocked");

    // Once the user resumes playback and <video> emits "playing", state transitions to connected.
    for (const fn of listeners.get("playing") ?? []) fn();
    expect(states[states.length - 1]).toBe("connected");

    viewer.close();
  });
});

describe("FloatingPlayer preferences and corner snap", () => {
  it("snaps to all four corners based on viewport quadrants", () => {
    expect(snapToCorner(100, 100, 1000, 800)).toBe("top-left");
    expect(snapToCorner(900, 100, 1000, 800)).toBe("top-right");
    expect(snapToCorner(100, 700, 1000, 800)).toBe("bottom-left");
    expect(snapToCorner(900, 700, 1000, 800)).toBe("bottom-right");
  });

  it("recovers safely from corrupted localStorage and never persists session state", () => {
    localStorage.clear();
    localStorage.setItem(FLOATING_PLAYER_STORAGE_KEY, "{invalid-json");
    expect(readFloatingPreferences()).toEqual(DEFAULT_FLOATING_PREFERENCES);

    localStorage.setItem(
      FLOATING_PLAYER_STORAGE_KEY,
      JSON.stringify({ version: 99, corner: "mars", volume: 999 }),
    );
    expect(readFloatingPreferences()).toEqual(DEFAULT_FLOATING_PREFERENCES);

    useFloatingPlayerStore.getState().resetFromStorage();
    useFloatingPlayerStore.getState().setVolume(140);
    expect(useFloatingPlayerStore.getState().preferences.volume).toBe(100);
    useFloatingPlayerStore.getState().setVolume(-10);
    expect(useFloatingPlayerStore.getState().preferences.volume).toBe(0);
    useFloatingPlayerStore.getState().toggleMute();
    expect(useFloatingPlayerStore.getState().preferences.muted).toBe(true);
    useFloatingPlayerStore.getState().toggleMute();
    expect(useFloatingPlayerStore.getState().preferences.muted).toBe(false);
    expect(useFloatingPlayerStore.getState().preferences.volume).toBe(100);

    useFloatingPlayerStore.getState().dismissSession("sess-secret-123");

    const persisted = localStorage.getItem(FLOATING_PLAYER_STORAGE_KEY) ?? "";
    expect(persisted).not.toContain("sess-secret-123");
    expect(persisted).not.toContain("listening");
  });
});
