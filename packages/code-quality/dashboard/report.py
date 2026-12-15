"""Read local and CI quality reports without external dependencies."""

import argparse
import json
import os
import xml.etree.ElementTree as ET
from pathlib import Path


def percentage(covered, total):
    return round(covered * 100 / total, 2) if total else None


def read_lcov(path):
    files = []
    current = None

    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("SF:"):
            current = {
                "file": line[3:],
                "lines": {},
            }
        elif line.startswith("DA:") and current is not None:
            number, hits, *_ = line[3:].split(",")
            number = int(number)
            current["lines"][number] = (
                current["lines"].get(number, 0) + int(hits)
            )
        elif line == "end_of_record" and current is not None:
            lines = current.pop("lines")
            current["total"] = len(lines)
            current["covered"] = sum(hits > 0 for hits in lines.values())
            current["uncovered"] = sorted(
                number for number, hits in lines.items() if hits == 0
            )
            files.append(current)
            current = None

    return files


def read_python(path):
    root = ET.parse(path).getroot()
    files = {}

    for node in root.findall(".//class"):
        filename = node.get("filename", "unknown")
        lines = files.setdefault(filename, {})

        for line in node.findall("./lines/line"):
            number = int(line.get("number", "0"))
            hits = int(line.get("hits", "0"))
            lines[number] = max(lines.get(number, 0), hits)

    return [
        {
            "file": filename,
            "total": len(lines),
            "covered": sum(hits > 0 for hits in lines.values()),
            "uncovered": sorted(
                number for number, hits in lines.items() if hits == 0
            ),
        }
        for filename, lines in files.items()
    ]


def read_cppcheck(path):
    root = ET.parse(path).getroot()
    issues = []

    for node in root.findall(".//error"):
        location = node.find("location")

        issues.append({
            "id": node.get("id", ""),
            "severity": node.get("severity", ""),
            "message": node.get("msg", ""),
            "file": location.get("file", "") if location is not None else "",
            "line": location.get("line", "") if location is not None else "",
        })

    return issues


def build_report(directory, minimum_mtime=0):
    directory = Path(directory)

    report = {
        "coverage": [],
        "checks": [],
        "cppcheck": {
            "status": "missing",
            "issues": [],
        },
    }

    def available(path):
        return (
            path.is_file()
            and path.stat().st_mtime >= minimum_mtime
        )

    for name, filename, reader in [
        ("Rust", "rust.lcov", read_lcov),
        ("React / TypeScript", "frontend.lcov", read_lcov),
        ("Python", "python.xml", read_python),
    ]:
        path = directory / filename
        item = {
            "name": name,
            "status": "missing",
            "percentage": None,
            "covered": 0,
            "total": 0,
            "files": [],
        }

        if available(path):
            try:
                files = reader(path)
                covered = sum(file["covered"] for file in files)
                total = sum(file["total"] for file in files)

                item.update({
                    "status": "available" if total else "empty",
                    "percentage": percentage(covered, total),
                    "covered": covered,
                    "total": total,
                    "files": files,
                })
            except (ValueError, OSError, ET.ParseError) as error:
                item.update({
                    "status": "invalid",
                    "error": str(error),
                })
        elif path.exists():
            item["status"] = "stale"

        report["coverage"].append(item)

    cpp = directory / "cppcheck.xml"

    if available(cpp):
        try:
            report["cppcheck"] = {
                "status": "available",
                "issues": read_cppcheck(cpp),
            }
        except (ValueError, OSError, ET.ParseError) as error:
            report["cppcheck"]["status"] = "invalid"
            report["cppcheck"]["error"] = str(error)
    elif cpp.exists():
        report["cppcheck"]["status"] = "stale"

    checks = directory / "preview-checks.json"

    if available(checks):
        try:
            report["checks"] = json.loads(checks.read_text())
        except (ValueError, OSError):
            pass

    return report


def markdown(report):
    output = [
        "## Quality Dashboard",
        "",
        "### Line coverage",
        "",
        "| Language | Covered | Total | Coverage |",
        "|---|---:|---:|---:|",
    ]

    for item in report["coverage"]:
        value = item["percentage"]

        if value is None:
            output.append(
                f'| {item["name"]} | — | — | {item["status"]} |'
            )
        else:
            output.append(
                f'| {item["name"]} | {item["covered"]} | '
                f'{item["total"]} | {value:.2f}% |'
            )

    cpp = report["cppcheck"]

    output.extend([
        "",
        "### Static analysis",
        "",
        f'Cppcheck report: **{cpp["status"]}**',
    ])

    if cpp["status"] == "available":
        output.append(f'Cppcheck findings: **{len(cpp["issues"])}**')

    output.extend([
        "",
        "> Coverage is informational and does not change the Quality Gate.",
        "> Browser-test coverage is not included in the Vitest LCOV report.",
        "",
    ])

    return "\n".join(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory")
    parser.add_argument("--markdown", action="store_true")
    args = parser.parse_args()

    result = build_report(args.directory)

    if args.markdown:
        content = markdown(result)
        summary = os.environ.get("GITHUB_STEP_SUMMARY")

        if summary:
            with open(summary, "a", encoding="utf-8") as file:
                file.write(content + "\n")
        else:
            print(content)
    else:
        print(json.dumps(result, indent=2))
