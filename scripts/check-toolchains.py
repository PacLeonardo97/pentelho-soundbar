#!/usr/bin/env python3
"""Fail CI on drift between central versions and ecosystem declarations."""
import json
import re
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def check(root=ROOT):
    config = tomllib.loads((root / 'mise.toml').read_text())
    tools, policy = config['tools'], config['vars']
    rust = tools['rust']['version']
    node, npm = tools['node'], policy['npm_version']
    errors = []

    def expect(condition, message):
        if not condition:
            errors.append(message)

    for name, entry in tools.items():
        version = entry['version'] if isinstance(entry, dict) else entry
        pattern = r'\d+\.\d+\.\d+'
        expect(bool(re.fullmatch(pattern, version)), f'{name}: exact version required')
    package = json.loads((root / 'package.json').read_text())
    expect(package['packageManager'] == f'npm@{npm}', 'packageManager differs from Mise')
    expect(package['engines'] == {'node': node, 'npm': npm}, 'engines differ from Mise')
    lock = json.loads((root / 'package-lock.json').read_text())
    expect(lock['packages']['']['engines'] == package['engines'], 'lockfile engines differ')
    manifest = tomllib.loads((root / 'apps/server-rust/Cargo.toml').read_text())
    expect(manifest['package']['rust-version'] == policy['rust_min'], 'Rust minimum differs')
    expect(tuple(map(int, (policy['rust_min'] + '.0').split('.')[:3])) <= tuple(map(int, rust.split('.'))), 'Rust pin below minimum')
    toolchain = tomllib.loads((root / 'apps/server-rust/rust-toolchain.toml').read_text())['toolchain']
    expect(toolchain['channel'] == rust, 'rust-toolchain differs from Mise')
    expect(set(toolchain['components']) == set(tools['rust']['components'].split(',')), 'Rust components differ')
    rust_action = (root / '.github/actions/setup-rust/action.yml').read_text()
    node_action = (root / '.github/actions/setup-node/action.yml').read_text()

    expect(
        f'toolchain: {rust}' in rust_action or
        f'toolchain: "{rust}"' in rust_action,
        'CI Rust toolchain differs from Mise',
    )
    expect(
        f'node-version: {node}' in node_action or
        f'node-version: "{node}"' in node_action,
        'CI Node version differs from Mise',
    )
    expect(
        f'test "$(npm --version)" = "{npm}"' in node_action,
        'CI npm version differs from Mise',
    )
    for path, image in [('apps/web/Dockerfile', f'node:{node}-bookworm-slim'), ('apps/server-rust/Dockerfile', f'rust:{rust}-slim-bookworm')]:
        expect(f'FROM {image} AS builder' in (root / path).read_text() or f'FROM {image} AS build' in (root / path).read_text(), f'{path}: image differs')
    expect(f'test "$(npm --version)" = "{npm}"' in (root / 'apps/web/Dockerfile').read_text(), 'Docker npm differs')
    expect('COPY apps/server-rust/package.json apps/server-rust/package.json' in (root / 'apps/web/Dockerfile').read_text(), 'Docker missing backend workspace manifest')
    for path in [root / 'package.json', *root.glob('apps/*/package.json'), *root.glob('packages/*/package.json')]:
        expect('mise exec' not in path.read_text(), f'{path}: mandatory mise exec')
    turbo = json.loads((root / 'turbo.json').read_text())
    expect(turbo['tasks']['dev'].get('passThroughEnv') == ['*'], 'Turbo dev must preserve environment')
    expect(turbo['tasks']['dev']['persistent'] and not turbo['tasks']['dev']['cache'], 'Turbo dev lifecycle changed')
    if errors:
        raise ValueError('\n'.join(errors))
    print('Toolchain declarations are consistent.')


if __name__ == '__main__':
    check()
