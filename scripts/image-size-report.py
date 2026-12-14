#!/usr/bin/env python3
"""Measure an architecture-specific OCI/Docker save without unpacking the image."""
import argparse
import gzip
import hashlib
import json
import re
import subprocess
from pathlib import Path
import tarfile


def blob_name(digest):
    algorithm, value = digest.split(":", 1)
    if algorithm != "sha256" or len(value) != 64 or any(c not in "0123456789abcdef" for c in value):
        raise ValueError("Invalid OCI blob digest")
    return "blobs/sha256/" + value


def fetch_platform_manifest(reference, architecture, run=subprocess.run):
    image, separator, digest = reference.rpartition("@")
    if not separator or not re.fullmatch(r"[a-z0-9][a-z0-9./:_-]*", image):
        raise ValueError("A registry image reference pinned by digest is required")
    seen = set()
    for _ in range(16):
        blob_name(digest)
        if digest in seen:
            raise ValueError("Registry index cycle")
        seen.add(digest)
        result = run(["docker", "buildx", "imagetools", "inspect", "--raw", image + "@" + digest], capture_output=True, timeout=120)
        if result.returncode:
            raise ValueError("Unable to inspect the registry manifest for legacy archive metrics")
        raw = result.stdout
        if not any("sha256:" + hashlib.sha256(value).hexdigest() == digest for value in [raw, raw.removesuffix(b"\n")]):
            raise ValueError("Registry manifest digest mismatch")
        manifest = json.loads(raw)
        if "manifests" not in manifest:
            return {**manifest, "digest": digest}
        matches = [entry for entry in manifest["manifests"] if entry.get("platform", {}).get("os") == "linux" and entry.get("platform", {}).get("architecture") == architecture]
        if len(matches) != 1:
            raise ValueError("Expected one registry manifest for the selected architecture")
        digest = matches[0]["digest"]
    raise ValueError("Registry index depth limit exceeded")


def legacy_measure(archive, architecture, registry):
    if registry is None:
        raise ValueError("Legacy Docker save needs --reference IMAGE@DIGEST to measure real compressed sizes")
    with archive.extractfile("manifest.json") as file:
        entries = json.load(file)
    selected = []
    for entry in entries:
        with archive.extractfile(entry["Config"]) as file:
            raw = file.read()
        config = json.loads(raw)
        if config.get("architecture") == architecture and config.get("os") == "linux":
            selected.append((entry, config, raw))
    if len(selected) != 1:
        raise ValueError("Expected one legacy image for the selected architecture")
    entry, config, raw = selected[0]
    if "sha256:" + hashlib.sha256(raw).hexdigest() != registry["config"]["digest"]:
        raise ValueError("Archive config differs from the registry image")
    diff_ids = config["rootfs"]["diff_ids"]
    if len(entry["Layers"]) != len(registry["layers"]) or len(diff_ids) != len(entry["Layers"]):
        raise ValueError("Archive and registry layer counts differ")
    history = iter(h for h in config.get("history", []) if not h.get("empty_layer"))
    rows = []
    for path, layer, expected in zip(entry["Layers"], registry["layers"], diff_ids, strict=True):
        with archive.extractfile(path) as file:
            compressed = file.read(2) == b"\x1f\x8b"
            file.seek(0)
            stream = gzip.GzipFile(fileobj=file) if compressed else file
            digest = hashlib.sha256()
            size = 0
            while block := stream.read(1024 * 1024):
                digest.update(block)
                size += len(block)
        if "sha256:" + digest.hexdigest() != expected:
            raise ValueError("Legacy layer differs from the image diff ID")
        rows.append({"digest": layer["digest"], "compressedBytes": layer["size"], "uncompressedTarBytes": size, "instruction": next(history, {}).get("created_by", "unknown")})
    return {"architecture": architecture, "manifestDigest": registry["digest"], "compressedLayerBytes": sum(r["compressedBytes"] for r in rows), "uncompressedLayerTarBytes": sum(r["uncompressedTarBytes"] for r in rows), "layers": rows}


def measure(archive_path, architecture, registry_manifest=None):
    with tarfile.open(archive_path, "r:*") as archive:
        if "index.json" not in archive.getnames():
            return legacy_measure(archive, architecture, registry_manifest)
        def read_json(name):
            with archive.extractfile(name) as file:
                return json.load(file)
        pending = read_json("index.json")["manifests"][:]
        selected = []
        seen = set()
        while pending:
            descriptor = pending.pop()
            if descriptor["digest"] in seen:
                continue
            seen.add(descriptor["digest"])
            platform = descriptor.get("platform", {})
            if platform and (platform.get("os") != "linux" or platform.get("architecture") != architecture):
                continue
            manifest = read_json(blob_name(descriptor["digest"]))
            if "manifests" in manifest:
                pending.extend(manifest["manifests"])
                continue
            config = read_json(blob_name(manifest["config"]["digest"]))
            if config.get("os") == "linux" and config.get("architecture") == architecture:
                selected.append((descriptor, manifest, config))
        if len(selected) != 1:
            raise ValueError("Archive must contain exactly one image for the selected architecture")
        descriptor, manifest, config = selected[0]
        history = iter(h for h in config.get("history", []) if not h.get("empty_layer"))
        rows = []
        for layer in manifest["layers"]:
            digest = layer["digest"]
            name = blob_name(digest)
            with archive.extractfile(name) as file:
                content_hash = hashlib.file_digest(file, "sha256").hexdigest()
            if "sha256:" + content_hash != digest or archive.getmember(name).size != layer["size"]:
                raise ValueError("OCI layer size/digest integrity mismatch")
            with archive.extractfile(name) as file:
                if layer["mediaType"].endswith(("+gzip", ".tar.gzip")):
                    stream = gzip.GzipFile(fileobj=file)
                elif layer["mediaType"].endswith(".tar"):
                    stream = file
                else:
                    raise ValueError("Unsupported layer compression; do not estimate sizes")
                uncompressed = 0
                while block := stream.read(1024 * 1024):
                    uncompressed += len(block)
            entry = next(history, {})
            rows.append({"digest": digest, "compressedBytes": layer["size"], "uncompressedTarBytes": uncompressed, "instruction": entry.get("created_by", "unknown")})
        return {"architecture": architecture, "manifestDigest": descriptor["digest"], "compressedLayerBytes": sum(r["compressedBytes"] for r in rows), "uncompressedLayerTarBytes": sum(r["uncompressedTarBytes"] for r in rows), "layers": rows}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--architecture", choices=["amd64", "arm64"], required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--reference", help="Immutable registry image, required only for legacy Docker save archives")
    args = parser.parse_args()
    registry = None
    with tarfile.open(args.archive) as archive:
        legacy = "index.json" not in archive.getnames()
    if legacy and args.reference:
        registry = fetch_platform_manifest(args.reference, args.architecture)
    result = measure(args.archive, args.architecture, registry)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(f"{args.architecture}: {result['compressedLayerBytes']} compressed bytes; {result['uncompressedLayerTarBytes']} uncompressed layer tar bytes")


if __name__ == "__main__":
    main()
