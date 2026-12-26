#!/usr/bin/env python3
"""Offline runtime checks; use fixture credentials and disposable containers only."""
import argparse
import base64
import json
import re
from pathlib import Path
import secrets
import subprocess
import tempfile
import time
import uuid
import wave
import io


def docker(*args, data=None, check=True):
    result = subprocess.run(["docker", *args], input=data, capture_output=True, timeout=180)
    if check and result.returncode:
        # Never echo container logs, environment, credentials or HTTP transcripts.
        raise RuntimeError(f"Docker {args[0]} failed (exit {result.returncode})")
    return result


def http(container, path, body=None, origin="http://127.0.0.1:3030"):
    args = ["exec", "-i", container, "curl", "--silent", "--show-error", "--fail-with-body", "--max-time", "90", "--write-out", "\n%{http_code}", "-b", "/tmp/smoke-cookie", "-c", "/tmp/smoke-cookie"]
    if body is not None:
        args += ["-H", "Content-Type: application/json", "--data-binary", "@-"]
    args.append(origin + path)
    response = docker(*args, data=json.dumps(body).encode() if body is not None else None, check=False)
    payload, _, status = response.stdout.rpartition(b"\n")
    if response.returncode:
        code = status.decode("ascii", errors="replace")
        raise RuntimeError(f"HTTP {code} at {path}; container runtime request failed")
    return json.loads(payload)


def backend_checks(container, password, model_dir=None, origin="http://127.0.0.1:3030"):
    def request(path, body=None):
        return http(container, path, body, origin)
    for _ in range(120):
        response = docker("exec", container, "curl", "--silent", "--fail", "--max-time", "2", "http://127.0.0.1:3030/api/health", check=False)
        if response.returncode == 0:
            break
        time.sleep(0.5)
    else:
        raise RuntimeError("Backend did not become healthy")
    docker("exec", container, "sh", "-eu", "-c", '''
        for tool in cargo rustc gcc g++ cc cmake make git node npm pip; do
            if command -v "$tool" >/dev/null 2>&1; then exit 1; fi
        done
        test ! -d /opt/voice-native/include
        test ! -d /opt/piper-venv
        test -s /opt/voice-native/share/licenses/json/LICENSE.MIT
        test -s /opt/voice-native/share/licenses/onnxruntime/ThirdPartyNotices.txt
        for binary in /usr/local/bin/soundbot-server /opt/voice-native/bin/piper_exe /opt/voice-native/bin/soundbot-vosk-worker; do
            deps=$(ldd "$binary")
            case "$deps" in *'not found'*) exit 1;; esac
        done
        /opt/voice-native/bin/piper_exe --version
        /opt/voice-native/bin/soundbot-vosk-worker --version
        python3 -c 'import ssl, urllib.request, sqlite3'
        yt-dlp --version
        ffprobe -version
        ffmpeg -v error -f lavfi -i sine=frequency=600:duration=0.2 -c:a libopus -f opus -y /tmp/smoke.opus
        ffmpeg -v error -f lavfi -i testsrc2=size=128x72:rate=10:duration=0.2 -c:v libvpx -f webm -y /tmp/smoke.webm
        ffmpeg -v error -f lavfi -i testsrc2=size=128x72:rate=10:duration=0.2 -c:v libx264 -f null -
    ''')
    request("/api/auth/login", {"username": "container-smoke", "password": password})
    tts = request("/api/voice-triggers/engine/tts/synthesize", {"text": "Pentelho", "provider": "espeak-ng", "voice": "pt-br"})
    if tts.get("provider") != "espeak-ng":
        raise RuntimeError("Explicit local synthesis unexpectedly changed provider")
    audio = tts["audioBase64"]
    model = request("/api/voice-triggers/models/import-kws", {"filename": "sample.wav", "wakeWord": "Pentelho", "dataBase64": audio})
    preview = request(f"/api/voice-triggers/models/native_kws/{model['id']}")
    with wave.open(io.BytesIO(base64.b64decode(preview["audioBase64"]))) as wav:
        if (wav.getnchannels(), wav.getsampwidth(), wav.getframerate()) != (1, 2, 16_000):
            raise RuntimeError("KWS runtime did not normalize persisted audio")
    kws = request("/api/voice-triggers/engine/kws/test", {"audioBase64": audio, "provider": "native_kws", "wakeWord": "Pentelho"})
    if not kws.get("detected"):
        raise RuntimeError("Native KWS did not recognize the enrolled reference")
    if origin != "http://127.0.0.1:3030":
        upgrade = docker("exec", container, "curl", "--include", "--no-buffer", "--silent", "--max-time", "2", "-b", "/tmp/smoke-cookie", "-H", "Connection: Upgrade", "-H", "Upgrade: websocket", "-H", "Sec-WebSocket-Version: 13", "-H", "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==", "-H", "Origin: " + origin, origin + "/ws", check=False)
        if b" 101 " not in upgrade.stdout.split(b"\r\n", 1)[0]:
            raise RuntimeError("Authenticated WebSocket reverse-proxy upgrade failed")
        # Exercise the real reverse-proxy limit with a valid >1 MiB JSON body.
        with wave.open(io.BytesIO(base64.b64decode(preview["audioBase64"]))) as wav:
            pcm = wav.readframes(wav.getnframes())
        length = 16_000 * 28 * 2
        extended = (pcm * (length // len(pcm) + 1))[:length]
        output = io.BytesIO()
        with wave.open(output, "wb") as wav:
            wav.setparams((1, 2, 16_000, 0, "NONE", "not compressed"))
            wav.writeframes(extended)
        request("/api/voice-triggers/models/import-kws", {"filename": "large.wav", "wakeWord": "Teste Grande", "dataBase64": base64.b64encode(output.getvalue()).decode()})
    stt = {"vosk": False, "whisper": False}
    if model_dir:
        for filename in ["pt_BR-cadu-medium.onnx", "pt_BR-cadu-medium.onnx.json"]:
            source = model_dir / "piper" / filename
            if not source.is_file():
                raise RuntimeError("Public Cadu fixtures are missing")
            docker("cp", str(source), f"{container}:/app/data/models/piper/{filename}")
        piper = request("/api/voice-triggers/engine/tts/synthesize", {"text": "Pentelho, toque música. Como posso ajudar hoje?", "provider": "piper", "model": "pt_BR-cadu-medium", "voice": "pt_BR-cadu-medium"})
        if piper.get("provider") != "piper" or piper.get("diagnostic"):
            raise RuntimeError("Native Cadu synthesis failed or used a fallback")
        vosk = model_dir / "vosk-model-small-pt-0.3"
        if vosk.is_dir():
            docker("cp", str(vosk), f"{container}:/app/data/models/vosk-model-small-pt-0.3")
            response = request("/api/voice-triggers/engine/stt/transcribe", {"provider": "vosk", "model": "vosk-model-small-pt-0.3", "language": "pt-BR", "audioBase64": piper["audioBase64"]})
            if response.get("provider") != "vosk" or not response.get("text"):
                raise RuntimeError("Native Vosk recognition did not produce a transcript")
            stt["vosk"] = True
        for filename in ["ggml-tiny.bin", "ggml-base-q5_1.bin"]:
            source = model_dir / "whisper" / filename
            if not source.is_file():
                continue
            docker("cp", str(source), f"{container}:/app/data/models/whisper/{filename}")
            for _ in range(2):
                response = request("/api/voice-triggers/engine/stt/transcribe", {"provider": "whisper", "model": filename, "language": "pt-BR", "audioBase64": piper["audioBase64"]})
                if response.get("provider") != "whisper" or not response.get("text"):
                    raise RuntimeError("Isolated Whisper recognition did not produce a transcript")
            stt["whisper"] = True
            break
    return {"runtime": True, "ffmpegOpusVp8H264": True, "pythonForYtdlp": True, "espeak": True, "nativeKws": True, "nativePiperCadu": bool(model_dir), "modelBackedStt": stt, "reverseProxyLargeKwsUpload": origin != "http://127.0.0.1:3030", "webSocketUpgrade": origin != "http://127.0.0.1:3030"}


def frontend_checks(container):
    docker("exec", container, "nginx", "-t")
    for _ in range(60):
        response = docker("exec", container, "wget", "-qO-", "http://127.0.0.1/", check=False)
        if response.returncode == 0 and b"<html" in response.stdout:
            break
        time.sleep(0.5)
    else:
        raise RuntimeError("Frontend did not serve the application")
    assets = re.findall(rb'(?:src|href)="(/assets/[^"]+)"', response.stdout)
    if not assets:
        raise RuntimeError("Frontend asset references are missing")
    for asset in set(assets):
        asset_response = docker("exec", container, "wget", "-S", "-qO-", "http://127.0.0.1" + asset.decode())
        content = asset_response.stdout
        mime = asset_response.stderr.lower()
        if asset.endswith(b".js") and not any(value in mime for value in [b"application/javascript", b"text/javascript"]):
            raise RuntimeError("Compiled JavaScript was not served with a module-compatible MIME type")
        if asset.endswith(b".css") and b"text/css" not in mime:
            raise RuntimeError("Stylesheet MIME type is incorrect")
        if not content or b"<html" in content[:256].lower():
            raise RuntimeError("Compiled frontend asset was missing or returned the SPA document")
    # Nested client routes must preserve the SPA fallback.
    response = docker("exec", container, "wget", "-qO-", "http://127.0.0.1/voice-triggers")
    if b"<html" not in response.stdout:
        raise RuntimeError("SPA fallback failed")
    # Validate public Discord Activity entrypoint on port 81 (default-deny isolation).
    activity_root = docker("exec", container, "wget", "-qO-", "http://127.0.0.1:81/")
    if b"<html" not in activity_root.stdout or b"Discord Activity" not in activity_root.stdout:
        raise RuntimeError("Public Activity entrypoint on port 81 did not serve Activity HTML")
    for blocked in ["/api/settings", "/api/host-admin/overview", "/api/auth/login", "/ws", "/docs", "//api/settings"]:
        res = docker("exec", container, "wget", "-S", "-qO-", "http://127.0.0.1:81" + blocked, check=False)
        if res.returncode == 0 or b"404" not in res.stderr:
            raise RuntimeError(f"Public Activity entrypoint failed to block {blocked}")
    docker("exec", container, "sh", "-eu", "-c", "test ! -d /app/node_modules; test ! -d /usr/src/app; test ! -d /usr/share/nginx/html/src; ! command -v node; ! command -v npm")
    return {"nginxConfig": True, "staticApplication": True, "compiledAssets": True, "spaFallback": True, "activityIsolation": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    parser.add_argument("--service", choices=["backend", "frontend"], required=True)
    parser.add_argument("--architecture", choices=["amd64", "arm64"], required=True)
    parser.add_argument("--model-dir", type=Path)
    parser.add_argument("--frontend-image", help="Also validate the backend through a disposable frontend reverse proxy")
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    container = "soundbot-image-smoke-" + uuid.uuid4().hex[:16]
    with tempfile.TemporaryDirectory(prefix="soundbot-smoke-") as temp:
        password = secrets.token_hex(24)
        env = Path(temp) / "container-env"
        env.write_text(f"NODE_ENV=production\nADMIN_USERNAME=container-smoke\nADMIN_PASSWORD={password}\nJWT_SECRET={secrets.token_hex(48)}\nTS_HOST=127.0.0.1\nCOOKIE_SECURE=false\n")
        env.chmod(0o600)
        result = {"service": args.service, "architecture": args.architecture, "image": args.image, "status": "failed"}
        network = None
        frontend = None
        try:
            if args.frontend_image:
                if args.service != "backend":
                    raise ValueError("--frontend-image requires --service backend")
                network = container + "-network"
                docker("network", "create", "--internal", network)
            network_args = ["--network", network, "--network-alias", "teamspeak-soundbot-server"] if network else ["--network", "none", "--add-host", "teamspeak-soundbot-server:127.0.0.1"]
            docker("run", "--detach", "--name", container, *network_args, "--platform", "linux/" + args.architecture, "--env-file", str(env), args.image)
            origin = "http://127.0.0.1:3030"
            if args.frontend_image:
                frontend = container + "-web"
                docker("run", "--detach", "--name", frontend, "--network", network, "--network-alias", "smoke-web", "--platform", "linux/" + args.architecture, args.frontend_image)
                result["frontendChecks"] = frontend_checks(frontend)
                origin = "http://smoke-web"
            result["checks"] = backend_checks(container, password, args.model_dir, origin) if args.service == "backend" else frontend_checks(container)
            result["status"] = "passed"
            print(f"{args.service} {args.architecture}: offline runtime checks passed")
        finally:
            docker("rm", "--force", container, check=False)
            if frontend:
                docker("rm", "--force", frontend, check=False)
            if network:
                docker("network", "rm", network, check=False)
            args.report.parent.mkdir(parents=True, exist_ok=True)
            args.report.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
