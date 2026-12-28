#!/usr/bin/env python3
"""Write a software bill of materials (SPDX 2.3, JSON) for the project's own packages,
read from its Cargo.lock files. It fails if a package from outside the project appears, so
that a new dependency cannot go unrecorded.

Usage: scripts/sbom.py OUTPUT.json
"""
import datetime
import hashlib
import json
import os
import subprocess
import sys
import tomllib

output = os.path.abspath(sys.argv[1])
os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout.strip()


locks = git("ls-files", "*Cargo.lock").split()
if not locks:
    sys.exit("no Cargo.lock files found")
found = {}
for lock in locks:
    with open(lock, "rb") as f:
        for package in tomllib.load(f).get("package", []):
            if "source" in package:
                sys.exit(f"{lock}: outside dependency {package['name']}; record it here first")
            found[package["name"]] = package["version"]
commit = git("rev-parse", "HEAD")
# The same commit gives the same file.
epoch = int(os.environ.get("SOURCE_DATE_EPOCH") or git("log", "-1", "--format=%ct"))
created = datetime.datetime.fromtimestamp(epoch, datetime.timezone.utc)
packages = [{
    "SPDXID": f"SPDXRef-{name.replace('_', '-')}",
    "name": name,
    "versionInfo": version,
    "downloadLocation": "NOASSERTION",
    "filesAnalyzed": False,
    "licenseConcluded": "NOASSERTION",
    "licenseDeclared": "NOASSERTION",
} for name, version in sorted(found.items())]
document = {
    "spdxVersion": "SPDX-2.3",
    "dataLicense": "CC0-1.0",
    "SPDXID": "SPDXRef-DOCUMENT",
    "name": "void-os",
    "documentNamespace": "https://github.com/Bryanna-21/VOID-OS/sbom/"
                         + hashlib.sha256(commit.encode()).hexdigest()[:32],
    "creationInfo": {"created": f"{created:%Y-%m-%dT%H:%M:%SZ}",
                     "creators": ["Tool: scripts/sbom.py"]},
    "packages": packages,
    "relationships": [{"spdxElementId": "SPDXRef-DOCUMENT", "relationshipType": "DESCRIBES",
                       "relatedSpdxElement": p["SPDXID"]} for p in packages],
}
with open(output, "w") as f:
    json.dump(document, f, indent=2)
print(f"{output}: {len(packages)} packages, none from outside the project")
