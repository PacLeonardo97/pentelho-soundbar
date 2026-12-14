import gzip
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("image_size", Path(__file__).parents[1] / "image-size-report.py")
image_size = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(image_size)


class ImageSizeTests(unittest.TestCase):
    def test_counts_actual_compressed_and_uncompressed_layers_without_double_counting_arches(self):
        blobs = {}
        def blob(data):
            name = "sha256:" + hashlib.sha256(data).hexdigest()
            blobs[image_size.blob_name(name)] = data
            return {"digest": name, "size": len(data)}
        index = {"schemaVersion": 2, "manifests": []}
        uncompressed = b"runtime-layer" * 8192
        compressed = gzip.compress(uncompressed)
        for architecture in ["amd64", "arm64"]:
            layer = {**blob(compressed), "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip"}
            config = {"architecture": architecture, "os": "linux", "history": [{"created_by": "ENV fixture", "empty_layer": True}, {"created_by": "COPY runtime"}]}
            manifest = {"schemaVersion": 2, "config": blob(json.dumps(config).encode()), "layers": [layer]}
            descriptor = blob(json.dumps(manifest).encode())
            index["manifests"].append({**descriptor, "platform": {"architecture": architecture, "os": "linux"}})
        blobs["index.json"] = json.dumps(index).encode()
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "fixture.tar"
            with tarfile.open(path, "w") as archive:
                for name, data in blobs.items():
                    entry = tarfile.TarInfo(name)
                    entry.size = len(data)
                    archive.addfile(entry, io.BytesIO(data))
            for arch in ["amd64", "arm64"]:
                result = image_size.measure(path, arch)
                self.assertEqual(result["compressedLayerBytes"], len(compressed))
                self.assertEqual(result["uncompressedLayerTarBytes"], len(uncompressed))
                self.assertEqual(result["layers"][0]["instruction"], "COPY runtime")

    def test_rejects_invalid_blob_paths(self):
        for digest in ["../secret", "sha256:../secret", "other:" + "a" * 64]:
            with self.assertRaises(ValueError):
                image_size.blob_name(digest)

    def test_legacy_archive_uses_real_registry_sizes_and_checks_diff_ids(self):
        data = b"uncompressed runtime files" * 128
        diff_id = "sha256:" + hashlib.sha256(data).hexdigest()
        config = {"architecture": "amd64", "os": "linux", "rootfs": {"diff_ids": [diff_id]}, "history": [{"created_by": "COPY runtime"}]}
        raw_config = json.dumps(config).encode()
        config_digest = "sha256:" + hashlib.sha256(raw_config).hexdigest()
        registry = {"digest": "sha256:" + "a" * 64, "config": {"digest": config_digest}, "layers": [{"digest": "sha256:" + "b" * 64, "size": 123}]}
        files = {"manifest.json": json.dumps([{"Config": "config.json", "Layers": ["layer/layer.tar"]}]).encode(), "config.json": raw_config, "layer/layer.tar": data}
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)/"docker.tar"
            with tarfile.open(path, "w") as archive:
                for name, content in files.items():
                    entry = tarfile.TarInfo(name)
                    entry.size = len(content)
                    archive.addfile(entry, io.BytesIO(content))
            with self.assertRaisesRegex(ValueError, "--reference"):
                image_size.measure(path, "amd64")
            report = image_size.measure(path, "amd64", registry)
            self.assertEqual(report["compressedLayerBytes"], 123)
            self.assertEqual(report["uncompressedLayerTarBytes"], len(data))
            broken = {**registry, "config": {"digest": "sha256:" + "c" * 64}}
            with self.assertRaisesRegex(ValueError, "config differs"):
                image_size.measure(path, "amd64", broken)

    def test_registry_measurement_selects_architecture_and_validates_cli_bytes(self):
        import subprocess
        manifest = {"schemaVersion": 2, "config": {"digest": "sha256:" + "c" * 64}, "layers": []}
        raw_manifest = json.dumps(manifest).encode()
        child = "sha256:" + hashlib.sha256(raw_manifest).hexdigest()
        index = {"manifests": [{"digest": child, "platform": {"os": "linux", "architecture": "arm64"}}]}
        raw_index = json.dumps(index).encode()
        root = "sha256:" + hashlib.sha256(raw_index).hexdigest()
        values = {root: raw_index, child: raw_manifest}
        calls = []
        def docker(args, **kwargs):
            calls.append(args[-1])
            digest = args[-1].split("@", 1)[1]
            return subprocess.CompletedProcess(args, 0, values[digest] + b"\n", b"")
        result = image_size.fetch_platform_manifest("ghcr.io/owner/repo@" + root, "arm64", docker)
        self.assertEqual(result["digest"], child)
        self.assertEqual(len(calls), 2)
        with self.assertRaisesRegex(ValueError, "Expected one registry manifest"):
            image_size.fetch_platform_manifest("ghcr.io/owner/repo@" + root, "amd64", docker)


if __name__ == "__main__":
    unittest.main()
