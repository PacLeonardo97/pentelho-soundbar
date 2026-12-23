"""List unreferenced sound files in a local copy. This tool never deletes files."""

import argparse
import sqlite3
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("database", type=Path)
    parser.add_argument("sounds_dir", type=Path)
    args = parser.parse_args()
    directory = args.sounds_dir.resolve(strict=True)
    with sqlite3.connect(args.database.resolve(strict=True).as_uri() + "?mode=ro", uri=True) as db:
        references = {
            (directory / path).resolve()
            for (path,) in db.execute("SELECT file_path FROM sounds")
        }
        pending = {
            f".sound-delete-{sound_id}"
            for (sound_id,) in db.execute("SELECT id FROM sounds")
        }
    for path in sorted(directory.iterdir()):
        if path.is_symlink() or not path.is_file():
            continue
        if path.name in pending:
            print(f"Recuperação pendente: {path.name!r}")
        elif path.resolve() not in references:
            print(f"Candidato sem referência: {path.name!r}")


if __name__ == "__main__":
    main()
