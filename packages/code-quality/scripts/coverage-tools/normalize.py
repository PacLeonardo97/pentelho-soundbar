from pathlib import Path
import xml.etree.ElementTree as ET

root = Path.cwd().resolve()
reports = root / "packages/code-quality/.cache/reports"

for name in ["frontend.lcov", "rust.lcov"]:
    path = reports / name

    if not path.exists():
        continue

    output = []
    record = []

    normalized_paths = 0
    normalized_branches = 0
    discarded_branches = 0

    def normalize_record(record):
        global normalized_paths
        global normalized_branches
        global discarded_branches

        result = []
        branches = []
        discarded = 0
        source_file = "unknown"

        for line in record:

            if line.startswith("SF:"):
                source = Path(line[3:])

                if source.is_absolute():
                    try:
                        source = source.relative_to(root)
                        normalized_paths += 1
                    except ValueError:
                        pass

                source_file = source.as_posix()
                line = "SF:" + source_file

            elif line.startswith("BRDA:"):
                fields = line[5:].split(",")

                if len(fields) != 4:
                    raise ValueError(f"Invalid BRDA: {line}")

                # A branch without a source line cannot be mapped.
                if fields[0] == "undefined":
                    discarded += 1
                    discarded_branches += 1

                    print(
                        f"[LCOV] Unmapped branch in "
                        f"{source_file}: {line}"
                    )

                    continue

                if not all(
                    field.isdigit()
                    for field in fields[:3]
                ):
                    raise ValueError(
                        f"Invalid branch identifiers: {line}"
                    )

                if int(fields[0]) < 1:
                    raise ValueError(
                        f"Invalid source line: {line}"
                    )

                if fields[3] == "undefined":
                    fields[3] = "-"
                    normalized_branches += 1

                if (
                    fields[3] != "-"
                    and not fields[3].isdigit()
                ):
                    raise ValueError(
                        f"Invalid branch count: {line}"
                    )

                branches.append(fields[3])
                line = "BRDA:" + ",".join(fields)

            result.append(line)

        # Recalculate summaries only for affected records.
        if discarded:
            found = len(branches)

            hit = sum(
                count != "-" and int(count) > 0
                for count in branches
            )

            result = [
                line for line in result
                if not line.startswith(("BRF:", "BRH:"))
            ]

            result.extend([
                f"BRF:{found}",
                f"BRH:{hit}",
            ])

        return result

    for line in path.read_text().splitlines():

        if line == "end_of_record":
            output.extend(normalize_record(record))
            output.append("end_of_record")
            record = []
        else:
            record.append(line)

    if record:
        output.extend(normalize_record(record))

    temporary = path.with_suffix(".lcov.tmp")

    temporary.write_text(
        "\n".join(output) + "\n"
    )

    temporary.replace(path)

    print(
        f"{name}: "
        f"{normalized_paths} paths normalized, "
        f"{normalized_branches} branch counts normalized, "
        f"{discarded_branches} unmapped branches discarded"
    )



def normalize_python_coverage():
    """Make Python coverage portable across repository checkouts."""
    path = reports / "python.xml"

    if not path.exists():
        return

    tree = ET.parse(path)
    document = tree.getroot()

    if document.tag != "coverage":
        raise ValueError("Invalid Python coverage document")

    sources = document.findall("./sources/source")

    if not sources:
        raise ValueError("Missing Python coverage source roots")

    changed = False

    for source in sources:
        if not source.text:
            raise ValueError("Empty Python coverage source root")

        value = Path(source.text)

        if value.is_absolute():
            resolved = value.resolve()
        else:
            resolved = (root / value).resolve()

        if resolved != root:
            raise ValueError(
                f"Unexpected Python coverage source root: {value}"
            )

        if source.text != ".":
            source.text = "."
            changed = True

    classes = document.findall(".//class")

    if not classes:
        raise ValueError("Missing Python coverage classes")

    for item in classes:
        filename = item.get("filename")

        if not filename:
            raise ValueError("Missing Python coverage filename")

        source = Path(filename)

        if source.is_absolute():
            raise ValueError(
                f"Absolute Python coverage filename: {filename}"
            )

        resolved = (root / source).resolve()

        if not resolved.is_relative_to(root):
            raise ValueError(
                f"Python coverage source outside repository: {filename}"
            )

        if not resolved.is_file():
            raise ValueError(
                f"Missing Python coverage source: {filename}"
            )

    if changed:
        temporary = path.with_suffix(".xml.tmp")

        try:
            tree.write(
                temporary,
                encoding="utf-8",
                xml_declaration=True,
            )

            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)

    print(
        f"python.xml: {len(classes)} source files validated, "
        f"{'source roots normalized' if changed else 'already portable'}"
    )


normalize_python_coverage()
